//! The main Super I/O chip: temperatures, fan speeds, voltages, fan curves.
//!
//! Two generations are in use:
//!
//! - *modern* (IT8689E, IT8696E, IT8698E, IT8688E version 2): a curve has ten
//!   segments, each with its own power and slope, spread over register banks 2
//!   and 3;
//! - *classic* (IT8686E, other IT8688E): one slope from the start point and up
//!   to three changes of slope.
//!
//! The registers are mapped into memory. On boards whose BIOS has no memory
//! access methods they are reached through an index and a data port instead.

use std::cell::Cell;

use super::bent::{BENDS, Bent, sign_size};
use super::curve::{Curve, FanCfg, MAX_HYST, Point};
use super::sio::{
    FanChip, PORT_MAIN, assemble, begun, chip_id, config, configure, device_config, rpm, slope8, temperature,
};
use super::wmi::{Lock, PhysIo};
use super::{Hw, HwError};
use crate::win::NamedLock;

/// ITE's vendor number in register 0x58.
const VENDOR_ITE: u8 = 0x90;
const REG_VENDOR: u8 = 0x58;
/// Bits 5–7 select the register bank when the ports are used.
const REG_BANK: u8 = 0x06;

pub const MAIN_FANS: usize = 6;
pub const MAIN_TEMPS: usize = 6;
pub const VOLTS: usize = 6;

/// Register addresses per channel.
const MAIN: [u8; MAIN_FANS] = [0x60, 0x68, 0x70, 0x78, 0xA0, 0xA8];
const CTRL: [u8; MAIN_FANS] = [0x15, 0x16, 0x17, 0x7F, 0xA7, 0xAF];
const TACH: [(u8, u8); MAIN_FANS] =
    [(0x18, 0x0D), (0x19, 0x0E), (0x1A, 0x0F), (0x81, 0x80), (0x83, 0x82), (0x4D, 0x4C)];
const START_PWM: [u8; MAIN_FANS] = [0x70, 0x76, 0x80, 0x86, 0x90, 0x96];

/// Voltage dividers (Vcore, +3.3 V, +12 V, +5 V, SoC, Misc).
const VOLT_SCALE: [f32; VOLTS] = [1.0, 1.649, 6.0, 2.5, 1.0, 1.0];
const VOLT_STEP: f32 = 0.012;

/// Automatic mode in the control register. Without it the chip ignores the
/// curve and applies the start power as it is.
const AUTO: u8 = 0x80;
/// Marks an extra segment as active.
const VECTOR_ON: u8 = 0x80;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Path {
    /// Physical address of bank 0
    Memory(u64),
    /// Index port; the data port follows
    Ports(u16),
}

pub struct MainChip {
    pub id: u16,
    modern: bool,
    path: Path,
    bank: Cell<u8>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MainSample {
    pub temps: [Option<i16>; MAIN_TEMPS],
    pub rpm: [u16; MAIN_FANS],
    pub volts: [f32; VOLTS],
}

// ---------------------------------------------------------------- modern

/// Raw registers of one fan channel of a modern chip.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct MainRegs {
    /// Bank 0: temperatures for off, start and full speed, start power, slope,
    /// hysteresis, zone
    pub main: [u8; 7],
    pub ctrl: u8,
    /// Bank 2: three extra segments and the fraction of the main slope
    pub b2: [u8; 16],
    /// Bank 3: six extra segments
    pub b3: [u8; 16],
    pub start: [u8; 6],
}

impl MainRegs {
    const LEN: usize = 7 + 1 + 16 + 16 + 6;

    fn to_bytes(self) -> Vec<u8> {
        let mut v = Vec::with_capacity(Self::LEN);
        v.extend_from_slice(&self.main);
        v.push(self.ctrl);
        v.extend_from_slice(&self.b2);
        v.extend_from_slice(&self.b3);
        v.extend_from_slice(&self.start);
        v
    }

    fn from_bytes(b: &[u8]) -> Option<MainRegs> {
        if b.len() != Self::LEN {
            return None;
        }
        Some(MainRegs {
            main: b[..7].try_into().ok()?,
            ctrl: b[7],
            b2: b[8..24].try_into().ok()?,
            b3: b[24..40].try_into().ok()?,
            start: b[40..46].try_into().ok()?,
        })
    }

    /// The curve the chip applies.
    pub fn decode(&self) -> FanCfg {
        let (source, hyst) = ((self.ctrl >> 3) & 7, (self.main[5] & 0x1F).min(MAX_HYST));
        if self.ctrl & AUTO == 0 {
            return FanCfg { source, hyst, curve: Curve::flat(self.main[3]), stop: None };
        }
        let full = self.main[2];
        let mut pts = vec![Point { t: self.main[1], pwm: self.main[3] }];
        for k in 0..3 {
            let v = &self.b2[4 * k..4 * k + 4];
            if v[2] & VECTOR_ON != 0 {
                pts.push(Point { t: v[0], pwm: v[3] });
            }
        }
        for k in 0..6 {
            if self.b3[12] & (1 << k) != 0 {
                pts.push(Point { t: self.b3[2 * k], pwm: self.start[k] });
            }
        }
        FanCfg { source, hyst, curve: assemble(pts, full), stop: None }
    }

