//! Thin helpers for the Windows API.

use std::ffi::{OsStr, OsString, c_void};
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, GetLastError, HANDLE, HWND, WAIT_ABANDONED, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, SECURITY_ATTRIBUTES, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER, TokenElevation, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, REG_DWORD, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD,
    RRF_RT_REG_SZ, RegCloseKey, RegDeleteTreeW, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, RegSetKeyValueW,
};
use windows_sys::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, GetExitCodeProcess, INFINITE, OpenMutexW, OpenProcess, OpenProcessToken,
    PROCESS_QUERY_LIMITED_INFORMATION, ReleaseMutex, SYNCHRONIZATION_SYNCHRONIZE, SetProcessWorkingSetSize,
    WaitForSingleObject,
};
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, SHGetFolderPathW, ShellExecuteExW, ShellExecuteW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows_sys::core::w;

/// UTF-16 with a NUL at the end.
pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

/// UTF-16 up to the first NUL.
pub fn from_wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// UTF-16 units from little-endian bytes; a single byte at the end is dropped.
pub fn units_le(bytes: &[u8]) -> Vec<u16> {
    bytes.as_chunks().0.iter().map(|&c| u16::from_le_bytes(c)).collect()
}

/// A handle that is closed with `CloseHandle`.
pub struct Handle(pub HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CloseHandle(self.0) };
        }
    }
}

// ---------------------------------------------------------------- registry

#[derive(Clone, Copy)]
pub enum Root {
    Machine,
    User,
}

impl Root {
    fn key(self) -> HKEY {
        match self {
            Root::Machine => HKEY_LOCAL_MACHINE,
            Root::User => HKEY_CURRENT_USER,
        }
    }
}

/// Reads a text. `view` chooses the 32 or 64 bit view (0 for the normal one).
pub fn reg_text(root: Root, path: &str, name: &str, view: u32) -> Option<String> {
    let bytes = reg_raw(root, path, name, RRF_RT_REG_SZ | view_flag(view))?;
    Some(from_wide(&units_le(&bytes)))
}

pub fn reg_u32(root: Root, path: &str, name: &str) -> Option<u32> {
    let b = reg_raw(root, path, name, RRF_RT_REG_DWORD)?;
    Some(u32::from_le_bytes(b.get(..4)?.try_into().ok()?))
}

pub fn reg_bytes(root: Root, path: &str, name: &str) -> Option<Vec<u8>> {
    reg_raw(root, path, name, RRF_RT_REG_BINARY)
}

fn view_flag(view: u32) -> u32 {
    match view {
        256 => 0x0001_0000, // RRF_SUBKEY_WOW6464KEY
        512 => 0x0002_0000, // RRF_SUBKEY_WOW6432KEY
        _ => 0,
    }
}

fn reg_raw(root: Root, path: &str, name: &str, flags: u32) -> Option<Vec<u8>> {
    let (p, n) = (wide(path), wide(name));
    let mut size = 0u32;
    let e = unsafe { RegGetValueW(root.key(), p.as_ptr(), n.as_ptr(), flags, null_mut(), null_mut(), &mut size) };
    if e != ERROR_SUCCESS || size == 0 || size > 1 << 20 {
        return None;
    }
    // It may grow between the two calls; leave some room.
    let mut buf = vec![0u8; size as usize + 16];
    size = buf.len() as u32;
    let e = unsafe {
        RegGetValueW(root.key(), p.as_ptr(), n.as_ptr(), flags, null_mut(), buf.as_mut_ptr().cast(), &mut size)
    };
    if e != ERROR_SUCCESS {
        return None;
    }
    buf.truncate(size as usize);
    Some(buf)
}

/// Names of the keys below a key.
pub fn reg_subkeys(root: Root, path: &str, view: u32) -> Vec<String> {
    let p = wide(path);
    let mut key: HKEY = null_mut();
    let access = KEY_READ | if view == 512 { 0x0200 } else { 0x0100 };
    let mut out = Vec::new();
    unsafe {
        if RegOpenKeyExW(root.key(), p.as_ptr(), 0, access, &mut key) != ERROR_SUCCESS {
            return out;
        }
        let mut buf = [0u16; 256];
        for i in 0.. {
            let mut n = buf.len() as u32;
            let e = RegEnumKeyExW(key, i, buf.as_mut_ptr(), &mut n, null(), null_mut(), null_mut(), null_mut());
            if e != ERROR_SUCCESS {
                break;
            }
            out.push(String::from_utf16_lossy(&buf[..n as usize]));
        }
        RegCloseKey(key);
    }
    out
}

pub enum Value<'a> {
    Text(&'a str),
    Number(u32),
}

/// Writes a value and creates its key if needed.
pub fn reg_set(root: Root, path: &str, name: &str, value: Value) -> io::Result<()> {
    let (p, n) = (wide(path), wide(name));
    let (kind, data) = match value {
        Value::Text(s) => (REG_SZ, wide(s).into_iter().flat_map(u16::to_le_bytes).collect::<Vec<u8>>()),
        Value::Number(v) => (REG_DWORD, v.to_le_bytes().to_vec()),
    };
    let size = data.len() as u32;
    error(unsafe { RegSetKeyValueW(root.key(), p.as_ptr(), n.as_ptr(), kind, data.as_ptr().cast(), size) })
}

