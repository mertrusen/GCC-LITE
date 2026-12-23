//! Controllers for further fan headers.
//!
//! Larger boards have a second Super I/O chip behind port 0x4E (IT8791E or
//! IT87952E). Its firmware shares a piece of memory with the computer, reads a
//! table of fan settings from there and applies the curves by itself. On some
//! boards the light controller drives a few fans too and has a table of its own
//! in the same memory. How a table is laid out depends on its version number.
//!
//! The shared memory is mapped into the address space on most boards. Where it
//! is not, the firmware answers a small command protocol on two ports.

use super::bent::{BENDS, Bent, sign_size};
use super::curve::{FanCfg, MAX_HYST, Point};
use super::main_chip::monitor_port;
use super::sio::{
    FanChip, PORT_SECOND, assemble, begun, chip_id, config, configure, device_config, rpm, slope8, temperature,
};
use super::wmi::{Lock, PhysIo};
use super::{Hw, HwError};
use crate::win::NamedLock;

/// Most headers one controller has.
pub const EC_FANS: usize = 4;
pub const EC_TEMPS: usize = 9;

/// Where the temperatures start in every table.
const TEMPS: u8 = 0x02;
/// The firmware reads a changed table when this byte goes from 0 to 1.
const ENABLE: u8 = 0x47;
/// Fan stop of the firmware: bit mask of the headers, then pause between two
/// checks.
const STOP_MASK: u8 = 0xE4;
const STOP_PAUSE: u8 = 0xE6;
/// Two bytes per header: delay and temperature input, then the limit.
const STOP_FANS: u8 = 0xE7;
/// It is always warmer than this, so the firmware lets go of the fan.
const LET_GO: u8 = 1;
/// It looks at the temperatures every two seconds.
const LET_GO_MS: u64 = 5000;
/// Headers of the main chip and the second chip.
pub const STOP_HEADERS: usize = 9;

/// How a table describes a curve.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Form {
    /// Start point and nine more points, each with its slope
    Points,
    /// Start point and up to three changes of slope
    Slopes,
}

const POINTS_LEN: usize = 7 + 4 * VECTORS;
const SLOPES_LEN: usize = 6 + 2 * BENDS;
const VECTORS: usize = 9;

#[derive(Debug)]
struct Table {
    version: [u8; 2],
    /// Offset in the shared memory
    at: u16,
    temps: u8,
    /// Offsets of the current power, the speed and the settings of each fan
    pwm: &'static [u8],
    rpm: &'static [u8],
    fans: &'static [u8],
    form: Form,
    restart: bool,
    stop: bool,
}

const OLD: Table = Table {
    version: [0, 1],
    at: 0x900,
    temps: 9,
    pwm: &[0x21, 0x22, 0x23],
    rpm: &[],
    fans: &[0x50, 0x60, 0x70],
    form: Form::Slopes,
    restart: true,
    stop: false,
};

static SECOND: [Table; 4] = [
    Table {
        version: [1, 0],
        pwm: &[0x11, 0x12, 0x13],
        rpm: &[0x16, 0x18, 0x1A],
        fans: &[0x50, 0x80, 0xB0],
        form: Form::Points,
        stop: true,
        ..OLD
    },
    Table { version: [0, 4], pwm: &[], stop: true, ..OLD },
    Table { version: [0, 3], pwm: &[], stop: true, ..OLD },
    OLD,
];

const LIGHT: Table = Table {
    version: [1, 0],
    at: 0xC00,
    temps: 2,
    pwm: &[0x08, 0x09],
    rpm: &[0x0A, 0x0C],
    fans: &[0x30, 0x60],
    form: Form::Points,
    restart: false,
    stop: false,
};

