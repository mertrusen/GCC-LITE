//! The program is its own installer. It copies itself to `Program Files`,
//! which only administrators can change, adds itself to the Start menu and to
//! Windows' list of installed apps, and can take all of that back.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::time::Duration;
use std::{fs, io};

use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};
use windows_sys::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows_sys::core::{GUID, HRESULT, PCWSTR};

use crate::config::Config;
use crate::dll::ole32::{CoCreateInstance, CoInitializeEx, CoUninitialize};
use crate::service::{self, Service};
use crate::startup::{self, Start};
use crate::win::{self, Root, Value, wide};
use crate::{NAME, VERSION, background, instance, legal};

const EXE: &str = "gcc-lite.exe";
/// The next version, while it is being installed
pub const NEW: &str = "update.exe";
const ENTRY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\GCC LITE";

/// What the setup window asks.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Options {
    pub start: Start,
    pub desktop: bool,
    /// Give the fans the recommended setting at the first start
    pub stock: bool,
}

impl Options {
    pub fn arguments(&self) -> String {
        let start = match self.start {
            Start::Off => "off",
            Start::Apply => "apply",
            Start::Tray => "tray",
        };
        let flag = |on: bool, text: &'static str| if on { text } else { "" };
        format!("--start={start}{}{}", flag(self.desktop, " --desktop"), flag(self.stock, " --stock-fans"))
    }

    /// Without `--start` the program starts with Windows, in the tray.
    pub fn parse(args: &[String]) -> Options {
        let has = |name: &str| args.iter().any(|a| a == name);
        let start = args.iter().find_map(|a| a.strip_prefix("--start="));
        Options {
            start: match start {
                Some("off") => Start::Off,
                Some("apply") => Start::Apply,
                _ => Start::Tray,
            },
            desktop: has("--desktop"),
            stock: has("--stock-fans"),
        }
    }
}

// ---------------------------------------------------------------- places

pub fn folder() -> PathBuf {
    const PROGRAM_FILES: i32 = 0x26;
    win::known_folder(PROGRAM_FILES).unwrap_or_else(|| PathBuf::from(r"C:\Program Files")).join(NAME)
}

pub fn exe() -> PathBuf {
    folder().join(EXE)
}

/// Is this the installed copy?
pub fn is_this() -> bool {
    let (this, there) = (win::exe_path(), exe());
    this.to_string_lossy().to_lowercase() == there.to_string_lossy().to_lowercase()
}

/// Version of the installed copy.
pub fn installed() -> Option<String> {
    win::reg_text(Root::Machine, ENTRY, "DisplayVersion", 0).filter(|_| exe().is_file())
}

fn start_menu_link() -> Option<PathBuf> {
    const COMMON_PROGRAMS: i32 = 0x17;
    Some(win::known_folder(COMMON_PROGRAMS)?.join(format!("{NAME}.lnk")))
}

fn desktop_link() -> Option<PathBuf> {
    const COMMON_DESKTOP: i32 = 0x19;
    Some(win::known_folder(COMMON_DESKTOP)?.join(format!("{NAME}.lnk")))
}

pub fn has_desktop_link() -> bool {
    desktop_link().is_some_and(|l| l.exists())
}

// ---------------------------------------------------------------- install

/// Needs administrator rights. Starts the installed program at the end.
pub fn install(o: &Options, mut cfg: Config) -> io::Result<()> {
    need_administrator()?;
    // Nobody may keep the old file open while it is replaced.
    drop(instance::replace());
    files()?;
    if let Some(link) = desktop_link() {
        if o.desktop { shortcut(&link, &exe())? } else { remove_file(&link)? }
    }
    if o.start != Start::Off || startup::exists() {
        startup::set(o.start, &cfg)?;
    }
    cfg.stock |= o.stock;
    // Two programs must not write to the same fans. Removing this one brings it back.
    if service::state() == Service::Running && service::switch(false).is_ok() {
        cfg.gcc_off = true;
    }
    cfg.save()?;
    std::process::Command::new(exe()).spawn()?;
    Ok(())
}

pub fn need_administrator() -> io::Result<()> {
    if win::is_elevated() { Ok(()) } else { Err(io::Error::from_raw_os_error(ERROR_ACCESS_DENIED as i32)) }
}

/// The program itself, its Start menu entry and its place in the list of apps.
pub fn files() -> io::Result<()> {
    let to = exe();
    if !is_this() {
        // Read and written instead of copied: a copy would keep the mark of the
        // web, and Windows would ask about the program at every start.
        let program = fs::read(win::exe_path())?;
        if !fs::read(&to).is_ok_and(|old| old == program) {
            fs::create_dir_all(folder())?;
            let new = to.with_extension("new");
            fs::write(&new, &program)?;
            if fs::rename(&new, &to).is_err() {
                // A running program cannot be replaced, but moved out of the way.
                set_aside(&to)?;
                fs::rename(&new, &to)?;
            }
        }
    }
    legal::write(&folder())?;
    if let Some(link) = start_menu_link() {
        shortcut(&link, &to)?;
    }
    register(&to)
}

