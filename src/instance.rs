//! Only one copy of the program runs at a time.

use std::ptr::null;
use std::time::Duration;

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, PostMessageW,
};

use crate::ui::window;
use crate::win::{self, NamedLock};

const NAME: &str = "Local\\GccLite.Single";

/// `None` if another copy is still running after `ms`.
pub fn lock(ms: u32) -> Option<NamedLock> {
    NamedLock::acquire(NAME, ms)
}

fn running() -> Option<(HWND, u32)> {
    unsafe {
        let window = FindWindowW(window::CLASS, null());
        let mut pid = 0;
        GetWindowThreadProcessId(window, &mut pid);
        (!window.is_null()).then_some((window, pid))
    }
}

/// Brings the running copy to the front, waiting up to `ms` for its window.
pub fn show(ms: u64) -> bool {
    let end = win::tick() + ms;
    loop {
        if let Some((window, pid)) = running() {
            unsafe {
                AllowSetForegroundWindow(pid);
                return PostMessageW(window, window::show_message(), 0, 0) != 0;
            }
        }
        if win::tick() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Asks the running copy to close and takes its place.
pub fn replace() -> Option<NamedLock> {
    if let Some((window, _)) = running() {
        unsafe { PostMessageW(window, window::quit_message(), 0, 0) };
    }
    lock(8000)
}

/// The lock for a normal start. A second start shows the running copy, unless
/// this one has administrator rights and that one does not.
pub fn single() -> Option<NamedLock> {
    if let Some(lock) = lock(0) {
        return Some(lock);
    }
    match running() {
        // The other one is just starting or closing.
        None => lock(3000),
        Some((_, pid)) if win::is_elevated() && !win::process_elevated(pid) => replace(),
        Some(_) => {
            show(0);
            None
        }
    }
}