static THIRD: [Table; 2] = [
    LIGHT,
    Table {
        version: [2, 0],
        pwm: &[0x0C, 0x0D, 0x0E, 0x0F],
        rpm: &[0x10, 0x12, 0x14, 0x16],
        fans: &[0x30, 0x60, 0x90, 0xC0],
        ..LIGHT
    },
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Path {
    /// Physical address of the shared memory
    Memory(u64),
    /// Commands on the ports below
    Ports,
}

const DATA: u16 = 0x3F0;
const COMMAND: u16 = 0x3F4;
const CMD_READ: u8 = 0xB0;
const CMD_WRITE: u8 = 0xB1;
/// Status bits: a reply is waiting, the last byte was not taken yet.
const REPLY: u8 = 1;
const TAKEN: u8 = 2;
/// A port access takes about 0.1 ms; the firmware answers within a few.
const POLLS: usize = 200;

pub struct EcChip {
    id: u16,
    path: Path,
    table: &'static Table,
    /// Monitoring registers with the fan speeds, for tables without them
    tach: Option<u16>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EcSample {
    pub temps: [Option<i16>; EC_TEMPS],
    pub rpm: [u16; EC_FANS],
    pub pwm: [Option<u8>; EC_FANS],
}

/// Fan stop of one header: switched on, {delay, temperature input}, limit.
pub type StopRegs = [u8; 3];

const KEY: [u8; 4] = [0x87, 0x01, 0x55, 0xAA];

impl EcChip {
    /// Looks for the second chip and for the table of the light controller.
    pub fn find(io: &dyn PhysIo) -> Hw<(Option<EcChip>, Option<EcChip>)> {
        let found = {
            let _isa = io.lock(Lock::Isa)?;
            let _cfg = io.lock(Lock::Config4e)?;
            configure(io, PORT_SECOND, KEY, || {
                let id = chip_id(io, PORT_SECOND)?;
                if !matches!(id, 0x8695 | 0x8733 | 0x8790) {
                    return Ok(None);
                }
                let window = device_config(io, PORT_SECOND, 0x0F, [0x30, 0xF5, 0xF6, 0xFC])?;
                Ok(Some((id, window, monitor_port(io, PORT_SECOND)?)))
            })?
        };
        let Some((id, [on, f5, f6, fc], tach)) = found else { return Ok((None, None)) };
        let low = ((f5 & 0xF0) as u64) << 12 | (f6 as u64) << 16;
        let base = match id {
            0x8695 => 0xFC00_0000 | low | ((fc & 0x0F) as u64) << 24,
            _ => 0xFF00_0000 | low,
        };
        let open = |tables: &'static [Table]| {
            for path in [Path::Memory(base), Path::Ports] {
                if path != Path::Ports && on & 1 == 0 {
                    continue;
                }
                // The older BIOS versions have no methods for memory, and not
                // every firmware answers on the ports.
                if let Ok(Some(table)) = identify(io, path, tables) {
                    let tach = tach.filter(|&port| table.rpm.is_empty() && is_monitor(io, port));
                    return Some(EcChip { id, path, table, tach });
                }
            }
            None
        };
        Ok((open(&SECOND), open(&THIRD)))
    }

    pub fn name(&self) -> &'static str {
        match (self.table.at, self.id) {
            (0xC00, _) => "RGB",
            (_, 0x8695) => "IT87952E",
            _ => "IT8791E",
        }
    }

    pub fn fans(&self) -> usize {
        self.table.fans.len()
    }

    fn lock(&self, io: &dyn PhysIo) -> Hw<[Option<NamedLock>; 2]> {
        lock(io, self.path)
    }

    pub fn sample(&self, io: &dyn PhysIo) -> Hw<EcSample> {
        let t = self.table;
        let mut s = EcSample::default();
        {
            let _g = self.lock(io)?;
            // The measurements are close together: at most seven reads of four
            // bytes, or only the needed bytes over the ports.
            let mut r = [0u8; 0x24];
            let used = |i: u8| {
                (TEMPS..TEMPS + t.temps).contains(&i)
                    || t.pwm.contains(&i)
                    || t.rpm.iter().any(|&x| x == i || x + 1 == i)
            };
            for at in (0..r.len() as u8).step_by(4) {
                if !(at..at + 4).any(used) {
                    continue;
                }
                match self.path {
                    Path::Memory(_) => r[at as usize..at as usize + 4].copy_from_slice(&quad(io, self.path, t.at, at)?),
                    Path::Ports => {
                        for i in (at..at + 4).filter(|&i| used(i)) {
                            r[i as usize] = rd(io, self.path, t.at, i)?;
                        }
                    }
                }
            }
            for i in 0..t.temps {
                s.temps[i as usize] = temperature(r[(TEMPS + i) as usize]);
            }
            for (o, &at) in s.pwm.iter_mut().zip(t.pwm) {
                *o = Some(r[at as usize]);
            }
            for (o, &at) in s.rpm.iter_mut().zip(t.rpm) {
                let v = u16::from_le_bytes([r[at as usize], r[at as usize + 1]]);
                *o = if v == 0xFFFF { 0 } else { v };
            }
        }
        if let Some(port) = self.tach {
            let _ec = io.lock(Lock::MainEc)?;
            let _isa = io.lock(Lock::Isa)?;
            for (o, (hi, lo)) in s.rpm.iter_mut().zip([(0x18, 0x0D), (0x19, 0x0E), (0x1A, 0x0F)]) {
                *o = rpm(u16::from_be_bytes([config(io, port, hi)?, config(io, port, lo)?]));
            }
        }
        Ok(s)
    }

    fn read_fan(&self, io: &dyn PhysIo, fan: usize) -> Hw<Vec<u8>> {
        let start = *self.table.fans.get(fan).ok_or(HwError::NoInterface)?;
        let mut b = Vec::with_capacity(self.len() + 3);
        if let Path::Memory(_) = self.path {
            while b.len() < self.len() {
                b.extend(quad(io, self.path, self.table.at, start + b.len() as u8)?);
            }
            b.truncate(self.len());
        } else {
            for i in 0..self.len() as u8 {
                b.push(rd(io, self.path, self.table.at, start + i)?);
            }
        }
        Ok(b)
    }

    fn get(&self, io: &dyn PhysIo, at: u8) -> Hw<u8> {
        rd(io, self.path, self.table.at, at)
    }

    fn put(&self, io: &dyn PhysIo, at: u8, v: u8) -> Hw<()> {
        wr(io, self.path, self.table.at, at, v)
    }

    /// The table must still be the one that was found: a firmware update or a
    /// closed memory window would change what the bytes mean.
    fn check(&self, io: &dyn PhysIo) -> Hw<()> {
        let now = [self.get(io, 0)?, self.get(io, 1)?];
        if now == self.table.version { Ok(()) } else { Err(HwError::NoInterface) }
    }

    /// Fan stop of a header, counted over the main chip and this one. `None` if
    /// the firmware cannot stop fans.
    pub fn stop(&self, io: &dyn PhysIo, header: usize) -> Hw<Option<StopRegs>> {
        if !self.table.stop || header >= STOP_HEADERS {
            return Ok(None);
        }
        let _g = self.lock(io)?;
        if !(1..=60).contains(&self.get(io, STOP_PAUSE)?) {
            return Ok(None);
        }
        let (at, bit) = stop_bit(header);
        let par = STOP_FANS + 2 * header as u8;
        Ok(Some([u8::from(self.get(io, at)? & bit != 0), self.get(io, par)?, self.get(io, par + 1)?]))
    }

    /// A header the firmware holds has no control over its fan. Switching the
    /// function off does not end that, and neither does a limit of 0: the
    /// firmware lets go when it finds the temperature above the limit.
    pub fn set_stop(&self, io: &dyn PhysIo, header: usize, new: StopRegs) -> Hw<()> {
        if !self.table.stop || header >= STOP_HEADERS {
            return Err(HwError::NoInterface);
        }
        let (at, bit) = stop_bit(header);
        let par = STOP_FANS + 2 * header as u8;
        let read = || Hw::Ok([u8::from(self.get(io, at)? & bit != 0), self.get(io, par)?, self.get(io, par + 1)?]);
        let put = |at: u8, was: u8, v: u8| if was == v { Ok(()) } else { self.put(io, at, v) };
        let switch = |on: bool| {
            let old = self.get(io, at)?;
            put(at, old, if on { old | bit } else { old & !bit })
        };
        let mut lock = self.lock(io)?;
        self.check(io)?;
        let mut now = read()?;
        if new[0] == 0 && now[0] != 0 && now[2] > LET_GO {
            self.put(io, par + 1, LET_GO)?;
            drop(lock);
            io.pause(LET_GO_MS);
            lock = self.lock(io)?;
            now = read()?;
        }
        if new[0] == 0 {
            switch(false)?;
        }
        put(par, now[1], new[1])?;
        put(par + 1, now[2], new[2])?;
        if new[0] != 0 {
            switch(true)?;
        }
        let same = read()? == [u8::from(new[0] != 0), new[1], new[2]];
        drop(lock);
        if same { Ok(()) } else { Err(HwError::Verify) }
    }
}

