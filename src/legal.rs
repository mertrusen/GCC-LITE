//! The license of the program and of what it contains. Both come with every copy.

use std::path::{Path, PathBuf};
use std::{fs, io};

use crate::{install, win};

/// Name of the file next to the installed program
pub const FILE: &str = "LICENSE.txt";

fn text() -> String {
    let all = [include_str!("../LICENSE"), include_str!("../THIRD-PARTY-NOTICES.txt")];
    all.map(str::trim_end).join("\n\n\n").replace("\r\n", "\n").replace('\n', "\r\n") + "\r\n"
}

pub fn write(folder: &Path) -> io::Result<PathBuf> {
    let to = folder.join(FILE);
    fs::write(&to, text())?;
    Ok(to)
}

/// Shows it in the program that opens text files. A copy that is not installed
/// has no such file yet and writes it into the folder for temporary files.
pub fn show() -> bool {
    let own = install::folder().join(FILE);
    let file = if install::is_this() && own.is_file() {
        own
    } else {
        let folder = std::env::temp_dir().join(crate::NAME);
        match fs::create_dir_all(&folder).and_then(|()| write(&folder)) {
            Ok(file) => file,
            Err(_) => return false,
        }
    };
    win::shell_open(&file.to_string_lossy())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_part_is_named() {
        let text = text();
        assert!(text.starts_with("MIT License") && text.ends_with("\r\n"));
        // What the lock file lists beyond this program has to be in the notices.
        let names =
            include_str!("../Cargo.lock").lines().filter_map(|l| l.strip_prefix("name = \"")?.strip_suffix('"'));
        for name in names.filter(|n| *n != "gcc-lite") {
            // The import libraries for the kinds of processors belong to windows-targets.
            let name = if name.starts_with("windows_") { "windows-targets" } else { name };
            assert!(text.contains(name), "{name} is missing in THIRD-PARTY-NOTICES.txt");
        }
    }
}
