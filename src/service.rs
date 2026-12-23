//! The fan service of GIGABYTE Control Center.
//!
//! It keeps writing its own fan settings, so two programs would fight over the
//! fans. The service can be switched off here, and on again: nothing of GCC is
//! removed or changed otherwise.

use std::ptr::{null, null_mut};
use std::time::Duration;

use windows_sys::Win32::Foundation::{ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_NOT_ACTIVE};
use windows_sys::Win32::System::Services::*;
use windows_sys::core::{PCWSTR, w};

use crate::win::last_error;

const NAME: PCWSTR = w!("EasyTuneEngineService");

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Service {
    /// GCC is not installed
    #[default]
    Missing,
    Running,
    Stopped,
    /// Does not start with Windows either
    Disabled,
}

struct Handle(SC_HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseServiceHandle(self.0) };
    }
}

fn open(access: u32) -> Result<Handle, u32> {
    unsafe {
        let manager = Handle(OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT));
        if manager.0.is_null() {
            return Err(last_error());
        }
        let service = Handle(OpenServiceW(manager.0, NAME, access));
        if service.0.is_null() { Err(last_error()) } else { Ok(service) }
    }
}

impl Handle {
    fn state(&self) -> Result<u32, u32> {
        let mut s: SERVICE_STATUS = unsafe { std::mem::zeroed() };
        if unsafe { QueryServiceStatus(self.0, &mut s) } == 0 { Err(last_error()) } else { Ok(s.dwCurrentState) }
    }

    fn start_type(&self) -> Result<u32, u32> {
        // The structure is followed by its texts.
        let mut buf = [0u64; 1024];
        let mut need = 0;
        let size = size_of_val(&buf) as u32;
        unsafe {
            if QueryServiceConfigW(self.0, buf.as_mut_ptr().cast(), size, &mut need) == 0 {
                return Err(last_error());
            }
            Ok((*buf.as_ptr().cast::<QUERY_SERVICE_CONFIGW>()).dwStartType)
        }
    }

    fn set_start_type(&self, start: u32) -> Result<(), u32> {
        let same = SERVICE_NO_CHANGE;
        let ok = unsafe {
            ChangeServiceConfigW(self.0, same, start, same, null(), null(), null_mut(), null(), null(), null(), null())
        };
        if ok == 0 { Err(last_error()) } else { Ok(()) }
    }

    fn wait(&self, want: u32) -> Result<(), u32> {
        for _ in 0..100 {
            if self.state()? == want {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        Err(windows_sys::Win32::Foundation::ERROR_SERVICE_REQUEST_TIMEOUT)
    }
}

/// Needs no administrator rights.
pub fn state() -> Service {
    let Ok(s) = open(SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG) else { return Service::Missing };
    match (s.state(), s.start_type()) {
        (Ok(SERVICE_STOPPED), Ok(SERVICE_DISABLED)) => Service::Disabled,
        (Ok(SERVICE_STOPPED), _) => Service::Stopped,
        (Ok(_), _) => Service::Running,
        _ => Service::Missing,
    }
}

/// Stops the service and keeps it from starting with Windows, or undoes both.
/// Needs administrator rights and can take a few seconds.
pub fn switch(on: bool) -> Result<(), u32> {
    let s = open(SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG | SERVICE_CHANGE_CONFIG | SERVICE_START | SERVICE_STOP)?;
    if on {
        s.set_start_type(SERVICE_AUTO_START)?;
        if unsafe { StartServiceW(s.0, 0, null()) } == 0 && last_error() != ERROR_SERVICE_ALREADY_RUNNING {
            return Err(last_error());
        }
        return s.wait(SERVICE_RUNNING);
    }
    // First this, so that nothing starts it again while it stops.
    s.set_start_type(SERVICE_DISABLED)?;
    let mut now: SERVICE_STATUS = unsafe { std::mem::zeroed() };
    if unsafe { ControlService(s.0, SERVICE_CONTROL_STOP, &mut now) } == 0 && last_error() != ERROR_SERVICE_NOT_ACTIVE {
        return Err(last_error());
    }
    s.wait(SERVICE_STOPPED)
}
