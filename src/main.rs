//! GCC LITE: fans, lighting, drives, WiFi and updates for GIGABYTE motherboards.
#![windows_subsystem = "windows"]

mod background;
mod config;
mod disk;
mod dll;
mod hw;
mod install;
mod instance;
mod lang;
mod memory;
mod net;
mod service;
mod startup;
mod system;
mod ui;
mod win;
mod worker;

use std::io::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;

use config::Config;
use install::Options;
use startup::{Installed, Start};

pub const NAME: &str = "GCC LITE";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let has = |name: &str| args.iter().any(|a| a == name);
    let cfg = Config::load();
    // Windows does not let anybody delete the folder a program runs in.
    let _ = std::env::set_current_dir(win::system_dir());
    log_crashes(cfg.dir().join("crash.log"));
    lang::set(cfg.lang);

    if has("--apply") {
        return if background::apply(cfg) { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    // The setup window starts these two with administrator rights.
    if has("--install") {
        finish(install::install(&Options::parse(&args), cfg));
    }
    if has("--uninstall") && has("--quiet") {
        finish(install::remove(&cfg, has("--settings")));
    }
    if has("--uninstall") {
        ui::setup::run(cfg, true);
        return ExitCode::SUCCESS;
    }
    if has("--setup") || is_setup(&win::exe_path()) {
        ui::setup::run(cfg, false);
        return ExitCode::SUCCESS;
    }

    let hidden = has("--tray");
    let Some(mut only) = (if has("--takeover") { instance::replace() } else { instance::single() }) else {
        return ExitCode::SUCCESS;
    };
    if !hidden && has_elevated_task(&cfg) {
        drop(only);
        if startup::run_now().is_ok() && instance::show(8000) {
            return ExitCode::SUCCESS;
        }
        let Some(again) = instance::single() else { return ExitCode::SUCCESS };
        only = again;
    }
    ui::window::run(cfg, hidden);
    drop(only);
    ExitCode::SUCCESS
}

/// The task that starts the program with Windows gives it administrator
/// rights, so it can also be used to open the program without asking again.
fn has_elevated_task(cfg: &Config) -> bool {
    !win::is_elevated() && install::is_this() && startup::status(cfg) == Installed { start: Start::Tray, stale: false }
}

/// The same program is offered as `GCC-LITE-Setup.exe`.
fn is_setup(exe: &std::path::Path) -> bool {
    exe.file_stem().is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().contains("setup"))
}

/// Ends the program with the error number of Windows, 0 for success.
fn finish(result: std::io::Result<()>) -> ! {
    std::process::exit(result.map_or_else(|e| e.raw_os_error().unwrap_or(1), |()| 0))
}

/// Writes the reason of an unexpected error into the settings folder.
fn log_crashes(path: PathBuf) {
    std::panic::set_hook(Box::new(move |info| {
        let big = std::fs::metadata(&path).is_ok_and(|m| m.len() > 64 * 1024);
        let file = std::fs::OpenOptions::new().create(true).write(true).truncate(big).append(!big).open(&path);
        if let Ok(mut f) = file {
            let _ = writeln!(f, "{NAME} {VERSION}: {info}");
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn the_file_name_decides_about_the_setup() {
        for yes in ["GCC-LITE-Setup.exe", "GCC-LITE-Setup (1).exe", "gcc-lite-0.9.0-setup.exe"] {
            assert!(is_setup(&Path::new(r"C:\Setups").join(yes)), "{yes}");
        }
        for no in ["gcc-lite.exe", "GCC-LITE-Portable.exe"] {
            assert!(!is_setup(&Path::new(r"C:\Setups").join(no)), "{no}");
        }
    }
}
