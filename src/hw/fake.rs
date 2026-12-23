//! A board that lives in memory, for the tests.

use std::cell::RefCell;
use std::collections::HashMap;

use super::wmi::{Lock, PhysIo};
use super::{Hw, HwError};
use crate::win::NamedLock;

// Registers of a real X870 AORUS ELITE WIFI7 ICE (BIOS F13e) while GCC was in
// charge of its fans. The curves GCC had written are known.
const BANK0: &str = "19106080dfff0020ff9848403021caffffffff77c7d0d0c00302ffffffff19195fa7a8a66860738a8121282f2c27c980ff00ff00ff00ff00ff00ff00ff00ff007f7f7f7f7f7f5f40ad6ad40000000000ff187f7f7f40000090001b126500000000145540000300c00014555b000300ff00143c3f0503002e00143c3f050300c0ffffea00ffffffff000000000025000100000000ff101010429900000165f22f001450e6000300d07f7f968000000f98";
const BANK2: &str = "19100000dfff0020ff9848403021caff28008040320185404103865a0d0002002800805b3200805b3c02845b0d5bd3321e05806f2804849f2d0484b70d3af9191e05806f2804849f2d0484b70d0000001e0080e7280080e7320080e70d0000007f0000007f0000007f0000000dffffff";
const BANK3: &str = "19100000dfff0020ff9848403021caff4b0a500e551f5500550055003f64070046024b0c551f5500550055003f440700320437043c003c003c003c003f440000320437043c003c003c003c003f4400003b004602501f5000500050003f3007007f007f007f007f007f007f000000000080b5ffffffff7481ffffffffdddd0101cfe7ffffffffcfe7ffffffffdddd0101e7e7ffffffff000000000000dddd0300";
const SECOND: &str = "0100211a2f1919c924c91e000000000000cdcd740000000000000000000000000000000000000000000000000000000000000000000000000000000000000001000000000000000100000000000000003200143c3f28001e6f2800289f24002db7240032cf240037e724003cff00003cff00003cff00003cff000000000000003200143c3f28001e6f2800289f24002db7240032cf240037e724003cff00003cff00003cff00003cff000000000000003800143c3f28001e6f2800289f24002db7240032cf240037e724003cff00003cff00003cff00003cff000000000000000000000000000232003200300030003200000032003200380000000000000000";

pub const MAIN_BASE: u64 = 0xFE10_0000;
pub const SECOND_BASE: u64 = 0xFE11_0000;
/// Monitoring registers of the second chip. They have no address of their own.
pub const SECOND_MONITOR: u64 = 0x1_0000_0000;

/// Index ports of the two chips' monitoring registers.
const MONITORS: [(u16, u64); 2] = [(0xA45, MAIN_BASE), (0xA65, SECOND_MONITOR)];
/// "Logical device" of the registers every device shares.
const COMMON: u8 = 0xFF;

pub fn hex(s: &str) -> Vec<u8> {
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
}

#[derive(Default)]
struct State {
    index: [u8; 2],
    open: [usize; 2],
    device: [u8; 2],
    /// Index and bank of the monitoring registers
    monitor: [(u8, u8); 2],
    command: Vec<u8>,
    reply: Option<u8>,
}

pub struct Fake {
    pub mem: RefCell<HashMap<u64, u8>>,
    /// Configuration: chip, logical device, register
    pub cfg: RefCell<HashMap<(usize, u8, u8), u8>>,
    state: RefCell<State>,
    windows: RefCell<Vec<(u64, u64)>>,
    ports: RefCell<Vec<u16>>,
    pub writes: RefCell<Vec<(u64, u8)>>,
    /// A write to this address has no effect
    pub stuck: RefCell<Option<u64>>,
    /// The BIOS has methods for memory access
    pub memory: bool,
    pub pauses: RefCell<Vec<u64>>,
    /// Registers of the DDR5 modules, by slot
    pub modules: RefCell<HashMap<u8, Vec<(u8, u16)>>>,
}