/// Deletes a key with everything in it.
pub fn reg_delete(root: Root, path: &str) -> io::Result<()> {
    let p = wide(path);
    match unsafe { RegDeleteTreeW(root.key(), p.as_ptr()) } {
        ERROR_FILE_NOT_FOUND => Ok(()),
        e => error(e),
    }
}

fn error(code: u32) -> io::Result<()> {
    if code == ERROR_SUCCESS { Ok(()) } else { Err(io::Error::from_raw_os_error(code as i32)) }
}

// ---------------------------------------------------------------- process

pub fn is_elevated() -> bool {
    unsafe { token_elevated(GetCurrentProcess()) }
}

/// Does another process have administrator rights? Yes if that cannot be read.
pub fn process_elevated(pid: u32) -> bool {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() {
            return true;
        }
        let p = Handle(p);
        token_elevated(p.0)
    }
}

unsafe fn token_elevated(process: HANDLE) -> bool {
    unsafe {
        let mut token: HANDLE = null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let token = Handle(token);
        let mut info = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut n = 0;
        let ok = GetTokenInformation(
            token.0,
            TokenElevation,
            (&raw mut info).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut n,
        );
        ok != 0 && info.TokenIsElevated != 0
    }
}

/// Security identifier of the user (`S-1-5-…`).
pub fn user_sid() -> Option<String> {
    unsafe {
        let mut token: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let token = Handle(token);
        // The identifier itself follows TOKEN_USER; 68 bytes at most.
        let mut buf = [0u64; 16];
        let mut n = 0;
        let size = size_of_val(&buf) as u32;
        if GetTokenInformation(token.0, TokenUser, buf.as_mut_ptr().cast(), size, &mut n) == 0 {
            return None;
        }
        let user = &*buf.as_ptr().cast::<TOKEN_USER>();
        let mut text: *mut u16 = null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 || text.is_null() {
            return None;
        }
        let n = (0..200).take_while(|&i| *text.add(i) != 0).count();
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
        windows_sys::Win32::Foundation::LocalFree(text.cast());
        Some(s)
    }
}

/// Gives unused memory back to Windows, for a hidden window.
pub fn trim_memory() {
    unsafe { SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX) };
}

/// Do apps use the dark theme of Windows?
pub fn dark_mode() -> bool {
    let key = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
    reg_u32(Root::User, key, "AppsUseLightTheme") == Some(0)
}

/// Is the taskbar dark? It is unless somebody chose the light one.
pub fn dark_taskbar() -> bool {
    let key = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
    reg_u32(Root::User, key, "SystemUsesLightTheme") != Some(1)
}

/// Time since Windows was started, ms.
pub fn tick() -> u64 {
    unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() }
}

/// Time of day at a moment given in ms since the start of Windows: `14:32:07`
pub fn clock_at(at: u64) -> String {
    let mut t = unsafe { std::mem::zeroed() };
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
    let now = 3600 * u64::from(t.wHour) + 60 * u64::from(t.wMinute) + u64::from(t.wSecond);
    // Pictures of the pages must not change with the time they are made.
    let (now, tick) = if cfg!(test) { (20 * 3600, 60_000) } else { (now, tick()) };
    let s = (now + 86_400 * 2 - (tick.saturating_sub(at) / 1000) % 86_400) % 86_400;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

pub fn exe_path() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

/// Opens an address or a file with its default app.
pub fn shell_open(target: &str) -> bool {
    let t = wide(target);
    unsafe { ShellExecuteW(null_mut(), w!("open"), t.as_ptr(), null(), null(), SW_SHOWNORMAL) as usize > 32 }
}

/// Opens a web address. A program with administrator rights leaves that to
/// Explorer, so that the browser does not get them, too.
pub fn open_url(url: &str) -> bool {
    // Addresses come from a list on a server; quotes and spaces could become another command.
    if !url.starts_with("https://") || url.bytes().any(|b| b <= b' ' || b == b'"') {
        return false;
    }
    if !is_elevated() {
        return shell_open(url);
    }
    // The full path, so that no file of that name in the working folder is run as administrator.
    let explorer = wide(system_dir().with_file_name("explorer.exe"));
    // Without quotes Explorer cuts an address at commas and equal signs.
    let u = wide(format!("\"{url}\""));
    unsafe { ShellExecuteW(null_mut(), w!("open"), explorer.as_ptr(), u.as_ptr(), null(), SW_SHOWNORMAL) as usize > 32 }
}

/// Starts the program again as administrator. `false` if the user says no when
/// Windows asks.
pub fn run_elevated(args: &str) -> bool {
    let (exe, args) = (wide(exe_path()), wide(args));
    unsafe { ShellExecuteW(null_mut(), w!("runas"), exe.as_ptr(), args.as_ptr(), null(), SW_SHOWNORMAL) as usize > 32 }
}

/// Runs this program as administrator and waits for its end. `None` if the
/// user declined, otherwise its exit code.
pub fn run_elevated_and_wait(args: &str, owner: HWND) -> Option<u32> {
    let (exe, args) = (wide(exe_path()), wide(args));
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
        info.hwnd = owner;
        info.lpVerb = w!("runas");
        info.lpFile = exe.as_ptr();
        info.lpParameters = args.as_ptr();
        info.nShow = SW_SHOWNORMAL;
        if ShellExecuteExW(&mut info) == 0 || info.hProcess.is_null() {
            return None;
        }
        let process = Handle(info.hProcess);
        WaitForSingleObject(process.0, INFINITE);
        let mut code = 1;
        GetExitCodeProcess(process.0, &mut code);
        Some(code)
    }
}