    /// Turns a setting into registers. Bits of unknown meaning are kept.
    pub fn encode(&self, cfg: &FanCfg) -> MainRegs {
        let mut r = *self;
        let p = cfg.points();
        let last = p.len() - 1;
        let full = p[last].t;
        // Past the end of the curve a segment stays at full power.
        let segment = |i: usize| if i < last { (p[i].t, slope8(p[i], p[i + 1]), p[i].pwm) } else { (full, 0, 255) };

        let (start, slope, pwm) = segment(0);
        r.main[0] = 0;
        r.main[1] = start;
        r.main[2] = full;
        r.main[3] = pwm;
        r.main[4] = (slope >> 3) as u8;
        r.main[5] = (self.main[5] & 0xE0) | cfg.hyst.min(MAX_HYST);
        r.ctrl = (self.ctrl & 0x47) | AUTO | ((cfg.source & 7) << 3);
        r.b2[12] = (self.b2[12] & 0x8F) | ((slope & 7) as u8) << 4;

        // A–C in bank 2: temperature, slope, {active, fraction}, power
        for k in 0..3 {
            let (t, s, pwm) = segment(k + 1);
            r.b2[4 * k] = t;
            r.b2[4 * k + 1] = (s >> 3) as u8;
            r.b2[4 * k + 2] = VECTOR_ON | (s & 7) as u8;
            r.b2[4 * k + 3] = pwm;
        }
        // D–I in bank 3
        let mut frac = [0u8; 6];
        for k in 0..6 {
            let (t, s, pwm) = segment(k + 4);
            r.b3[2 * k] = t;
            r.b3[2 * k + 1] = (s >> 3) as u8;
            r.start[k] = pwm;
            frac[k] = (s & 7) as u8;
        }
        r.b3[12] = (self.b3[12] & 0xC0) | 0x3F;
        for k in 0..3 {
            r.b3[13 + k] = frac[2 * k] | frac[2 * k + 1] << 4;
        }
        r
    }
}

// ---------------------------------------------------------------- classic

/// Raw registers of one fan channel of a classic chip.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ClassicRegs {
    /// Bank 0, as on the modern chips; the slope is in 1/8 steps
    pub main: [u8; 7],
    pub ctrl: u8,
    /// Bank 2, three times: temperature, {active, slope}, {source, hysteresis},
    /// {slope is negative}; then the temperature where the last segment ends
    pub b2: [u8; 13],
}

/// The slope gets smaller from here on.
const NEGATIVE: u8 = 0x80;

impl ClassicRegs {
    const LEN: usize = 7 + 1 + 13;

    fn to_bytes(self) -> Vec<u8> {
        [&self.main[..], &[self.ctrl], &self.b2].concat()
    }

    fn from_bytes(b: &[u8]) -> Option<ClassicRegs> {
        if b.len() != Self::LEN {
            return None;
        }
        Some(ClassicRegs { main: b[..7].try_into().ok()?, ctrl: b[7], b2: b[8..].try_into().ok()? })
    }

    fn bent(&self) -> Bent {
        let vectors = self.b2[..4 * BENDS].as_chunks::<4>().0;
        let bends = vectors.iter().filter(|v| v[1] & VECTOR_ON != 0).map(|v| {
            let size = (v[1] & 0x7F) as i32;
            (v[0], if v[3] & NEGATIVE != 0 { -size } else { size })
        });
        Bent {
            start: Point { t: self.main[1], pwm: self.main[3] },
            slope: self.main[4] & 0x7F,
            bends: bends.collect(),
            full: self.main[2],
        }
    }

    pub fn decode(&self) -> FanCfg {
        let (source, hyst) = ((self.ctrl >> 3) & 7, (self.main[5] & 0x1F).min(MAX_HYST));
        let curve = if self.ctrl & AUTO == 0 { Curve::flat(self.main[3]) } else { self.bent().curve() };
        FanCfg { source, hyst, curve, stop: None }
    }

    pub fn encode(&self, cfg: &FanCfg) -> ClassicRegs {
        let b = Bent::fit(&cfg.points());
        let (source, hyst) = (cfg.source & 7, cfg.hyst.min(MAX_HYST));
        let mut r = *self;
        r.main[..5].copy_from_slice(&[0, b.start.t, b.full, b.start.pwm, b.slope]);
        r.main[5] = (self.main[5] & 0xE0) | hyst;
        r.ctrl = (self.ctrl & 0x47) | AUTO | source << 3;
        for k in 0..BENDS {
            let v = match b.bends.get(k) {
                Some(&(t, change)) => {
                    let (negative, size) = sign_size(change);
                    [t, VECTOR_ON | size, source << 5 | hyst, if negative { NEGATIVE } else { 0 }]
                }
                None => [b.full, 0, 0, 0],
            };
            r.b2[4 * k..4 * k + 4].copy_from_slice(&v);
        }
        r.b2[4 * BENDS] = b.full;
        r
    }
}