fn register(exe: &Path) -> io::Result<()> {
    let path = exe.to_string_lossy();
    let size = fs::metadata(exe)?.len().div_ceil(1024) as u32;
    let texts = [
        ("DisplayName", NAME.to_string()),
        ("DisplayVersion", VERSION.to_string()),
        ("Publisher", format!("{NAME} contributors")),
        ("DisplayIcon", path.to_string()),
        ("InstallLocation", folder().to_string_lossy().into_owned()),
        ("UninstallString", format!("\"{path}\" --uninstall")),
        ("QuietUninstallString", format!("\"{path}\" --uninstall --quiet")),
        ("URLInfoAbout", crate::net::app::PROJECT.to_string()),
    ];
    for (name, text) in &texts {
        win::reg_set(Root::Machine, ENTRY, name, Value::Text(text))?;
    }
    for (name, n) in [("EstimatedSize", size), ("NoModify", 1), ("NoRepair", 1)] {
        win::reg_set(Root::Machine, ENTRY, name, Value::Number(n))?;
    }
    Ok(())
}

// ---------------------------------------------------------------- remove

/// Error number of a removal that could not give the fans their old settings
/// back. Windows leaves numbers with this bit to programs.
pub const FANS_KEPT: i32 = 0x2000_0001;

/// Takes everything back. Needs administrator rights. The settings stay unless
/// asked otherwise.
pub fn remove(cfg: &Config, settings: bool) -> io::Result<()> {
    need_administrator()?;
    drop(instance::replace());
    let fans = background::restore_fans(cfg.clone());
    if startup::exists() {
        startup::set(Start::Off, cfg)?;
    }
    if cfg.gcc_off && service::state() == Service::Disabled {
        let _ = service::switch(true);
    }
    if cfg.gcc_start_off {
        let _ = startup::gcc(true);
    }
    for link in [start_menu_link(), desktop_link()].into_iter().flatten() {
        remove_file(&link)?;
    }
    let exe = exe();
    if remove_file(&exe).is_err() {
        // The program that is being removed is this one.
        set_aside(&exe)?;
    }
    for name in [legal::FILE, NEW] {
        let _ = remove_file(&folder().join(name));
    }
    remove_folder(&folder());
    if settings {
        cfg.delete();
    }
    win::reg_delete(Root::Machine, ENTRY)?;
    if fans { Ok(()) } else { Err(io::Error::from_raw_os_error(FANS_KEPT)) }
}

fn remove_file(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Deletes an empty folder. A program that is just ending can hold it for a moment.
fn remove_folder(dir: &Path) {
    for _ in 0..20 {
        let in_use = |e: &io::Error| e.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32);
        if !fs::remove_dir(dir).is_err_and(|e| in_use(&e)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Moves a running program out of the way; Windows deletes it at its next start.
fn set_aside(exe: &Path) -> io::Result<()> {
    let name = format!("gcc-lite-{}-{}.old", std::process::id(), win::tick());
    let temp = win::system_dir().with_file_name("Temp").join(&name);
    let to = match fs::rename(exe, &temp) {
        Ok(()) => temp,
        // `Program Files` can be on another drive than Windows.
        Err(_) => {
            let beside = exe.with_file_name(&name);
            fs::rename(exe, &beside)?;
            beside
        }
    };
    win::delete_at_restart(&to);
    Ok(())
}

// ---------------------------------------------------------------- shortcuts

const SHELL_LINK: GUID = GUID::from_u128(0x00021401_0000_0000_C000_000000000046);
const I_SHELL_LINK: GUID = GUID::from_u128(0x000214F9_0000_0000_C000_000000000046);
const I_PERSIST_FILE: GUID = GUID::from_u128(0x0000010B_0000_0000_C000_000000000046);

/// A COM object. The numbers are places in its table of functions, in the order
/// of the Windows headers.
struct Object(*mut c_void);

impl Object {
    /// # Safety
    /// `F` is the signature of function number `n`, starting with the object.
    unsafe fn function<F: Copy>(&self, n: usize) -> F {
        const { assert!(size_of::<F>() == size_of::<usize>()) };
        unsafe {
            let table = *self.0.cast::<*const usize>();
            std::mem::transmute_copy(&*table.add(n))
        }
    }

    unsafe fn set_text(&self, n: usize, text: &Path) -> HRESULT {
        let text = wide(text);
        unsafe { self.function::<unsafe extern "system" fn(*mut c_void, PCWSTR) -> HRESULT>(n)(self.0, text.as_ptr()) }
    }
}

impl Drop for Object {
    fn drop(&mut self) {
        unsafe { self.function::<unsafe extern "system" fn(*mut c_void) -> u32>(2)(self.0) };
    }
}

fn check(result: HRESULT) -> io::Result<()> {
    if result >= 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(result)) }
}

/// Creates or replaces a shortcut to the program.
fn shortcut(link: &Path, target: &Path) -> io::Result<()> {
    unsafe {
        let ready = CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED as u32) >= 0;
        let result = write_shortcut(link, target);
        if ready {
            CoUninitialize();
        }
        result
    }
}

