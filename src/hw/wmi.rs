//! Access to the hardware without a driver.
//!
//! The BIOS of GIGABYTE boards offers a set of functions (`GSA1_ACPIMethod`) that
//! can be called through the ACPI-WMI driver Windows comes with. The BIOS itself
//! reads and writes ports and memory, so no kernel driver has to be installed.
//! Needs administrator rights.

use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::null_mut;

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{CM_GETIDLIST_FILTER_ENUMERATOR, CR_SUCCESS};
use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, HANDLE};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::core::{GUID, s, w};

use super::{Hw, HwError};
use crate::dll::cfgmgr32::*;
use crate::win::{NamedLock, units_le, wide};

/// Hardware locks. The names are those GCC and common monitoring programs use; they
/// keep two programs from touching a chip at the same time.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lock {
    /// LPC/ISA ports
    Isa,
    /// Configuration port 0x2E
    Config2e,
    /// Configuration port 0x4E
    Config4e,
    /// Sensor registers of the first chip
    MainEc,
    /// Shared memory of the second chip
    SecondEc,
    /// Command ports of the second chip's firmware
    EcPort,
    /// The bus of the memory modules
    Smbus,
}

impl Lock {
    fn name(self) -> &'static str {
        match self {
            Lock::Isa => "Global\\Access_ISABUS.HTP.Method",
            Lock::Config2e => "Global\\MBPnPModeMutex",
            Lock::Config4e => "Global\\MBPnPMode4EMutex",
            Lock::MainEc => "Global\\IT86XXECMutex",
            Lock::SecondEc => "Global\\ITH2RamBaseMutex",
            Lock::EcPort => "Global\\ECIOPortMutex",
            Lock::Smbus => "Global\\Access_SMBUS.HTP.Method",
        }
    }
}

/// Access to ports and physical memory. The tests put a made-up chip in its place.
pub trait PhysIo {
    fn in8(&self, port: u16) -> Hw<u8>;
    fn out8(&self, port: u16, value: u8) -> Hw<()>;
    fn read8(&self, addr: u64) -> Hw<u8>;
    fn read32(&self, addr: u64) -> Hw<u32>;
    fn write8(&self, addr: u64, value: u8) -> Hw<()>;
    /// Memory outside of this range is refused.
    fn allow(&self, base: u64, len: u64);
    /// Permits a port and the one after it. Only the configuration ports are
    /// permitted from the start.
    fn allow_ports(&self, first: u16);
    fn lock(&self, which: Lock) -> Hw<Option<NamedLock>>;
    fn pause(&self, ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
    /// Whether the BIOS knows the bus the memory modules are on.
    fn has_memory_bus(&self) -> Hw<bool>;
    /// Reads two registers in a row from the hub chip of a DDR5 module.
    fn module(&self, slot: u8, register: u8) -> Hw<u16>;
}

type FnAny = unsafe extern "system" fn() -> isize;
type FnOpen = unsafe extern "system" fn(*const GUID, u32, *mut HANDLE) -> u32;
type FnClose = unsafe extern "system" fn(HANDLE) -> u32;
type FnExec = unsafe extern "system" fn(HANDLE, *const u16, u32, u32, *const c_void, *mut u32, *mut c_void) -> u32;

const GSA_GUID: GUID = GUID::from_u128(0xDEADBEEF_2001_0000_00A0_C90629100000);
const WMIGUID_EXECUTE: u32 = 0x0010;

// Numbers of the functions
const M_TAG: u32 = 3;
const M_HWCONFIG: u32 = 10;
const M_SMBUS_PORT: u32 = 97;
const M_SMBUS_READ16: u32 = 106;
const M_IN8: u32 = 110;
const M_OUT8: u32 = 111;
const M_READ8: u32 = 140;
const M_WRITE8: u32 = 141;
const M_READ32: u32 = 144;

/// Fields of `HWConfig`
pub const HW_HEALTH: u32 = 4;
pub const HW_LED: u32 = 8;

/// The BIOS's number for the bus of the memory modules
const MEMORY_BUS: u8 = 2;

const LOCK_WAIT_MS: u32 = 1500;

pub struct Gsa {
    handle: HANDLE,
    exec: FnExec,
    close: FnClose,
    instance: Vec<u16>,
    windows: RefCell<Vec<(u64, u64)>>,
    ports: RefCell<Vec<u16>>,
}

// The handle does not belong to a thread, and the object is used by only one.
unsafe impl Send for Gsa {}

impl Gsa {
    pub fn open() -> Hw<Gsa> {
        let (open, exec, close) = unsafe {
            let adv = GetModuleHandleW(w!("advapi32.dll"));
            if adv.is_null() {
                return Err(HwError::NoInterface);
            }
            let f = |name| GetProcAddress(adv, name).ok_or(HwError::NoInterface);
            (
                std::mem::transmute::<FnAny, FnOpen>(f(s!("WmiOpenBlock"))?),
                std::mem::transmute::<FnAny, FnExec>(f(s!("WmiExecuteMethodW"))?),
                std::mem::transmute::<FnAny, FnClose>(f(s!("WmiCloseBlock"))?),
            )
        };

        let mut handle: HANDLE = null_mut();
        match unsafe { open(&GSA_GUID, WMIGUID_EXECUTE, &mut handle) } {
            0 => {}
            ERROR_ACCESS_DENIED => return Err(HwError::AccessDenied),
            _ => return Err(HwError::NoInterface),
        }
        let mut gsa =
            Gsa { handle, exec, close, instance: Vec::new(), windows: Default::default(), ports: Default::default() };

        // The name of the instance comes from the ACPI device. The usual one first, then the others.
        let mut names = vec!["ACPI\\PNP0C14\\GSADEV0_0".to_string()];
        names.extend(acpi_wmi_devices().into_iter().map(|id| id + "_0"));
        for name in names {
            gsa.instance = wide(&name);
            if gsa.text(M_TAG).is_ok_and(|t| !t.is_empty()) {
                return Ok(gsa);
            }
        }
        Err(HwError::NoInterface)
    }