// ---------------------------------------------------------------- chip

/// Holds the locks and selects the bank again that was selected before.
struct Session<'a> {
    chip: &'a MainChip,
    io: &'a dyn PhysIo,
    bank: u8,
    _locks: [Option<NamedLock>; 2],
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        let _ = self.chip.select_bank(self.io, self.bank);
    }
}

const KEY: [u8; 4] = [0x87, 0x01, 0x55, 0x55];

impl MainChip {
    /// Looks for the chip behind port 0x2E. Only identifies it and reads where
    /// its registers are.
    pub fn find(io: &dyn PhysIo) -> Hw<Option<MainChip>> {
        let (id, version, map, port) = {
            let _isa = io.lock(Lock::Isa)?;
            let _cfg = io.lock(Lock::Config2e)?;
            configure(io, PORT_MAIN, KEY, || {
                let id = chip_id(io, PORT_MAIN)?;
                if !matches!(id, 0x8686 | 0x8688 | 0x8689 | 0x8696 | 0x8698) {
                    return Ok((id, 0, 0, None));
                }
                let version = config(io, PORT_MAIN, 0x22)? & 0x0F;
                Ok((id, version, config(io, PORT_MAIN, 0x24)?, monitor_port(io, PORT_MAIN)?))
            })?
        };
        let modern = match id {
            0x8689 | 0x8696 | 0x8698 => true,
            0x8688 => version == 2,
            0x8686 => false,
            _ => return Ok(None),
        };
        let new = |path| MainChip { id, modern, path, bank: Cell::new(0) };
        // The IT8686E has no memory window; the bit means something else there.
        if id != 0x8686 && map & 0x20 != 0 {
            let base = 0xF000_0000 + (((map & 0x0F) as u64) << 24) + (((map >> 6) & 3) as u64) * 0x10_0000;
            io.allow(base, 0x400);
            let chip = new(Path::Memory(base));
            match chip.is_ite(io) {
                Ok(true) => return Ok(Some(chip)),
                Err(e @ (HwError::Busy | HwError::AccessDenied)) => return Err(e),
                // Older BIOS versions have no methods for memory.
                _ => {}
            }
        }
        let Some(port) = port else { return Ok(None) };
        io.allow_ports(port);
        let chip = new(Path::Ports(port));
        Ok(chip.is_ite(io)?.then_some(chip))
    }

    fn is_ite(&self, io: &dyn PhysIo) -> Hw<bool> {
        let _s = self.session(io)?;
        Ok(self.rd(io, 0, REG_VENDOR)? == VENDOR_ITE)
    }

    fn session<'a>(&'a self, io: &'a dyn PhysIo) -> Hw<Session<'a>> {
        let main = io.lock(Lock::MainEc)?;
        let (isa, bank) = match self.path {
            Path::Memory(_) => (None, 0),
            Path::Ports(port) => (io.lock(Lock::Isa)?, config(io, port, REG_BANK)? >> 5),
        };
        self.bank.set(bank);
        Ok(Session { chip: self, io, bank, _locks: [isa, main] })
    }

    fn select_bank(&self, io: &dyn PhysIo, bank: u8) -> Hw<()> {
        if let Path::Ports(port) = self.path
            && self.bank.get() != bank
        {
            let old = config(io, port, REG_BANK)?;
            io.out8(port, REG_BANK)?;
            io.out8(port + 1, (old & 0x1F) | bank << 5)?;
            self.bank.set(bank);
        }
        Ok(())
    }

    fn rd(&self, io: &dyn PhysIo, bank: u8, reg: u8) -> Hw<u8> {
        match self.path {
            Path::Memory(base) => io.read8(base + 0x100 * bank as u64 + reg as u64),
            Path::Ports(port) => {
                self.select_bank(io, bank)?;
                config(io, port, reg)
            }
        }
    }

    fn wr(&self, io: &dyn PhysIo, bank: u8, reg: u8, v: u8) -> Hw<()> {
        match self.path {
            Path::Memory(base) => io.write8(base + 0x100 * bank as u64 + reg as u64, v),
            Path::Ports(port) => {
                self.select_bank(io, bank)?;
                io.out8(port, reg)?;
                io.out8(port + 1, v)
            }
        }
    }

    fn quad(&self, io: &dyn PhysIo, bank: u8, reg: u8) -> Hw<[u8; 4]> {
        if let Path::Memory(base) = self.path {
            return Ok(io.read32(base + 0x100 * bank as u64 + reg as u64)?.to_le_bytes());
        }
        let mut b = [0; 4];
        for (i, v) in b.iter_mut().enumerate() {
            *v = self.rd(io, bank, reg + i as u8)?;
        }
        Ok(b)
    }

