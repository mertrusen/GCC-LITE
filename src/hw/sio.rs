//! What the ITE Super I/O chips on GIGABYTE boards have in common.
//!
//! A board has one main chip ([`super::main_chip`]) behind port 0x2E. Larger
//! boards add a second one behind port 0x4E whose firmware drives more headers
//! ([`super::ec`]). Every one of them applies fan curves in its own hardware.

use super::curve::{Curve, FanCfg, Point};
use super::wmi::PhysIo;
use super::{Hw, HwError};

/// Fan settings of one chip. They are handed around as raw registers, because
/// only those restore a header exactly as it was.
pub trait FanChip {
    fn read(&self, io: &dyn PhysIo, fan: usize) -> Hw<Vec<u8>>;
    /// Writes only what changes and reads everything back.
    fn write(&self, io: &dyn PhysIo, fan: usize, raw: &[u8]) -> Hw<()>;
    /// Number of raw registers of one fan.
    fn len(&self) -> usize;
    /// The setting the registers stand for.
    fn decode(&self, raw: &[u8]) -> Option<FanCfg>;
    /// The registers for a setting. Bits of unknown meaning come from `raw`.
    fn encode(&self, raw: &[u8], cfg: &FanCfg) -> Option<Vec<u8>>;
}

pub(super) const PORT_MAIN: u16 = 0x2E;
pub(super) const PORT_SECOND: u16 = 0x4E;

/// Register that selects a logical device in configuration mode.
pub(super) const LDN: u8 = 0x07;

pub(super) fn config(io: &dyn PhysIo, port: u16, reg: u8) -> Hw<u8> {
    io.out8(port, reg)?;
    io.in8(port + 1)
}

pub(super) fn chip_id(io: &dyn PhysIo, port: u16) -> Hw<u16> {
    Ok(u16::from_be_bytes([config(io, port, 0x20)?, config(io, port, 0x21)?]))
}

/// Runs `f` with a chip in configuration mode. A chip that was not in that mode
/// is taken out of it again, even after an error.
pub(super) fn configure<T>(io: &dyn PhysIo, port: u16, key: [u8; 4], f: impl FnOnce() -> Hw<T>) -> Hw<T> {
    let closed = matches!(chip_id(io, port)?, 0 | 0xFFFF);
    if closed {
        for k in key {
            io.out8(port, k)?;
        }
    }
    let result = f();
    if closed {
        let _ = io.out8(port, 0x02);
        let _ = io.out8(port + 1, 0x02);
    }
    result
}

/// Once the first byte is written, no error may look like "nothing happened":
/// the caller has to put the old setting back.
pub(super) fn begun<T>(result: Hw<T>) -> Hw<T> {
    result.map_err(|e| match e {
        HwError::Busy | HwError::NoInterface | HwError::AccessDenied => HwError::Verify,
        e => e,
    })
}

/// Reads registers of one logical device and selects the previous one again.
pub(super) fn device_config<const N: usize>(io: &dyn PhysIo, port: u16, device: u8, regs: [u8; N]) -> Hw<[u8; N]> {
    let select = |v| {
        io.out8(port, LDN)?;
        io.out8(port + 1, v)
    };
    let before = config(io, port, LDN)?;
    select(device)?;
    let mut out = [0; N];
    let mut read = Ok(());
    for (o, r) in out.iter_mut().zip(regs) {
        match config(io, port, r) {
            Ok(v) => *o = v,
            Err(e) => read = Err(e),
        }
    }
    select(before)?;
    read.map(|()| out)
}

/// A sensor that is not connected gives values like -55.
pub(super) fn temperature(raw: u8) -> Option<i16> {
    let t = raw as i8 as i16;
    (-40..=125).contains(&t).then_some(t)
}

/// Fan speed: a 1.35 MHz clock counts the time between two pulses, and a fan
/// gives two pulses per turn.
pub(super) fn rpm(count: u16) -> u16 {
    match count {
        0..=0x1F | 0xFFFF => 0,
        n => (675_000 / n as u32) as u16,
    }
}

/// Steepest slope the hardware can apply, in 1/8 steps.
const SLOPE_MAX: u16 = 255;

/// Slope between two points in power per degree, 1/8 steps, rounded down.
pub(super) fn slope8(a: Point, b: Point) -> u16 {
    let dt = b.t.saturating_sub(a.t).max(1) as u16;
    let dp = b.pwm.saturating_sub(a.pwm) as u16;
    (dp * 8 / dt).min(SLOPE_MAX)
}

/// Builds the curve from its first point and the extra segments. A segment left
/// of the start or right of the full speed temperature is not in use.
pub(super) fn assemble(mut pts: Vec<Point>, full: u8) -> Curve {
    let start = pts[0].t;
    let mut first = true;
    pts.retain(|p| std::mem::take(&mut first) || (p.t > start && p.t < full));
    pts.push(Point { t: full, pwm: 255 });
    Curve::from_points(&pts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rpm_and_temperature_edges() {
        assert_eq!((rpm(0), rpm(0x1F), rpm(0xFFFF)), (0, 0, 0));
        assert_eq!(rpm(0x20), 21093);
        assert_eq!(rpm(801), 842);
        assert_eq!(temperature(0xC9), None);
        assert_eq!(temperature(0x80), None);
        assert_eq!(temperature(0xF6), Some(-10));
        assert_eq!(temperature(100), Some(100));
    }
}