impl Fake {
    pub fn board() -> Fake {
        let mut mem = HashMap::new();
        let mut put =
            |at: u64, data: &str| mem.extend(hex(data).into_iter().enumerate().map(|(i, b)| (at + i as u64, b)));
        put(MAIN_BASE, BANK0);
        put(MAIN_BASE + 0x200, BANK2);
        put(MAIN_BASE + 0x300, BANK3);
        put(SECOND_BASE + 0x900, SECOND);
        put(SECOND_MONITOR + 0x58, "90");
        let cfg = [
            ((0, COMMON, 0x20), 0x86),
            ((0, COMMON, 0x21), 0x96),
            ((0, COMMON, 0x22), 0x00),
            ((0, COMMON, 0x24), 0x6E),
            ((0, 4, 0x30), 1),
            ((0, 4, 0x60), 0x0A),
            ((0, 4, 0x61), 0x40),
            ((1, COMMON, 0x20), 0x86),
            ((1, COMMON, 0x21), 0x95),
            ((1, 4, 0x30), 1),
            ((1, 4, 0x60), 0x0A),
            ((1, 4, 0x61), 0x60),
            ((1, 0x0F, 0x30), 0x01),
            ((1, 0x0F, 0xF5), 0x00),
            ((1, 0x0F, 0xF6), 0x11),
            ((1, 0x0F, 0xFC), 0x0E),
        ];
        Fake {
            mem: RefCell::new(mem),
            cfg: RefCell::new(HashMap::from(cfg)),
            state: RefCell::new(State { device: [7, 4], ..State::default() }),
            windows: Default::default(),
            ports: Default::default(),
            writes: Default::default(),
            stuck: Default::default(),
            memory: true,
            pauses: Default::default(),
            modules: Default::default(),
        }
    }

    /// The same board with a BIOS that only has methods for ports.
    pub fn ports_only() -> Fake {
        Fake { memory: false, ..Fake::board() }
    }

    pub fn configure(&self, chip: usize, device: Option<u8>, reg: u8, value: u8) {
        self.cfg.borrow_mut().insert((chip, device.unwrap_or(COMMON), reg), value);
    }

    /// Writes test data without the checks.
    pub fn set(&self, at: u64, data: &[u8]) {
        self.mem.borrow_mut().extend(data.iter().enumerate().map(|(i, &b)| (at + i as u64, b)));
    }

    pub fn get(&self, at: u64) -> u8 {
        *self.mem.borrow().get(&at).unwrap_or(&0)
    }

    /// Everything a driver may leave behind is as it was before.
    pub fn assert_clean(&self) {
        let s = self.state.borrow();
        assert_eq!(s.open, [0, 0], "configuration mode has to be left");
        assert_eq!(s.device, [7, 4], "the selected device has to be restored");
        assert_eq!(s.monitor.map(|m| m.1), [0, 0], "bank 0 has to be selected");
    }

    fn window(&self, addr: u64) -> Hw<()> {
        if !self.memory {
            return Err(HwError::Win32(4201));
        }
        let ok = self.windows.borrow().iter().any(|&(b, l)| (b..b + l).contains(&addr));
        if ok { Ok(()) } else { Err(HwError::OutOfWindow) }
    }

    fn port(&self, port: u16) -> Hw<()> {
        let ok = matches!(port, 0x2E | 0x2F | 0x4E | 0x4F)
            || self.ports.borrow().iter().any(|&p| port == p || port == p + 1);
        if ok { Ok(()) } else { Err(HwError::OutOfWindow) }
    }

    fn store(&self, addr: u64, value: u8) {
        self.writes.borrow_mut().push((addr, value));
        if *self.stuck.borrow() != Some(addr) {
            self.mem.borrow_mut().insert(addr, value);
        }
    }

    /// The firmware behind the command ports works on the shared memory.
    fn command(&self, byte: u8, first: bool) {
        let mut s = self.state.borrow_mut();
        if first {
            s.command.clear();
        }
        s.command.push(byte);
        match s.command[..] {
            [0xB0, hi, lo] => s.reply = Some(self.get(SECOND_BASE + u16::from_be_bytes([hi, lo]) as u64)),
            [0xB1, hi, lo, v] => self.store(SECOND_BASE + u16::from_be_bytes([hi, lo]) as u64, v),
            _ => {}
        }
    }
}