    fn row(&self, io: &dyn PhysIo, bank: u8, reg: u8) -> Hw<[u8; 16]> {
        let mut b = [0; 16];
        for (i, c) in b.as_chunks_mut().0.iter_mut().enumerate() {
            *c = self.quad(io, bank, reg + 4 * i as u8)?;
        }
        Ok(b)
    }

    pub fn sample(&self, io: &dyn PhysIo) -> Hw<MainSample> {
        let _s = self.session(io)?;
        // Reads of four bytes: eight calls per round are enough.
        let mut r = [0u8; 256];
        for at in [0x0C, 0x18, 0x20, 0x24, 0x28, 0x2C, 0x4C, 0x80] {
            r[at as usize..at as usize + 4].copy_from_slice(&self.quad(io, 0, at)?);
        }
        Ok(MainSample {
            temps: std::array::from_fn(|i| temperature(r[0x29 + i])),
            rpm: std::array::from_fn(|i| {
                let (hi, lo) = TACH[i];
                rpm(u16::from_be_bytes([r[hi as usize], r[lo as usize]]))
            }),
            volts: std::array::from_fn(|i| r[0x20 + i] as f32 * VOLT_STEP * VOLT_SCALE[i]),
        })
    }

    fn read_head(&self, io: &dyn PhysIo, ch: usize) -> Hw<([u8; 7], u8)> {
        let a = self.quad(io, 0, MAIN[ch])?;
        let b = self.quad(io, 0, MAIN[ch] + 4)?;
        Ok(([a[0], a[1], a[2], a[3], b[0], b[1], b[2]], self.rd(io, 0, CTRL[ch])?))
    }

    fn read_modern(&self, io: &dyn PhysIo, ch: usize) -> Hw<MainRegs> {
        let (main, ctrl) = self.read_head(io, ch)?;
        let row = 0x10 * (ch as u8 + 1);
        let mut start = [0; 6];
        for (k, s) in start.iter_mut().enumerate() {
            *s = self.rd(io, 3, START_PWM[ch] + k as u8)?;
        }
        let mut b2 = self.row(io, 2, row)?;
        // The last three bytes are live measurements, not settings; they are
        // never written.
        b2[13..].fill(0);
        Ok(MainRegs { main, ctrl, b2, b3: self.row(io, 3, row)?, start })
    }

    fn read_classic(&self, io: &dyn PhysIo, ch: usize) -> Hw<ClassicRegs> {
        let (main, ctrl) = self.read_head(io, ch)?;
        let b2 = self.row(io, 2, 0x10 * (ch as u8 + 1))?;
        Ok(ClassicRegs { main, ctrl, b2: b2[..13].try_into().unwrap() })
    }

    fn check_vendor(&self, io: &dyn PhysIo) -> Hw<()> {
        if self.rd(io, 0, REG_VENDOR)? == VENDOR_ITE { Ok(()) } else { Err(HwError::NoInterface) }
    }

    /// Only bytes that change are written; extra segments stay switched off
    /// while they are being changed.
    fn write_modern(&self, io: &dyn PhysIo, ch: usize, new: &MainRegs) -> Hw<()> {
        let _s = self.session(io)?;
        self.check_vendor(io)?;
        let old = self.read_modern(io, ch)?;
        let row = 0x10 * (ch as u8 + 1);
        let put = |bank: u8, reg: u8, was: u8, v: u8| if was == v { Ok(()) } else { begun(self.wr(io, bank, reg, v)) };

        for k in 0..6 {
            put(0, MAIN[ch] + k as u8, old.main[k], new.main[k])?;
        }
        put(0, CTRL[ch], old.ctrl, new.ctrl)?;
        put(2, row + 12, old.b2[12], new.b2[12])?;

        let same_vectors = old.b2[..12] == new.b2[..12] && old.b3[..] == new.b3[..] && old.start == new.start;
        if !same_vectors {
            // Switch the segments off, write the values, switch them on last.
            for k in 0..3 {
                put(2, row + 4 * k + 2, old.b2[4 * k as usize + 2], new.b2[4 * k as usize + 2] & !VECTOR_ON)?;
            }
            put(3, row + 12, old.b3[12], new.b3[12] & 0xC0)?;
            for k in 0..3u8 {
                for j in [0, 1, 3] {
                    let i = (4 * k + j) as usize;
                    put(2, row + i as u8, old.b2[i], new.b2[i])?;
                }
            }
            for k in 0..6u8 {
                let i = 2 * k as usize;
                put(3, row + i as u8, old.b3[i], new.b3[i])?;
                put(3, row + i as u8 + 1, old.b3[i + 1], new.b3[i + 1])?;
                put(3, START_PWM[ch] + k, old.start[k as usize], new.start[k as usize])?;
            }
            for k in 13..16u8 {
                put(3, row + k, old.b3[k as usize], new.b3[k as usize])?;
            }
            for k in 0..3u8 {
                let i = 4 * k as usize + 2;
                put(2, row + i as u8, new.b2[i] & !VECTOR_ON, new.b2[i])?;
            }
            put(3, row + 12, new.b3[12] & 0xC0, new.b3[12])?;
        }

        let now = begun(self.read_modern(io, ch))?;
        let same = now.main[..6] == new.main[..6]
            && now.ctrl == new.ctrl
            && now.b2[..13] == new.b2[..13]
            && now.b3 == new.b3
            && now.start == new.start;
        if same { Ok(()) } else { Err(HwError::Verify) }
    }