/// A folder of Windows by its CSIDL number. Asks Windows and not the
/// environment, which every program of the user can change.
pub fn known_folder(csidl: i32) -> Option<PathBuf> {
    let mut b = [0u16; 260];
    let result = unsafe { SHGetFolderPathW(null_mut(), csidl, null_mut(), 0, b.as_mut_ptr()) };
    (result == 0).then(|| PathBuf::from(from_wide(&b)))
}

/// Needs administrator rights; without them the file simply stays.
pub fn delete_at_restart(path: &Path) {
    let path = wide(path);
    unsafe { MoveFileExW(path.as_ptr(), null(), MOVEFILE_DELAY_UNTIL_REBOOT) };
}

pub fn system_dir() -> PathBuf {
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut b = [0u16; 260];
    let n = unsafe { GetSystemDirectoryW(b.as_mut_ptr(), b.len() as u32) } as usize;
    PathBuf::from(OsString::from_wide(&b[..n.min(b.len())]))
}

// ---------------------------------------------------------------- named locks

/// A lock with a name that all processes share. Let go when it is dropped.
pub struct NamedLock(Handle);

impl NamedLock {
    /// Waits `ms` for the lock at most. `None` without it.
    pub fn acquire(name: &str, ms: u32) -> Option<NamedLock> {
        let h = open_mutex(name)?;
        match unsafe { WaitForSingleObject(h.0, ms) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Some(NamedLock(h)),
            _ => None,
        }
    }
}

impl Drop for NamedLock {
    fn drop(&mut self) {
        unsafe { ReleaseMutex(self.0.0) };
    }
}

/// Opens or creates a lock. Signed-in users may wait for it, so that other
/// monitoring programs can use the same one.
fn open_mutex(name: &str) -> Option<Handle> {
    let n = wide(name);
    unsafe {
        let mut sd: *mut c_void = null_mut();
        let sddl = w!("D:(A;;0x100001;;;AU)(A;;GA;;;BA)(A;;GA;;;SY)");
        ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl, 1, &mut sd, null_mut());
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        let mut h = CreateMutexW(if sd.is_null() { null() } else { &sa }, 0, n.as_ptr());
        if !sd.is_null() {
            windows_sys::Win32::Foundation::LocalFree(sd);
        }
        if h.is_null() {
            // Without the right to create it, open the one that exists, only to wait for it.
            const MUTEX_MODIFY_STATE: u32 = 1;
            h = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE | MUTEX_MODIFY_STATE, 0, n.as_ptr());
        }
        (!h.is_null()).then_some(Handle(h))
    }
}

pub fn last_error() -> u32 {
    unsafe { GetLastError() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_clean_https_addresses_are_opened() {
        for bad in ["http://a.com", "file:///C:/a.exe", "https://a.com/\" --x", "https://a.com/a b", "calc.exe"] {
            assert!(!open_url(bad), "{bad}");
        }
    }

    #[test]
    fn registry_values_come_and_go() {
        let key = format!(r"Software\GCC LITE test {}", std::process::id());
        reg_set(Root::User, &format!(r"{key}\inner"), "text", Value::Text("Ağ ü")).unwrap();
        reg_set(Root::User, &key, "number", Value::Number(1070)).unwrap();
        assert_eq!(reg_text(Root::User, &format!(r"{key}\inner"), "text", 0).as_deref(), Some("Ağ ü"));
        assert_eq!(reg_u32(Root::User, &key, "number"), Some(1070));
        reg_delete(Root::User, &key).unwrap();
        assert_eq!(reg_u32(Root::User, &key, "number"), None);
        assert!(reg_subkeys(Root::User, &key, 0).is_empty());
        reg_delete(Root::User, &key).unwrap();
    }

    /// Started by hand as administrator: `GCC_LITE_URL=https://… cargo test open_address -- --ignored`
    #[test]
    #[ignore = "opens the browser"]
    fn open_address() {
        let Ok(url) = std::env::var("GCC_LITE_URL") else { return };
        assert!(is_elevated() && open_url(&url));
    }
}
