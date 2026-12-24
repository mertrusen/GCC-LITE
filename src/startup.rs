//! Starting with Windows.
//!
//! The fan chip needs administrator rights, so the `Run` key of the registry is
//! not enough: a task with the highest rights is created in the Task Scheduler.
//! It only ever runs the copy in `Program Files`, which cannot be changed
//! without administrator rights, so no other program can use the task to gain
//! them.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{fs, io};

use crate::config::Config;
use crate::{NAME, install, win};

const NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Start {
    #[default]
    Off,
    /// Apply the saved settings and close; nothing stays behind
    Apply,
    /// Run in the tray
    Tray,
}

impl Start {
    fn argument(self) -> &'static str {
        if self == Start::Tray { "--tray" } else { "--apply" }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Installed {
    pub start: Start,
    /// The startup copy is another version or uses another settings file
    pub stale: bool,
}

fn task_file() -> PathBuf {
    win::system_dir().join("Tasks").join(NAME)
}

/// The definition of the task, `None` if there is none.
fn task() -> Option<String> {
    match fs::read(task_file()) {
        Ok(b) => Some(decode(&b)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        // The file is open to administrators only; schtasks answers everybody.
        Err(_) => run(&["/query", "/tn", NAME, "/xml", "ONE"]).ok(),
    }
}

pub fn exists() -> bool {
    task().is_some()
}

/// Needs no administrator rights.
pub fn status(cfg: &Config) -> Installed {
    let Some(xml) = task() else { return Installed::default() };
    let args = task_arguments(&xml);
    let start = [Start::Tray, Start::Apply].into_iter().find(|s| args.starts_with(s.argument())).unwrap_or_default();
    let current = || args == cfg.arguments(start.argument()) && same_file(&win::exe_path(), &install::exe());
    Installed { start, stale: start != Start::Off && !current() }
}

/// Creates, changes or deletes the startup task. Needs administrator rights.
pub fn set(start: Start, cfg: &Config) -> io::Result<()> {
    if start == Start::Off {
        return run(&["/delete", "/tn", NAME, "/f"]).map(drop);
    }
    let sid = win::user_sid().ok_or_else(|| io::Error::other("SID"))?;
    install::files()?;
    // The definition is written to the protected folder as well, so that no
    // other program can change the command in between.
    let xml = install::folder().join("task.xml");
    let text = task_xml(start, &install::exe(), &cfg.arguments(start.argument()), &sid);
    let bytes: Vec<u8> = [0xFEFFu16].into_iter().chain(text.encode_utf16()).flat_map(u16::to_le_bytes).collect();
    fs::write(&xml, bytes)?;
    let r = run(&["/create", "/tn", NAME, "/xml", &xml.to_string_lossy(), "/f"]);
    let _ = fs::remove_file(&xml);
    r.map(drop)
}

/// Runs the task now. Every user may do that with their own task.
pub fn run_now() -> io::Result<()> {
    run(&["/run", "/tn", NAME]).map(drop)
}

/// The task that starts GIGABYTE Control Center with Windows: switches it off, or on
/// again. `true` if there was something to switch. Needs administrator rights.
pub fn gcc(on: bool) -> io::Result<bool> {
    const TASK: &str = "GCC";
    // Without that program there is no such task, and another one stays untouched.
    let Ok(xml) = run(&["/query", "/tn", TASK, "/xml"]) else { return Ok(false) };
    if !xml.to_lowercase().contains("gigabyte") || enabled(&xml) == on {
        return Ok(false);
    }
    run(&["/change", "/tn", TASK, if on { "/enable" } else { "/disable" }]).map(|_| true)
}

/// A trigger can be switched off by itself; what counts is the setting of the task.
fn enabled(xml: &str) -> bool {
    let settings = xml.split_once("<Settings>").map_or("", |(_, rest)| rest);
    !settings.contains("<Enabled>false</Enabled>")
}

fn run(args: &[&str]) -> io::Result<String> {
    let exe = win::system_dir().join("schtasks.exe");
    let out = Command::new(exe).args(args).creation_flags(NO_WINDOW).output()?;
    if out.status.success() {
        Ok(decode(&out.stdout))
    } else {
        Err(io::Error::other(format!("schtasks {}", out.status.code().unwrap_or(-1))))
    }
}

/// The task file is UTF-16, the output of `schtasks` is in the console's encoding.
fn decode(b: &[u8]) -> String {
    match b.strip_prefix(&[0xFF, 0xFE]) {
        Some(wide) => String::from_utf16_lossy(&win::units_le(wide)),
        None => String::from_utf8_lossy(b).into_owned(),
    }
}

fn task_arguments(xml: &str) -> String {
    let inner = xml.split_once("<Arguments>").and_then(|(_, rest)| rest.split_once("</Arguments>"));
    unescape(inner.map_or("", |(args, _)| args))
}

fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((fs::read(a), fs::read(b)), (Ok(x), Ok(y)) if x == y)
}

fn task_xml(start: Start, exe: &Path, args: &str, sid: &str) -> String {
    let (command, args) = (escape(&exe.to_string_lossy()), escape(args));
    // The program in the tray notices by itself when the computer wakes up.
    let resume = if start == Start::Apply {
        "    <EventTrigger>\r\n      <Enabled>true</Enabled>\r\n      <Subscription>&lt;QueryList&gt;&lt;Query \
         Id=\"0\" Path=\"System\"&gt;&lt;Select Path=\"System\"&gt;*[System[Provider[@Name='Microsoft-Windows-\
         Power-Troubleshooter'] and EventID=1]]&lt;/Select&gt;&lt;/Query&gt;&lt;/QueryList&gt;</Subscription>\r\n\
         \x20     <Delay>PT5S</Delay>\r\n    </EventTrigger>\r\n"
    } else {
        ""
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\r\n\
         <Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\r\n\
         \x20 <RegistrationInfo>\r\n    <Description>{NAME}</Description>\r\n  </RegistrationInfo>\r\n\
         \x20 <Triggers>\r\n    <LogonTrigger>\r\n      <Enabled>true</Enabled>\r\n      <UserId>{sid}</UserId>\r\n    \
         </LogonTrigger>\r\n{resume}  </Triggers>\r\n\
         \x20 <Principals>\r\n    <Principal id=\"Author\">\r\n      <UserId>{sid}</UserId>\r\n      \
         <LogonType>InteractiveToken</LogonType>\r\n      <RunLevel>HighestAvailable</RunLevel>\r\n    </Principal>\r\n  \
         </Principals>\r\n\
         \x20 <Settings>\r\n    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>\r\n    \
         <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>\r\n    \
         <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\r\n    \
         <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>\r\n    <Priority>7</Priority>\r\n  </Settings>\r\n\
         \x20 <Actions Context=\"Author\">\r\n    <Exec>\r\n      <Command>{command}</Command>\r\n      \
         <Arguments>{args}</Arguments>\r\n    </Exec>\r\n  </Actions>\r\n</Task>\r\n"
    )
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn unescape(s: &str) -> String {
    s.replace("&quot;", "\"").replace("&gt;", ">").replace("&lt;", "<").replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_task_that_is_switched_off() {
        let xml = "<Task><Triggers><LogonTrigger><Enabled>false</Enabled></LogonTrigger></Triggers>\
            <Settings><Hidden>true</Hidden></Settings></Task>";
        assert!(enabled(xml));
        assert!(!enabled(&xml.replace("<Hidden>", "<Enabled>false</Enabled><Hidden>")));
    }

    #[test]
    fn xml_holds_the_protected_path_and_mode() {
        let x = task_xml(Start::Tray, Path::new(r"C:\Program Files\A&B\gcc-lite.exe"), "--tray", "S-1-5-21-1");
        assert!(x.contains(r"<Command>C:\Program Files\A&amp;B\gcc-lite.exe</Command>"));
        assert!(x.contains("<Arguments>--tray</Arguments>"));
        assert!(!x.contains("EventTrigger"));
        let y = task_xml(Start::Apply, Path::new("p.exe"), "--apply", "S-1-5-21-1");
        assert!(y.contains("--apply") && y.contains("Microsoft-Windows-Power-Troubleshooter"));
    }

    #[test]
    fn arguments_survive_the_task_file() {
        let args = r#"--apply --config "D:\Araçlar & <Oyun>\&amp;\gcc-lite.ini""#;
        let xml = task_xml(Start::Apply, Path::new("p.exe"), args, "S-1-5-21-1");
        let bytes: Vec<u8> = [0xFEFFu16].into_iter().chain(xml.encode_utf16()).flat_map(u16::to_le_bytes).collect();
        assert_eq!(task_arguments(&decode(&bytes)), args);
        assert_eq!(task_arguments(&decode(xml.as_bytes())), args);
        assert_eq!(task_arguments("<Task/>"), "");
    }

    /// `GCC_LITE_XML=path cargo test -- --ignored task_files` writes the
    /// definitions so that the Task Scheduler can check them.
    #[test]
    #[ignore = "writes files"]
    fn task_files() {
        let out = std::env::var("GCC_LITE_XML").expect("GCC_LITE_XML");
        let (sid, cfg) = (win::user_sid().unwrap(), Config::new(PathBuf::from(r"D:\Araçlar & Oyun\gcc-lite.ini")));
        for (name, start) in [("tray", Start::Tray), ("apply", Start::Apply)] {
            let args = cfg.arguments(start.argument());
            fs::write(format!("{out}-{name}.xml"), task_xml(start, &install::exe(), &args, &sid)).unwrap();
        }
        println!("{:?}", status(&cfg));
    }
}
