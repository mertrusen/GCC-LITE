//! Other programs that set the same lights and fans.
//!
//! When two programs set the lights, each paints over the other and they flicker.
//! The usual one is GIGABYTE Control Center: it starts with Windows and stays open
//! without a window. Here it can be closed and kept from starting by itself.
//! Nothing of it is removed.

use std::io;

use windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED;
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
};

use crate::win::{self, Handle, from_wide};
use crate::{memory, startup};

/// The GNU compiler has the same name, so the folder counts too.
const GCC: &str = "gcc.exe";
const MAKER: &str = "\\gigabyte\\";

/// Programs of others for the lights or the fans of a board
const OTHERS: [(&str, &str); 6] = [
    ("openrgb.exe", "OpenRGB"),
    ("signalrgb.exe", "SignalRGB"),
    ("rgbfusion.exe", "RGB Fusion"),
    ("fancontrol.exe", "Fan Control"),
    ("speedfan.exe", "SpeedFan"),
    ("argusmonitor.exe", "Argus Monitor"),
];

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Rivals {
    pub gcc: bool,
    pub others: Vec<&'static str>,
}

pub fn look() -> Rivals {
    let mut found = Rivals::default();
    memory::processes(&mut Vec::new(), |name, pid, _, _| {
        let name = name.to_lowercase();
        found.gcc |= name == GCC && open(pid, 0).is_some_and(|p| is_gcc(&p));
        if let Some((_, title)) = OTHERS.iter().find(|o| o.0 == name)
            && !found.others.contains(title)
        {
            found.others.push(title);
        }
    });
    found
}

fn open(pid: u32, more: u32) -> Option<Handle> {
    let p = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | more, 0, pid) };
    (!p.is_null()).then(|| Handle(p))
}

fn is_gcc(process: &Handle) -> bool {
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(process.0, PROCESS_NAME_WIN32, path.as_mut_ptr(), &mut len) } != 0;
    ok && from_gigabyte(&from_wide(&path[..len as usize]))
}

fn from_gigabyte(path: &str) -> bool {
    path.to_lowercase().contains(MAKER)
}

/// Closes GIGABYTE Control Center and keeps it from starting with Windows. Needs
/// administrator rights. `true` if its start was switched off just now.
pub fn close_gcc() -> io::Result<bool> {
    if !win::is_elevated() {
        return Err(io::Error::from_raw_os_error(ERROR_ACCESS_DENIED as i32));
    }
    // First this, so that nothing opens it again.
    let start = startup::gcc(false);
    let mut all = Vec::new();
    memory::processes(&mut Vec::new(), |name, pid, _, _| {
        if name.eq_ignore_ascii_case(GCC) {
            all.push(pid);
        }
    });
    for pid in all {
        // Checked with the handle that is used: a number can belong to another program soon.
        let Some(p) = open(pid, PROCESS_TERMINATE | PROCESS_SYNCHRONIZE).filter(is_gcc) else { continue };
        if unsafe { TerminateProcess(p.0, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        unsafe { WaitForSingleObject(p.0, 3000) };
    }
    start
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_compiler_is_not_the_control_center() {
        assert!(from_gigabyte(r"C:\Program Files\GIGABYTE\Control Center\GCC.exe"));
        assert!(!from_gigabyte(r"C:\msys64\mingw64\bin\gcc.exe"));
        // Test computers have the compiler at most.
        assert!(!look().gcc);
        assert!(OTHERS.iter().all(|o| o.0 == o.0.to_lowercase()));
    }

    #[test]
    fn a_running_program_is_found() {
        let own = win::exe_path().file_name().unwrap().to_string_lossy().into_owned();
        let mut seen = 0;
        memory::processes(&mut Vec::new(), |name, pid, bytes, _| {
            if pid == std::process::id() {
                assert_eq!(name, own);
                assert!(bytes > 0);
                seen += 1;
            }
        });
        assert_eq!(seen, 1);
        assert!(!is_gcc(&open(std::process::id(), 0).unwrap()));
    }
}