const KEYS: [[u8; 4]; 2] = [[0x87, 1, 0x55, 0x55], [0x87, 1, 0x55, 0xAA]];

impl PhysIo for Fake {
    fn in8(&self, port: u16) -> Hw<u8> {
        self.port(port)?;
        if let Some(m) = MONITORS.iter().position(|m| m.0 + 1 == port) {
            let (index, bank) = self.state.borrow().monitor[m];
            return Ok(if index == 6 {
                bank << 5
            } else {
                self.get(MONITORS[m].1 + 0x100 * bank as u64 + index as u64)
            });
        }
        let mut s = self.state.borrow_mut();
        match port {
            0x3F4 => return Ok(u8::from(s.reply.is_some())),
            0x3F0 => return Ok(s.reply.take().unwrap_or(0)),
            0x2F | 0x4F => {}
            _ => return Ok(0xFF),
        }
        let c = usize::from(port == 0x4F);
        if s.open[c] < 4 {
            return Ok(0xFF);
        }
        let reg = s.index[c];
        if reg == 7 {
            return Ok(s.device[c]);
        }
        let device = if reg < 0x30 { COMMON } else { s.device[c] };
        Ok(*self.cfg.borrow().get(&(c, device, reg)).unwrap_or(&0))
    }

    fn out8(&self, port: u16, value: u8) -> Hw<()> {
        self.port(port)?;
        if matches!(port, 0x3F0 | 0x3F4) {
            self.command(value, port == 0x3F4);
            return Ok(());
        }
        if let Some(m) = MONITORS.iter().position(|m| m.0 == port) {
            self.state.borrow_mut().monitor[m].0 = value;
            return Ok(());
        }
        if let Some(m) = MONITORS.iter().position(|m| m.0 + 1 == port) {
            let (index, bank) = self.state.borrow().monitor[m];
            if index == 6 {
                self.state.borrow_mut().monitor[m].1 = value >> 5;
            } else {
                self.store(MONITORS[m].1 + 0x100 * bank as u64 + index as u64, value);
            }
            return Ok(());
        }
        let mut s = self.state.borrow_mut();
        let c = usize::from(port >= 0x4E);
        if port & 1 == 0 {
            if s.open[c] < 4 {
                s.open[c] = if KEYS[c][s.open[c]] == value { s.open[c] + 1 } else { 0 };
            }
            s.index[c] = value;
        } else if s.index[c] == 2 && value == 2 {
            s.open[c] = 0;
        } else if s.index[c] == 7 {
            s.device[c] = value;
        } else {
            panic!("write to a configuration register: {port:X} <- {value:X}");
        }
        Ok(())
    }

    fn read8(&self, addr: u64) -> Hw<u8> {
        self.window(addr)?;
        Ok(self.get(addr))
    }

    fn read32(&self, addr: u64) -> Hw<u32> {
        assert_eq!(addr % 4, 0, "unaligned read");
        let mut b = [0; 4];
        for (i, v) in b.iter_mut().enumerate() {
            *v = self.read8(addr + i as u64)?;
        }
        Ok(u32::from_le_bytes(b))
    }

    fn write8(&self, addr: u64, value: u8) -> Hw<()> {
        self.window(addr)?;
        self.store(addr, value);
        Ok(())
    }

    fn allow(&self, base: u64, len: u64) {
        self.windows.borrow_mut().push((base, len));
    }

    fn allow_ports(&self, first: u16) {
        self.ports.borrow_mut().push(first);
    }

    fn lock(&self, _: Lock) -> Hw<Option<NamedLock>> {
        Ok(None)
    }

    fn pause(&self, ms: u64) {
        self.pauses.borrow_mut().push(ms);
    }

    fn has_memory_bus(&self) -> Hw<bool> {
        Ok(true)
    }

    fn module(&self, slot: u8, register: u8) -> Hw<u16> {
        let all = self.modules.borrow();
        let found = all.get(&slot).and_then(|m| m.iter().find(|r| r.0 == register));
        found.map(|r| r.1).ok_or(HwError::NoInterface)
    }
}