    fn write_classic(&self, io: &dyn PhysIo, ch: usize, new: &ClassicRegs) -> Hw<()> {
        let _s = self.session(io)?;
        self.check_vendor(io)?;
        let old = self.read_classic(io, ch)?;
        let row = 0x10 * (ch as u8 + 1);
        let put = |bank: u8, reg: u8, was: u8, v: u8| if was == v { Ok(()) } else { begun(self.wr(io, bank, reg, v)) };
        for k in 0..6 {
            put(0, MAIN[ch] + k as u8, old.main[k], new.main[k])?;
        }
        put(0, CTRL[ch], old.ctrl, new.ctrl)?;
        if old.b2 != new.b2 {
            for k in 0..3usize {
                put(2, row + 4 * k as u8 + 1, old.b2[4 * k + 1], new.b2[4 * k + 1] & !VECTOR_ON)?;
            }
            for i in (0..13usize).filter(|i| ![1, 5, 9].contains(i)) {
                put(2, row + i as u8, old.b2[i], new.b2[i])?;
            }
            for k in 0..3usize {
                let i = 4 * k + 1;
                put(2, row + i as u8, new.b2[i] & !VECTOR_ON, new.b2[i])?;
            }
        }
        let now = begun(self.read_classic(io, ch))?;
        let same = now.main[..6] == new.main[..6] && now.ctrl == new.ctrl && now.b2 == new.b2;
        if same { Ok(()) } else { Err(HwError::Verify) }
    }
}

impl FanChip for MainChip {
    fn read(&self, io: &dyn PhysIo, fan: usize) -> Hw<Vec<u8>> {
        let _s = self.session(io)?;
        Ok(if self.modern { self.read_modern(io, fan)?.to_bytes() } else { self.read_classic(io, fan)?.to_bytes() })
    }

    fn write(&self, io: &dyn PhysIo, fan: usize, raw: &[u8]) -> Hw<()> {
        if self.modern {
            self.write_modern(io, fan, &MainRegs::from_bytes(raw).ok_or(HwError::NoInterface)?)
        } else {
            self.write_classic(io, fan, &ClassicRegs::from_bytes(raw).ok_or(HwError::NoInterface)?)
        }
    }

    fn len(&self) -> usize {
        if self.modern { MainRegs::LEN } else { ClassicRegs::LEN }
    }

    fn decode(&self, raw: &[u8]) -> Option<FanCfg> {
        Some(if self.modern { MainRegs::from_bytes(raw)?.decode() } else { ClassicRegs::from_bytes(raw)?.decode() })
    }

    fn encode(&self, raw: &[u8], cfg: &FanCfg) -> Option<Vec<u8>> {
        Some(if self.modern {
            MainRegs::from_bytes(raw)?.encode(cfg).to_bytes()
        } else {
            ClassicRegs::from_bytes(raw)?.encode(cfg).to_bytes()
        })
    }
}

/// Index port of a chip's monitoring registers, from logical device 4. The chip
/// has to be in configuration mode.
pub(super) fn monitor_port(io: &dyn PhysIo, port: u16) -> Hw<Option<u16>> {
    let [on, hi, lo] = device_config(io, port, 4, [0x30, 0x60, 0x61])?;
    let base = u16::from_be_bytes([hi, lo]);
    Ok((on & 1 != 0 && base & 7 == 0 && (0x200..0x1000).contains(&base)).then_some(base + 5))
}

#[cfg(test)]
mod tests {
    use super::super::curve::{POINTS, Preset, Role};
    use super::super::fake::{Fake, MAIN_BASE};
    use super::*;

    fn curve(p: [(u8, u8); POINTS]) -> Curve {
        Curve(p.map(|(t, pwm)| Point { t, pwm }))
    }

    /// The curves in GCC's settings file. Its first point is always at 0 °C and
    /// is left out here.
    fn gcc(fan: usize) -> FanCfg {
        let (source, c) = match fan {
            0 => (2, [(20, 64), (40, 64), (50, 64), (65, 90), (75, 128), (80, 181), (85, 255)]),
            1 => (2, [(20, 91), (40, 91), (50, 91), (60, 91), (70, 116), (75, 129), (85, 255)]),
            2 | 3 => (0, [(20, 63), (30, 111), (40, 159), (45, 183), (50, 207), (55, 231), (60, 255)]),
            4 => (2, [(20, 230), (30, 231), (40, 231), (50, 231), (59, 231), (70, 231), (80, 255)]),
            _ => unreachable!(),
        };
        FanCfg { source, hyst: 3, curve: curve(c), stop: None }
    }