unsafe fn write_shortcut(link: &Path, target: &Path) -> io::Result<()> {
    unsafe {
        let mut at = null_mut();
        check(CoCreateInstance(&SHELL_LINK, null_mut(), CLSCTX_INPROC_SERVER, &I_SHELL_LINK, &mut at))?;
        let shell = Object(at);
        check(shell.set_text(20, target))?; // SetPath
        check(shell.set_text(9, target.parent().unwrap_or(target)))?; // SetWorkingDirectory
        let mut at = null_mut();
        type Query = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
        check(shell.function::<Query>(0)(shell.0, &I_PERSIST_FILE, &mut at))?;
        let file = Object(at);
        let link = wide(link);
        type Save = unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> HRESULT;
        check(file.function::<Save>(6)(file.0, link.as_ptr(), 1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_survive_the_command_line() {
        for start in [Start::Off, Start::Apply, Start::Tray] {
            for (desktop, stock) in [(false, false), (true, false), (false, true), (true, true)] {
                let o = Options { start, desktop, stock };
                let args: Vec<String> = o.arguments().split(' ').map(String::from).collect();
                assert_eq!(Options::parse(&args), o);
            }
        }
        assert_eq!(Options::parse(&[]).start, Start::Tray, "a silent installation starts with Windows");
    }

    #[test]
    fn the_program_goes_to_a_protected_folder() {
        assert!(folder().parent().unwrap().ends_with("Program Files"), "{:?}", folder());
        assert!(start_menu_link().unwrap().ends_with(r"Start Menu\Programs\GCC LITE.lnk"));
        assert!(desktop_link().unwrap().ends_with(r"Desktop\GCC LITE.lnk"));
    }

    #[test]
    fn without_administrator_rights_nothing_is_changed() {
        if win::is_elevated() {
            return;
        }
        let cfg = || Config::new(PathBuf::from("x.ini"));
        let o = Options { start: Start::Tray, desktop: true, stock: true };
        assert_eq!(install(&o, cfg()).unwrap_err().raw_os_error(), Some(5));
        assert_eq!(remove(&cfg(), true).unwrap_err().raw_os_error(), Some(5));
    }

    #[test]
    fn a_shortcut_leads_to_its_target() {
        let dir = std::env::temp_dir().join(format!("gcc-lite-link-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (link, target) = (dir.join("Kısayol.lnk"), dir.join("Hedef ğ.exe"));
        fs::write(&target, b"x").unwrap();
        shortcut(&link, &target).unwrap();
        shortcut(&link, &target).unwrap();
        let b = fs::read(&link).unwrap();
        // A shell link starts with its header size and class.
        assert_eq!(b[..8], [0x4C, 0, 0, 0, 1, 0x14, 2, 0]);
        let name: Vec<u8> = "Hedef ğ.exe".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(b.windows(name.len()).any(|w| w == name));
        assert!(shortcut(&dir.join("no such folder").join("a.lnk"), &target).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_folder_in_use_is_deleted_a_moment_later() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_READ, FILE_SHARE_WRITE};
        let dir = std::env::temp_dir().join(format!("gcc-lite-folder-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        // The way a program holds the folder it runs in
        let mut open = fs::OpenOptions::new();
        open.read(true).share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE).custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
        let held = open.open(&dir).unwrap();
        assert_eq!(fs::remove_dir(&dir).unwrap_err().raw_os_error(), Some(ERROR_SHARING_VIOLATION as i32));
        let end = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(held);
        });
        remove_folder(&dir);
        end.join().unwrap();
        assert!(!dir.exists());
        // Files of somebody else stay.
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("mine.txt"), b"x").unwrap();
        remove_folder(&dir);
        assert!(dir.join("mine.txt").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_running_program_can_be_set_aside() {
        // Only administrators may write to the folder of Windows.
        if win::is_elevated() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("gcc-lite-aside-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("a.exe");
        fs::write(&exe, b"x").unwrap();
        set_aside(&exe).unwrap();
        assert!(!exe.exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