    fn call(&self, method: u32, input: &[u8], out: &mut [u8]) -> Hw<usize> {
        let mut n = out.len() as u32;
        let e = unsafe {
            (self.exec)(
                self.handle,
                self.instance.as_ptr(),
                method,
                input.len() as u32,
                input.as_ptr().cast(),
                &mut n,
                out.as_mut_ptr().cast(),
            )
        };
        match e {
            0 => Ok((n as usize).min(out.len())),
            ERROR_ACCESS_DENIED => Err(HwError::AccessDenied),
            e => Err(HwError::Win32(e)),
        }
    }

    fn value<const N: usize>(&self, method: u32, input: &[u8]) -> Hw<[u8; N]> {
        let mut out = [0u8; 64];
        let n = self.call(method, input, &mut out)?;
        if n < N {
            return Err(HwError::NoInterface);
        }
        Ok(out[..N].try_into().unwrap())
    }

    /// Functions that return UTF-16 text with its length in front.
    fn text(&self, method: u32) -> Hw<String> {
        let mut out = [0u8; 512];
        let n = self.call(method, &[], &mut out)?;
        if n < 2 {
            return Ok(String::new());
        }
        let len = u16::from_le_bytes([out[0], out[1]]) as usize;
        Ok(crate::win::from_wide(&units_le(&out[2..n.min(2 + len).max(2)])))
    }

    /// The BIOS tag of the board, for example `8ARPL327`.
    pub fn board_tag(&self) -> Hw<String> {
        self.text(M_TAG)
    }

    pub fn hw_config(&self, id: u32) -> Hw<u32> {
        Ok(u32::from_le_bytes(self.value(M_HWCONFIG, &id.to_le_bytes())?))
    }

    fn check(&self, addr: u64, len: u64) -> Hw<()> {
        let ok = self.windows.borrow().iter().any(|&(b, l)| addr >= b && addr + len <= b + l);
        if ok { Ok(()) } else { Err(HwError::OutOfWindow) }
    }

