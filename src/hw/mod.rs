//! The hardware layer.

mod bent;
pub mod board;
pub mod curve;
pub mod dimm;
mod ec;
#[cfg(test)]
pub mod fake;
pub mod fan;
mod main_chip;
pub mod rgb;
mod sio;
pub mod wmi;
pub mod zones;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HwError {
    /// Administrator rights are needed
    AccessDenied,
    /// This computer does not have the BIOS interface or the chip
    NoInterface,
    /// Another program did not let go of the hardware for a long time
    Busy,
    /// A value was not the same when it was read back
    Verify,
    /// Writing stopped halfway, and the old values could not be put back
    Partial,
    /// Access outside of the allowed addresses (a mistake in the program)
    OutOfWindow,
    /// An error code of Windows
    Win32(u32),
}

pub type Hw<T> = Result<T, HwError>;
