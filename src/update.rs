//! Replaces the installed program with the latest release.
//!
//! This runs with administrator rights. The new program is checked in memory and
//! only written to `Program Files`, where other programs cannot exchange it
//! before it is started.

use std::process::Command;
use std::time::Duration;
use std::{fs, io};

use crate::config::Config;
use crate::install::{self, Options};
use crate::net::app;
use crate::net::http::NetError;
use crate::startup;

/// Error numbers for what Windows has none for. It leaves those with this bit to
/// programs.
const SERVER: i32 = 0x2000_0002;
const DAMAGED: i32 = 0x2000_0003;

/// Downloads, checks and installs it. The installation closes the running copy and
/// opens the new one.
pub fn run(cfg: &Config) -> io::Result<()> {
    install::need_administrator()?;
    let Some(release) = app::latest().map_err(error)?.filter(app::Release::is_newer) else { return Ok(()) };
    let program = app::fetch(&release).map_err(error)?;
    let options = Options { start: startup::status(cfg).start, desktop: install::has_desktop_link(), stock: false };

    let file = install::folder().join(install::NEW);
    fs::write(&file, program)?;
    let result = Command::new(&file).arg("--install").args(options.arguments().split(' ')).status();
    // Windows holds a program for a moment after its end.
    for _ in 0..50 {
        if fs::remove_file(&file).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    match result?.code() {
        Some(0) => Ok(()),
        code => Err(io::Error::from_raw_os_error(code.unwrap_or(1))),
    }
}

fn error(e: NetError) -> io::Error {
    io::Error::from_raw_os_error(match e {
        NetError::Offline(code) => code as i32,
        NetError::Status(_) => SERVER,
        NetError::BadData => DAMAGED,
    })
}

/// Why it did not work, in the words of Windows if it has any.
pub fn reason(code: u32) -> Option<String> {
    let own = code & 0x2000_0000 != 0;
    // Other errors than those of Windows are reported as 1.
    (code > 1 && !own).then(|| io::Error::from_raw_os_error(code as i32).to_string())
}