    fn full(source: u8) -> FanCfg {
        FanCfg { source, hyst: 3, curve: Curve::full(), stop: None }
    }

    fn find(io: &Fake) -> MainChip {
        MainChip::find(io).unwrap().expect("main chip")
    }

    fn regs(chip: &MainChip, io: &Fake, fan: usize) -> MainRegs {
        MainRegs::from_bytes(&chip.read(io, fan).unwrap()).unwrap()
    }

    /// What the hardware of a modern chip applies, from ITE's description.
    fn applied(r: &MainRegs, t: u8) -> u8 {
        if t >= r.main[2] {
            return 255;
        }
        let mut seg = (r.main[1], r.main[3], (r.main[4] as u32) << 3 | (r.b2[12] as u32 >> 4 & 7));
        for k in 0..3 {
            let v = &r.b2[4 * k..4 * k + 4];
            if v[2] & 0x80 != 0 && t >= v[0] {
                seg = (v[0], v[3], (v[1] as u32) << 3 | (v[2] as u32 & 7));
            }
        }
        for k in 0..6 {
            let nib = r.b3[13 + k / 2] >> (4 * (k % 2)) & 7;
            if r.b3[12] & 1 << k != 0 && t >= r.b3[2 * k] {
                seg = (r.b3[2 * k], r.start[k], (r.b3[2 * k + 1] as u32) << 3 | nib as u32);
            }
        }
        (seg.1 as u32 + t.saturating_sub(seg.0) as u32 * seg.2 / 8).min(255) as u8
    }

    #[test]
    fn is_found_in_memory_and_behind_ports() {
        let io = Fake::board();
        let chip = find(&io);
        assert_eq!((chip.id, chip.modern, chip.path), (0x8696, true, Path::Memory(MAIN_BASE)));
        io.assert_clean();
        let io = Fake::ports_only();
        assert_eq!(find(&io).path, Path::Ports(0xA45));
        io.assert_clean();
        // The memory window is closed: the ports still work.
        let io = Fake::board();
        io.configure(0, None, 0x24, 0x4E);
        assert_eq!(find(&io).path, Path::Ports(0xA45));
        assert!(io.writes.borrow().is_empty(), "finding a chip must not write to it");
    }

    #[test]
    fn unknown_chips_are_left_alone() {
        let io = Fake::board();
        io.configure(0, None, 0x21, 0x28);
        assert!(MainChip::find(&io).unwrap().is_none());
        // The right number, but not ITE's registers behind it.
        let io = Fake::board();
        io.set(MAIN_BASE + 0x58, &[0x5C]);
        assert!(MainChip::find(&io).unwrap().is_none());
        // Neither a memory window nor ports.
        let io = Fake::ports_only();
        io.configure(0, Some(4), 0x30, 0);
        assert!(MainChip::find(&io).unwrap().is_none());
        assert!(io.writes.borrow().is_empty());
        io.assert_clean();
    }

    #[test]
    fn generations_are_told_apart() {
        for (id, version, modern) in
            [(0x86, 0, false), (0x88, 1, false), (0x88, 2, true), (0x89, 1, true), (0x96, 0, true), (0x98, 0, true)]
        {
            let io = Fake::board();
            io.configure(0, None, 0x21, id);
            io.configure(0, None, 0x22, version);
            let chip = find(&io);
            assert_eq!(chip.modern, modern, "IT86{id:02X} version {version}");
            assert_eq!(chip.path == Path::Ports(0xA45), id == 0x86);
        }
    }

    #[test]
    fn reads_the_sensors_of_a_real_board() {
        for io in [Fake::board(), Fake::ports_only()] {
            let s = find(&io).sample(&io).unwrap();
            assert_eq!(s.temps, [Some(33), Some(40), Some(47), Some(44), Some(39), None]);
            assert_eq!(s.rpm, [842, 945, 0, 0, 2884, 0]);
            for (v, want) in s.volts.iter().zip([1.14, 3.305, 12.10, 4.98, 1.248, 1.152]) {
                assert!((v - want).abs() < 0.01, "{v} != {want}");
            }
            io.assert_clean();
        }
    }

    #[test]
    fn decodes_the_curves_gcc_wrote() {
        for io in [Fake::board(), Fake::ports_only()] {
            let chip = find(&io);
            for fan in 0..5 {
                assert_eq!(chip.decode(&chip.read(&io, fan).unwrap()), Some(gcc(fan)), "fan {fan}");
            }
            io.assert_clean();
        }
    }