/// The setting under which the firmware never holds a header. Untouched if the
/// function was not in use; a limit without the switch is left of someone who
/// switched it off, and the header may still be held.
pub fn hands_off(was: StopRegs) -> StopRegs {
    if was[0] == 0 && was[2] == 0 { was } else { [1, was[1], LET_GO] }
}

/// Mask byte and bit of a header. The mask is stored high byte first.
fn stop_bit(header: usize) -> (u8, u8) {
    if header < 8 { (STOP_MASK + 1, 1 << header) } else { (STOP_MASK, 1 << (header - 8)) }
}

impl FanChip for EcChip {
    fn read(&self, io: &dyn PhysIo, fan: usize) -> Hw<Vec<u8>> {
        let _g = self.lock(io)?;
        self.read_fan(io, fan)
    }

    fn write(&self, io: &dyn PhysIo, fan: usize, raw: &[u8]) -> Hw<()> {
        if raw.len() != self.len() {
            return Err(HwError::NoInterface);
        }
        let _g = self.lock(io)?;
        self.check(io)?;
        let old = self.read_fan(io, fan)?;
        if old == raw {
            return Ok(());
        }
        begun((|| {
            for (i, (&was, &v)) in old.iter().zip(raw).enumerate() {
                if was != v {
                    self.put(io, self.table.fans[fan] + i as u8, v)?;
                }
            }
            if self.table.restart {
                self.put(io, ENABLE, 0)?;
                std::thread::sleep(std::time::Duration::from_millis(10));
                self.put(io, ENABLE, 1)?;
            }
            if self.read_fan(io, fan)? == raw { Ok(()) } else { Err(HwError::Verify) }
        })())
    }