    fn check_port(&self, port: u16) -> Hw<()> {
        let ok = matches!(port, 0x2E | 0x2F | 0x4E | 0x4F)
            || self.ports.borrow().iter().any(|&first| port == first || port == first + 1);
        if ok { Ok(()) } else { Err(HwError::OutOfWindow) }
    }
}

impl Drop for Gsa {
    fn drop(&mut self) {
        unsafe { (self.close)(self.handle) };
    }
}

impl PhysIo for Gsa {
    fn in8(&self, port: u16) -> Hw<u8> {
        self.check_port(port)?;
        Ok(self.value::<1>(M_IN8, &port.to_le_bytes())?[0])
    }

    fn out8(&self, port: u16, value: u8) -> Hw<()> {
        self.check_port(port)?;
        let [a, b] = port.to_le_bytes();
        self.call(M_OUT8, &[a, b, value], &mut [0; 64]).map(drop)
    }

    fn read8(&self, addr: u64) -> Hw<u8> {
        self.check(addr, 1)?;
        Ok(self.value::<1>(M_READ8, &addr.to_le_bytes())?[0])
    }

    fn read32(&self, addr: u64) -> Hw<u32> {
        self.check(addr, 4)?;
        Ok(u32::from_le_bytes(self.value(M_READ32, &addr.to_le_bytes())?))
    }

    fn write8(&self, addr: u64, value: u8) -> Hw<()> {
        self.check(addr, 1)?;
        let mut input = [0u8; 9];
        input[..8].copy_from_slice(&addr.to_le_bytes());
        input[8] = value;
        self.call(M_WRITE8, &input, &mut [0; 64]).map(drop)
    }

    fn allow(&self, base: u64, len: u64) {
        // The registers of the chips are always in the device area just below 4 GB.
        if (0xF000_0000..0x1_0000_0000).contains(&base) && len <= 0x1000 {
            self.windows.borrow_mut().push((base, len));
        }
    }

    fn allow_ports(&self, first: u16) {
        // The ports below belong to the timer, the interrupt controllers and
        // other parts of the computer itself.
        let mut ports = self.ports.borrow_mut();
        if (0x200..0x1000).contains(&first) && !ports.contains(&first) {
            ports.push(first);
        }
    }

    fn lock(&self, which: Lock) -> Hw<Option<NamedLock>> {
        NamedLock::acquire(which.name(), LOCK_WAIT_MS).map(Some).ok_or(HwError::Busy)
    }

    fn has_memory_bus(&self) -> Hw<bool> {
        let port = u16::from_le_bytes(self.value(M_SMBUS_PORT, &[MEMORY_BUS, 0, 0, 0, 0, 0, 0, 0])?);
        Ok(!matches!(port, 0 | 0xFFFF))
    }

    fn module(&self, slot: u8, register: u8) -> Hw<u16> {
        // From 0x80 on are the contents of the module, which are none of our
        // business.
        if slot > 7 || register > 0x7E {
            return Err(HwError::OutOfWindow);
        }
        let input = [MEMORY_BUS, 0xA0 | slot << 1, register, 0, 0, 0, 0, 0];
        let v = u32::from_le_bytes(self.value(M_SMBUS_READ16, &input)?);
        // All bits set: nothing answered.
        u16::try_from(v).map_err(|_| HwError::NoInterface)
    }
}

/// Device names like `ACPI\PNP0C14\…`.
fn acpi_wmi_devices() -> Vec<String> {
    let filter = w!("ACPI\\PNP0C14");
    let mut len = 0u32;
    unsafe {
        if CM_Get_Device_ID_List_SizeW(&mut len, filter, CM_GETIDLIST_FILTER_ENUMERATOR) != CR_SUCCESS || len == 0 {
            return Vec::new();
        }
        let mut buf = vec![0u16; len as usize];
        if CM_Get_Device_ID_ListW(filter, buf.as_mut_ptr(), len, CM_GETIDLIST_FILTER_ENUMERATOR) != CR_SUCCESS {
            return Vec::new();
        }
        buf.split(|&c| c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
    }
}