    #[test]
    fn writing_gccs_curve_changes_nothing_that_matters() {
        let io = Fake::board();
        let chip = find(&io);
        for fan in 0..5 {
            let old = regs(&chip, &io, fan);
            let new = old.encode(&gcc(fan));
            assert_eq!(new.main[..4], old.main[..4], "fan {fan}");
            assert_eq!(new.main[5..], old.main[5..], "fan {fan}");
            assert_eq!(new.ctrl, old.ctrl, "fan {fan}");
            assert_eq!(new.b2[12] & 0x8F, old.b2[12] & 0x8F);
            assert_eq!(new.b2[13..], old.b2[13..], "unknown bytes have to stay");
            for k in 0..3 {
                assert_eq!((new.b2[4 * k], new.b2[4 * k + 3]), (old.b2[4 * k], old.b2[4 * k + 3]));
            }
            assert_eq!(new.start, old.start, "fan {fan}");
            for t in 0..=100 {
                let (a, b) = (applied(&old, t), applied(&new, t));
                assert!(a.abs_diff(b) <= 3, "fan {fan} at {t} °C: {a} / {b}");
            }
        }
    }

    #[test]
    fn the_chip_applies_what_was_drawn() {
        let io = Fake::board();
        let old = regs(&find(&io), &io, 1);
        for role in [Role::Cpu, Role::Pump, Role::Case, Role::Board] {
            for preset in Preset::ALL {
                let cfg = FanCfg { source: 2, hyst: 4, curve: Curve::preset(preset, role), stop: None };
                let r = old.encode(&cfg);
                for t in 0..=100u8 {
                    let (hw, want) = (applied(&r, t), cfg.curve.at(t as f32));
                    assert!(hw.abs_diff(want) <= 3, "{preset:?} {role:?} at {t} °C: {hw} / {want}");
                }
                assert_eq!(r.decode(), cfg);
                assert_eq!(MainRegs::from_bytes(&r.to_bytes()), Some(r));
            }
        }
    }

    #[test]
    fn the_chip_keeps_a_cool_fan_without_power() {
        let io = Fake::board();
        let old = regs(&find(&io), &io, 1);
        for limit in [25, 45, 60] {
            for preset in Preset::ALL {
                let cfg = FanCfg { source: 0, hyst: 3, curve: Curve::preset(preset, Role::Case), stop: Some(limit) };
                let r = old.encode(&cfg);
                for t in 0..=100u8 {
                    let (hw, want) = (applied(&r, t), if t < limit { 0 } else { cfg.curve.at(t as f32) });
                    assert!(hw.abs_diff(want) <= 3, "{preset:?}, limit {limit}, {t} °C: {hw} / {want}");
                }
            }
        }
    }

    #[test]
    fn write_and_restore_leave_the_chip_identical() {
        for io in [Fake::board(), Fake::ports_only()] {
            let chip = find(&io);
            let before = io.mem.borrow().clone();
            let old = chip.read(&io, 1).unwrap();
            let new = chip.encode(&old, &full(2)).unwrap();
            chip.write(&io, 1, &new).unwrap();
            assert_eq!(chip.read(&io, 1).unwrap(), new);
            let r = MainRegs::from_bytes(&new).unwrap();
            assert!((0..=100).all(|t| applied(&r, t) == 255));
            // Only registers of this fan may have been touched.
            let allowed = |a: u64| {
                let (bank, reg) = ((a - MAIN_BASE) >> 8, a & 0xFF);
                match bank {
                    0 => (0x68..0x6E).contains(&reg) || reg == 0x16,
                    2 => (0x20..0x2D).contains(&reg),
                    3 => (0x20..0x30).contains(&reg) || (0x76..0x7C).contains(&reg),
                    _ => false,
                }
            };
            assert!(io.writes.borrow().iter().all(|&(a, _)| allowed(a)));
            chip.write(&io, 1, &old).unwrap();
            assert_eq!(*io.mem.borrow(), before, "restoring has to bring back every byte");
            io.assert_clean();
        }
    }

    #[test]
    fn manual_mode_is_shown_as_constant_power() {
        let io = Fake::board();
        let chip = find(&io);
        let ctrl = regs(&chip, &io, 1).ctrl;
        io.set(MAIN_BASE + 0x16, &[0x50]);
        io.set(MAIN_BASE + 0x6B, &[120]);
        let now = chip.read(&io, 1).unwrap();
        let shown = chip.decode(&now).unwrap();
        assert_eq!((shown.source, shown.curve.at(0.0), shown.curve.at(60.0)), (2, 120, 120));
        // A new curve switches automatic mode on again.
        chip.write(&io, 1, &chip.encode(&now, &gcc(1)).unwrap()).unwrap();
        assert_eq!(regs(&chip, &io, 1).ctrl, ctrl);
        assert_eq!(regs(&chip, &io, 1).decode(), gcc(1));
    }