    fn len(&self) -> usize {
        match self.table.form {
            Form::Points => POINTS_LEN,
            Form::Slopes => SLOPES_LEN,
        }
    }

    fn decode(&self, raw: &[u8]) -> Option<FanCfg> {
        if raw.len() != self.len() {
            return None;
        }
        let start = Point { t: raw[2], pwm: raw[4] };
        let curve = match self.table.form {
            Form::Points => {
                let more = raw[7..].as_chunks::<4>().0.iter().map(|v| Point { t: v[0], pwm: v[1] });
                assemble(std::iter::once(start).chain(more).collect(), raw[3])
            }
            Form::Slopes => {
                let used = raw[6..].as_chunks::<2>().0.iter().filter(|v| v[1] & 0x7F != 0);
                let bends = used.map(|v| (v[0], if v[1] & 0x80 != 0 { -((v[1] & 0x7F) as i32) } else { v[1] as i32 }));
                Bent { start, slope: raw[5] & 0x7F, bends: bends.collect(), full: raw[3] }.curve()
            }
        };
        Some(FanCfg { source: raw[0] & 0x0F, hyst: raw[0] >> 4, curve, stop: None })
    }

    fn encode(&self, raw: &[u8], cfg: &FanCfg) -> Option<Vec<u8>> {
        if raw.len() != self.len() {
            return None;
        }
        let head = cfg.hyst.min(MAX_HYST) << 4 | (cfg.source & 0x0F);
        Some(match self.table.form {
            Form::Points => {
                let p = cfg.points();
                let last = p.len() - 1;
                let mut b = vec![head, 0, p[0].t, p[last].t, p[0].pwm];
                b.extend(slope8(p[0], p[1]).to_le_bytes());
                for k in 0..VECTORS {
                    if k + 1 < last {
                        b.extend([p[k + 1].t, p[k + 1].pwm]);
                        b.extend(slope8(p[k + 1], p[k + 2]).to_le_bytes());
                    } else {
                        // Not in use: full power at a temperature never reached.
                        b.extend([100 + k as u8, 255, 0, 0]);
                    }
                }
                b
            }
            Form::Slopes => {
                let c = Bent::fit(&cfg.points());
                let mut b = vec![head, 0, c.start.t, c.full, c.start.pwm, c.slope];
                for k in 0..BENDS {
                    let (t, change) = c.bends.get(k).copied().unwrap_or((c.full, 0));
                    let (negative, size) = sign_size(change);
                    b.extend([t, if negative { 0x80 | size } else { size }]);
                }
                b
            }
        })
    }
}

