//! Temperature of DDR5 memory modules.
//!
//! Every DDR5 module carries a small hub chip (SPD5118) with a thermometer. It
//! sits on the SMBus of the board, and the BIOS has a method that reads from
//! there. This code only ever reads registers of that chip.

use super::wmi::{Lock, PhysIo};
use super::{Hw, HwError};

/// Slots one memory controller can have.
pub const SLOTS: usize = 8;

// Registers of the hub
const TYPE: u8 = 0;
const CAPABILITY: u8 = 5;
const CONFIG: u8 = 26;
const TEMPERATURE: u8 = 49;

/// Device type of the hub, low byte first
const HUB: u16 = 0x1851;

/// The slots whose module has a thermometer.
#[derive(Default)]
pub struct Modules(Vec<u8>);

impl Modules {
    /// Looks for modules with a thermometer that is switched on.
    pub fn find(io: &dyn PhysIo) -> Hw<Modules> {
        let _bus = io.lock(Lock::Smbus)?;
        if !io.has_memory_bus()? {
            return Ok(Modules(Vec::new()));
        }
        let mut found = Vec::new();
        for slot in 0..SLOTS as u8 {
            // An empty slot does not answer.
            if io.module(slot, TYPE).ok() != Some(HUB) {
                continue;
            }
            let has = io.module(slot, CAPABILITY)? & 2 != 0;
            let off = io.module(slot, CONFIG)? & 1 != 0;
            if has && !off {
                found.push(slot);
            }
        }
        Ok(Modules(found))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Temperature of the warmest module, °C.
    pub fn warmest(&self, io: &dyn PhysIo) -> Hw<f32> {
        let _bus = io.lock(Lock::Smbus)?;
        let all = self.0.iter().filter_map(|&slot| celsius(io.module(slot, TEMPERATURE).ok()?));
        all.max_by(f32::total_cmp).ok_or(HwError::NoInterface)
    }
}

/// Bits 2 to 12 count quarters of a degree, with a sign.
fn celsius(raw: u16) -> Option<f32> {
    let quarters = ((raw << 3) as i16) >> 5;
    let t = quarters as f32 / 4.0;
    (-40.0..=125.0).contains(&t).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::super::fake::Fake;
    use super::*;

    #[test]
    fn quarters_of_a_degree() {
        assert_eq!(celsius(0x0218), Some(33.5));
        assert_eq!(celsius(0x0190), Some(25.0));
        assert_eq!(celsius(0x0194), Some(25.25));
        assert_eq!(celsius(0x1FF0), Some(-1.0));
        assert_eq!(celsius(0xFFFF), Some(-0.25));
        assert_eq!(celsius(0x0FFC), None, "255.75 °C is not a measurement");
    }

    #[test]
    fn the_warmest_module_counts() {
        let io = Fake::board();
        assert!(Modules::find(&io).unwrap().is_empty());
        let hub = |t: u16| vec![(TYPE, HUB), (CAPABILITY, 3), (CONFIG, 0), (TEMPERATURE, t)];
        io.modules.borrow_mut().insert(1, hub(0x0218));
        io.modules.borrow_mut().insert(3, hub(0x0240));
        // An EEPROM of an older module, and a hub whose thermometer is off.
        io.modules.borrow_mut().insert(5, vec![(TYPE, 0x1123)]);
        io.modules.borrow_mut().insert(7, vec![(TYPE, HUB), (CAPABILITY, 3), (CONFIG, 1), (TEMPERATURE, 0x0500)]);
        let m = Modules::find(&io).unwrap();
        assert_eq!(m.0, [1, 3]);
        assert_eq!(m.warmest(&io), Ok(36.0));
        io.modules.borrow_mut().remove(&3);
        assert_eq!(m.warmest(&io), Ok(33.5));
        io.modules.borrow_mut().clear();
        assert!(m.warmest(&io).is_err());
    }

    /// Reads the modules of this computer, as administrator.
    #[test]
    #[ignore = "needs a real board"]
    fn modules_here() {
        let io = super::super::wmi::Gsa::open().unwrap();
        println!("bus {:?}", io.has_memory_bus());
        for slot in 0..SLOTS as u8 {
            let t = std::time::Instant::now();
            println!("slot {slot}: type {:04x?} in {:?}", io.module(slot, TYPE), t.elapsed());
        }
        let m = Modules::find(&io).unwrap();
        for _ in 0..5 {
            let t = std::time::Instant::now();
            println!("{:?}: {:?} in {:?}", m.0, m.warmest(&io), t.elapsed());
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }
}