    #[test]
    fn live_counters_are_not_part_of_a_setting() {
        let io = Fake::board();
        let chip = find(&io);
        let old = chip.read(&io, 1).unwrap();
        io.set(MAIN_BASE + 0x22D, &[0x5A; 3]);
        assert_eq!(chip.read(&io, 1).unwrap(), old);
    }

    #[test]
    fn writing_the_same_values_touches_nothing() {
        let io = Fake::board();
        let chip = find(&io);
        chip.write(&io, 0, &chip.read(&io, 0).unwrap()).unwrap();
        assert!(io.writes.borrow().is_empty());
        assert_eq!(chip.write(&io, 0, &[1, 2, 3]), Err(HwError::NoInterface));
    }

    #[test]
    fn a_register_that_does_not_stick_is_reported() {
        let io = Fake::board();
        let chip = find(&io);
        *io.stuck.borrow_mut() = Some(MAIN_BASE + 0x6B);
        let new = chip.encode(&chip.read(&io, 1).unwrap(), &full(2)).unwrap();
        assert_eq!(chip.write(&io, 1, &new), Err(HwError::Verify));
    }

    /// An IT8686E with a curve as GCC writes it: 100 at 30 °C, 1.5 per degree,
    /// from 50 °C on 2.5, from 70 °C on 2.25; full speed at 85 °C.
    fn classic() -> Fake {
        let io = Fake::board();
        io.configure(0, None, 0x21, 0x86);
        io.set(MAIN_BASE + 0x68, &[0, 30, 85, 100, 12, 3, 0xFF]);
        io.set(MAIN_BASE + 0x16, &[0x90]);
        io.set(MAIN_BASE + 0x220, &[50, 0x88, 0x43, 0, 70, 0x82, 0x43, 0x80, 85, 0, 0, 0, 85]);
        io
    }

    #[test]
    fn classic_curves_are_read_right() {
        let io = classic();
        let chip = find(&io);
        let cfg = chip.decode(&chip.read(&io, 1).unwrap()).unwrap();
        assert_eq!((cfg.source, cfg.hyst), (2, 3));
        for (t, want) in [(20, 100), (30, 100), (40, 115), (50, 130), (60, 155), (70, 180), (80, 202), (85, 255)] {
            let have = cfg.curve.at(t as f32);
            assert!(have.abs_diff(want) <= 1, "{t} °C: {have} / {want}");
        }
        io.assert_clean();
    }

    #[test]
    fn classic_curves_are_written_and_restored() {
        let io = classic();
        let chip = find(&io);
        let before = io.mem.borrow().clone();
        let old = chip.read(&io, 1).unwrap();
        assert_eq!(old.len(), 21);
        for preset in Preset::ALL {
            let cfg = FanCfg { source: 4, hyst: 6, curve: Curve::preset(preset, Role::Case), stop: None };
            let new = chip.encode(&chip.read(&io, 1).unwrap(), &cfg).unwrap();
            chip.write(&io, 1, &new).unwrap();
            assert_eq!(chip.read(&io, 1).unwrap(), new);
            let shown = chip.decode(&new).unwrap();
            assert_eq!((shown.source, shown.hyst), (4, 6));
            for t in 0..=cfg.curve.0[POINTS - 2].t {
                let (have, want) = (shown.curve.at(t.into()) as i32, cfg.curve.at(t.into()) as i32);
                assert!((-2..=14).contains(&(have - want)), "{preset:?} at {t} °C: {have} / {want}");
            }
        }
        let allowed = |a: u64| {
            let (bank, reg) = ((a - MAIN_BASE) >> 8, a & 0xFF);
            match bank {
                0 => (0x68..0x6E).contains(&reg) || reg == 0x16,
                2 => (0x20..0x2D).contains(&reg),
                _ => false,
            }
        };
        assert!(io.writes.borrow().iter().all(|&(a, _)| allowed(a)));
        chip.write(&io, 1, &old).unwrap();
        assert_eq!(*io.mem.borrow(), before);
        io.assert_clean();
    }

    #[test]
    fn segments_are_off_while_they_change() {
        for io in [Fake::board(), classic()] {
            let chip = find(&io);
            // The switches of the bank 2 segments, and which bytes they cover.
            let switch = if chip.modern { 2 } else { 1 };
            let mut on = [0u64, 4, 8].map(|i| io.get(MAIN_BASE + 0x220 + i + switch as u64) & VECTOR_ON != 0);
            assert!(on.contains(&true));
            let new = chip.encode(&chip.read(&io, 1).unwrap(), &full(2)).unwrap();
            chip.write(&io, 1, &new).unwrap();
            for &(a, v) in io.writes.borrow().iter().filter(|w| (0x220..0x22C).contains(&(w.0 - MAIN_BASE))) {
                let (k, i) = (((a & 0xF) / 4) as usize, (a & 3) as usize);
                if i == switch {
                    on[k] = v & VECTOR_ON != 0;
                } else {
                    assert!(!on[k], "segment {k} changed while in use");
                }
            }
        }
    }
}