// ---------------------------------------------------------------- shared memory

fn lock(io: &dyn PhysIo, path: Path) -> Hw<[Option<NamedLock>; 2]> {
    let table = io.lock(Lock::SecondEc)?;
    let ports = if path == Path::Ports { io.lock(Lock::EcPort)? } else { None };
    Ok([ports, table])
}

/// Finds out which table is there, if any. Reads only.
fn identify(io: &dyn PhysIo, path: Path, tables: &'static [Table]) -> Hw<Option<&'static Table>> {
    let at = tables[0].at;
    match path {
        Path::Memory(base) => io.allow(base + at as u64, 0x100),
        Path::Ports => {
            io.allow_ports(DATA);
            io.allow_ports(COMMAND);
        }
    }
    let _g = lock(io, path)?;
    if path == Path::Ports && io.in8(COMMAND)? == 0xFF {
        return Ok(None);
    }
    let version = [rd(io, path, at, 0)?, rd(io, path, at, 1)?];
    let Some(table) = tables.iter().find(|t| t.version == version) else { return Ok(None) };
    // Two bytes could be a coincidence. Every fan needs settings that make
    // sense; a header the board does not have may be empty.
    let mut used = 0;
    for &fan in table.fans {
        let mut b = [0; 4];
        for (i, v) in b.iter_mut().enumerate() {
            *v = rd(io, path, at, fan + i as u8)?;
        }
        if b == [0; 4] {
            continue;
        }
        if b[0] & 0x0F >= EC_TEMPS as u8 || b[2] >= b[3] || b[3] > 110 {
            return Ok(None);
        }
        used += 1;
    }
    Ok((used > 0).then_some(table))
}

fn is_monitor(io: &dyn PhysIo, port: u16) -> bool {
    io.allow_ports(port);
    let (Ok(_ec), Ok(_isa)) = (io.lock(Lock::MainEc), io.lock(Lock::Isa)) else { return false };
    config(io, port, 0x58).is_ok_and(|v| v == 0x90)
}

fn rd(io: &dyn PhysIo, path: Path, table: u16, at: u8) -> Hw<u8> {
    let offset = table + at as u16;
    match path {
        Path::Memory(base) => io.read8(base + offset as u64),
        Path::Ports => {
            command(io, CMD_READ, offset)?;
            wait(io, REPLY, REPLY)?;
            io.in8(DATA)
        }
    }
}

fn wr(io: &dyn PhysIo, path: Path, table: u16, at: u8, v: u8) -> Hw<()> {
    let offset = table + at as u16;
    match path {
        Path::Memory(base) => io.write8(base + offset as u64, v),
        Path::Ports => {
            command(io, CMD_WRITE, offset)?;
            wait(io, TAKEN, 0)?;
            io.out8(DATA, v)?;
            wait(io, TAKEN, 0)
        }
    }
}

fn quad(io: &dyn PhysIo, path: Path, table: u16, at: u8) -> Hw<[u8; 4]> {
    let Path::Memory(base) = path else { return Err(HwError::NoInterface) };
    Ok(io.read32(base + table as u64 + at as u64)?.to_le_bytes())
}

fn command(io: &dyn PhysIo, cmd: u8, offset: u16) -> Hw<()> {
    // A reply nobody fetched would be taken for the answer to this command.
    if io.in8(COMMAND)? & REPLY != 0 {
        io.in8(DATA)?;
    }
    wait(io, TAKEN, 0)?;
    io.out8(COMMAND, cmd)?;
    for b in offset.to_be_bytes() {
        wait(io, TAKEN, 0)?;
        io.out8(DATA, b)?;
    }
    wait(io, TAKEN, 0)
}

fn wait(io: &dyn PhysIo, mask: u8, want: u8) -> Hw<()> {
    for _ in 0..POLLS {
        if io.in8(COMMAND)? & mask == want {
            return Ok(());
        }
    }
    Err(HwError::Busy)
}

#[cfg(test)]
mod tests {
    use super::super::curve::{Curve, POINTS, Preset, Role};
    use super::super::fake::{Fake, SECOND_BASE, SECOND_MONITOR};
    use super::*;

    const AT: u64 = SECOND_BASE + 0x900;

    fn find(io: &Fake) -> (Option<EcChip>, Option<EcChip>) {
        let found = EcChip::find(io).unwrap();
        assert!(io.writes.borrow().is_empty(), "finding a controller must not write to it");
        io.assert_clean();
        found
    }

    fn cfg(preset: Preset, source: u8) -> FanCfg {
        FanCfg { source, hyst: 2, curve: Curve::preset(preset, Role::Case), stop: None }
    }

    /// The firmware of the previous generation: version 0.3, slopes.
    fn older(io: &Fake) {
        io.configure(1, None, 0x20, 0x87);
        io.configure(1, None, 0x21, 0x33);
        io.set(AT, &[0, 3]);
        for fan in 0..3 {
            io.set(AT + 0x50 + 0x10 * fan, &[0x32, 0, 30, 85, 100, 12, 50, 8, 70, 0x82, 85, 0, 0, 0, 0, 0]);
        }
        io.set(SECOND_MONITOR + 0x18, &[0x03, 0xFF, 0x02]);
        io.set(SECOND_MONITOR + 0x0D, &[0x21, 0xFF, 0x00]);
    }

    /// Where the older chip has its memory.
    fn moved(io: Fake) -> Fake {
        let mem = io.mem.borrow().clone();
        for (a, v) in mem {
            if (SECOND_BASE..SECOND_BASE + 0x1000).contains(&a) {
                io.mem.borrow_mut().insert(a - SECOND_BASE + 0xFF11_0000, v);
            }
        }
        io
    }

    #[test]
    fn is_found_in_memory_and_behind_ports() {
        for (io, path) in [(Fake::board(), Path::Memory(SECOND_BASE)), (Fake::ports_only(), Path::Ports)] {
            let (second, third) = find(&io);
            let second = second.expect("second chip");
            assert_eq!((second.path, second.name(), second.fans()), (path, "IT87952E", 3));
            assert!(third.is_none());
        }
        // The firmware does not share its memory.
        let io = Fake::board();
        io.configure(1, Some(0x0F), 0x30, 0);
        assert_eq!(find(&io).0.unwrap().path, Path::Ports);
    }

    #[test]
    fn unknown_chips_and_tables_are_left_alone() {
        let io = Fake::board();
        io.configure(1, None, 0x21, 0x28);
        assert!(find(&io).0.is_none());
        for (at, bytes) in [(0, vec![1, 1]), (0x50, vec![0x3F]), (0x52, vec![90, 60]), (0x53, vec![200])] {
            let io = Fake::board();
            io.set(AT + at, &bytes);
            assert!(find(&io).0.is_none(), "{at:#x}");
        }
        // The right version, but nothing in the table.
        let io = Fake::board();
        for a in (0x50..0xE0).step_by(16) {
            io.set(AT + a, &[0; 16]);
        }
        assert!(find(&io).0.is_none());
    }

    #[test]
    fn reads_the_sensors_of_a_real_board() {
        for io in [Fake::board(), Fake::ports_only()] {
            let s = find(&io).0.unwrap().sample(&io).unwrap();
            assert_eq!((s.temps[0], s.temps[2], s.temps[5], s.temps[8]), (Some(33), Some(47), None, Some(30)));
            assert_eq!(s.pwm, [Some(0xCD), Some(0xCD), Some(0x74), None]);
            assert_eq!(s.rpm, [0; 4]);
        }
        let io = Fake::board();
        io.set(AT + 0x18, &[0xB0, 0x04]);
        assert_eq!(find(&io).0.unwrap().sample(&io).unwrap().rpm, [0, 1200, 0, 0]);
    }

    #[test]
    fn settings_round_trip() {
        for io in [Fake::board(), Fake::ports_only()] {
            let chip = find(&io).0.unwrap();
            let before = io.mem.borrow().clone();
            let (old, last) = (chip.read(&io, 0).unwrap(), chip.read(&io, 2).unwrap());
            assert_eq!(old[..5], [0x32, 0, 20, 60, 63]);
            for preset in Preset::ALL {
                let want = cfg(preset, 8);
                let new = chip.encode(&last, &want).unwrap();
                assert_eq!(chip.decode(&new), Some(want));
                chip.write(&io, 2, &new).unwrap();
                assert_eq!(chip.read(&io, 2).unwrap(), new);
                assert_eq!(io.get(AT + 0x47), 1, "the firmware has to keep running");
            }
            assert_eq!(chip.read(&io, 0).unwrap(), old, "the other fans must not change");
            chip.write(&io, 2, &last).unwrap();
            assert_eq!(*io.mem.borrow(), before);
        }
    }

    #[test]
    fn an_older_table_is_read_and_written() {
        for ports in [false, true] {
            let io = Fake::board();
            older(&io);
            let mut io = moved(io);
            io.memory = !ports;
            let chip = find(&io).0.expect("older controller");
            assert_eq!((chip.name(), chip.table.version, chip.len()), ("IT8791E", [0, 3], 12));
            let base = if ports { AT } else { 0xFF11_0900 };
            // The table has no speeds; they come from the monitoring registers.
            assert_eq!(chip.sample(&io).unwrap().rpm, [842, 0, 1318, 0]);
            let old = chip.read(&io, 1).unwrap();
            let shown = chip.decode(&old).unwrap();
            assert_eq!((shown.source, shown.hyst), (2, 3));
            for (t, want) in [(30, 100), (40, 115), (50, 130), (60, 155), (70, 180), (80, 202), (85, 255)] {
                assert!(shown.curve.at(t as f32).abs_diff(want) <= 1, "{t} °C");
            }
            for preset in Preset::ALL {
                let want = cfg(preset, 8);
                let new = chip.encode(&old, &want).unwrap();
                chip.write(&io, 1, &new).unwrap();
                let shown = chip.decode(&chip.read(&io, 1).unwrap()).unwrap();
                assert_eq!((shown.source, shown.hyst), (8, 2));
                for t in 0..=want.curve.0[POINTS - 2].t {
                    let d = shown.curve.at(t.into()) as i32 - want.curve.at(t.into()) as i32;
                    assert!((-2..=14).contains(&d), "{preset:?} at {t} °C: {d}");
                }
            }
            let inside = |a: u64| (base + 0x60..base + 0x6C).contains(&a) || a == base + 0x47;
            assert!(io.writes.borrow().iter().all(|w| inside(w.0)));
            chip.write(&io, 1, &old).unwrap();
            assert_eq!(chip.read(&io, 1).unwrap(), old);
        }
    }

    #[test]
    fn the_light_controller_can_drive_fans() {
        for (version, starts, rpm_at) in
            [([1, 0], vec![0x30, 0x60], 0x0A), ([2, 0], vec![0x30, 0x60, 0x90, 0xC0], 0x10)]
        {
            for io in [Fake::board(), Fake::ports_only()] {
                let table = SECOND_BASE + 0xC00;
                let block: Vec<u8> = (0..43).map(|i| io.get(AT + 0x50 + i)).collect();
                io.set(table, &version);
                for &s in &starts {
                    io.set(table + s, &block);
                }
                io.set(table + rpm_at + 2, &[0xE8, 0x03]);
                let (second, third) = find(&io);
                assert!(second.is_some());
                let third = third.expect("third controller");
                assert_eq!((third.fans(), third.name()), (starts.len(), "RGB"));
                assert_eq!(third.sample(&io).unwrap().rpm[..2], [0, 1000]);
                let last = starts.len() - 1;
                let new = third.encode(&block, &cfg(Preset::Normal, 2)).unwrap();
                third.write(&io, last, &new).unwrap();
                assert_eq!(third.read(&io, last).unwrap(), new);
                let area = table + starts[last]..table + starts[last] + 43;
                assert!(io.writes.borrow().iter().all(|w| area.contains(&w.0)));
                assert_eq!(third.stop(&io, 9), Ok(None));
            }
        }
    }

    #[test]
    fn the_firmware_is_told_to_let_go_first() {
        let io = Fake::board();
        let chip = find(&io).0.unwrap();
        let before = io.mem.borrow().clone();
        assert_eq!(chip.stop(&io, 1), Ok(Some([0, 0x32, 0])));
        assert_eq!(hands_off([0, 0x32, 0]), [0, 0x32, 0], "nothing to do");
        // The BIOS had switched it on: the temperature limit is in place before
        // the switch, and both belong to this header only.
        chip.set_stop(&io, 1, [1, 0x32, 45]).unwrap();
        assert_eq!((io.get(AT + 0xE4), io.get(AT + 0xE5)), (0, 0b10));
        assert_eq!((io.get(AT + 0xE9), io.get(AT + 0xEA)), (0x32, 45));
        assert_eq!(io.writes.borrow().last(), Some(&(AT + 0xE5, 0b10)));
        chip.set_stop(&io, 8, [1, 0x38, 40]).unwrap();
        assert_eq!((io.get(AT + 0xE4), io.get(AT + 0xE5)), (1, 0b10));
        // Taking over leaves it on, with a limit that is never reached.
        io.writes.borrow_mut().clear();
        chip.set_stop(&io, 1, hands_off([1, 0x32, 45])).unwrap();
        assert_eq!(*io.writes.borrow(), [(AT + 0xEA, 1)]);
        assert!(io.pauses.borrow().is_empty());
        chip.set_stop(&io, 1, [0, 0x32, 0]).unwrap();
        // Switching it off while it may hold a header: first the limit, then a
        // pause, then off.
        io.writes.borrow_mut().clear();
        chip.set_stop(&io, 8, [0, 0x38, 0]).unwrap();
        assert_eq!(*io.writes.borrow(), [(AT + 0xF8, 1), (AT + 0xE4, 0), (AT + 0xF8, 0)]);
        assert_eq!(*io.pauses.borrow(), [LET_GO_MS]);
        assert_eq!(*io.mem.borrow(), before);
        assert_eq!(hands_off([0, 0x32, 45]), [1, 0x32, 1], "may still be held");
        assert_eq!(chip.set_stop(&io, 9, [1, 0, 40]), Err(HwError::NoInterface));
    }

    #[test]
    fn a_changed_table_is_not_written() {
        let io = Fake::board();
        let chip = find(&io).0.unwrap();
        let raw = chip.read(&io, 0).unwrap();
        io.set(AT, &[2, 0]);
        let new = chip.encode(&raw, &cfg(Preset::Full, 2)).unwrap();
        assert_eq!(chip.write(&io, 0, &new), Err(HwError::NoInterface));
        assert_eq!(chip.set_stop(&io, 0, [1, 0x32, 40]), Err(HwError::NoInterface));
        assert!(io.writes.borrow().is_empty());
    }
}
