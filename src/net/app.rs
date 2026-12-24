//! The latest release of this program: is it newer, and its setup.

use std::ptr::null;

use windows_sys::Win32::Security::Cryptography::BCRYPT_SHA256_ALG_HANDLE;

use super::http::{Client, NetError};
use crate::dll::bcrypt::BCryptHash;

/// Address of the project, for example `https://github.com/someone/GCC-LITE`.
pub const PROJECT: &str = env!("CARGO_PKG_REPOSITORY");
const HOST: &str = "github.com";
const SETUP: &str = "GCC-LITE-Setup.exe";
/// No setup is ever this large.
const LIMIT: usize = 64 << 20;

type Hash = [u8; 32];

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Release {
    pub version: String,
    /// SHA-256 of the setup, as GitHub calculated it
    setup: Option<Hash>,
}

impl Release {
    /// Newer than this program
    pub fn is_newer(&self) -> bool {
        newer(&self.version, crate::VERSION)
    }

    /// Reads GitHub's answer.
    fn parse(json: &str) -> Option<Release> {
        Some(Release { version: tag(json)?, setup: hash_of(json, SETUP) })
    }
}

/// Page with the latest release.
pub fn release_page() -> String {
    format!("{PROJECT}/releases/latest")
}

/// `someone/GCC-LITE`
fn repository() -> &'static str {
    PROJECT.trim_start_matches("https://github.com/")
}

/// `None` if nothing was released yet.
pub fn latest() -> Result<Option<Release>, NetError> {
    let client = Client::new("api.github.com")?;
    match client.get(&format!("/repos/{}/releases/latest", repository()), 1 << 20) {
        Err(NetError::Status(404)) => Ok(None),
        Err(e) => Err(e),
        Ok(answer) => Release::parse(&String::from_utf8_lossy(&answer)).map(Some).ok_or(NetError::BadData),
    }
}

/// The version of the latest release if it is newer than this program.
pub fn check() -> Result<Option<String>, NetError> {
    Ok(latest()?.filter(Release::is_newer).map(|r| r.version))
}

/// Downloads the setup of a release. It is refused unless it is exactly the file
/// that was released.
pub fn fetch(release: &Release) -> Result<Vec<u8>, NetError> {
    let wanted = release.setup.ok_or(NetError::BadData)?;
    let path = format!("/{}/releases/download/v{}/{SETUP}", repository(), release.version);
    let file = Client::new(HOST)?.get(&path, LIMIT)?;
    if sha256(&file) == Some(wanted) { Ok(file) } else { Err(NetError::BadData) }
}

fn sha256(data: &[u8]) -> Option<Hash> {
    let mut out = [0u8; 32];
    let size = u32::try_from(data.len()).ok()?;
    let status = unsafe {
        BCryptHash(BCRYPT_SHA256_ALG_HANDLE, null(), 0, data.as_ptr(), size, out.as_mut_ptr(), out.len() as u32)
    };
    (status == 0).then_some(out)
}

/// The text that belongs to a name, for example `"tag_name": "v1.2.0"`
fn field<'a>(json: &'a str, name: &str) -> Option<&'a str> {
    let rest = json.split_once(&format!("\"{name}\""))?.1;
    let rest = rest.trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    Some(rest.split_once('"')?.0)
}

/// GitHub lists the name of each file before its hash, and its address behind both.
fn hash_of(json: &str, file: &str) -> Option<Hash> {
    let mut rest = json;
    while let Some(at) = rest.find("\"name\"") {
        rest = &rest[at..];
        if field(rest, "name") == Some(file) {
            let one = rest.split("\"browser_download_url\"").next()?;
            return unhex(field(one, "digest")?.strip_prefix("sha256:")?);
        }
        rest = &rest[6..];
    }
    None
}

fn unhex(s: &str) -> Option<Hash> {
    if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

/// `"tag_name": "v1.2.0"` → `1.2.0`
fn tag(json: &str) -> Option<String> {
    let v = field(json, "tag_name")?.trim_start_matches('v');
    let ok = v.len() <= 20 && v.split('.').count() == 3 && v.split('.').all(|p| p.parse::<u16>().is_ok());
    ok.then(|| v.to_string())
}

fn newer(a: &str, b: &str) -> bool {
    let parts = |s: &str| -> Vec<u16> { s.split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    parts(a) > parts(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_tags() {
        assert_eq!(tag(r#"{"url":"x","tag_name": "v1.12.0","name":"n"}"#).as_deref(), Some("1.12.0"));
        for bad in ["", "{}", r#"{"tag_name":"nightly"}"#, r#"{"tag_name":"v1.2"}"#, r#"{"tag_name":"#] {
            assert_eq!(tag(bad), None, "{bad}");
        }
        assert!(newer("1.10.0", "1.9.9"));
        assert!(!newer("1.0.0", "1.0.0") && !newer("0.9.9", "1.0.0"));
    }

    #[test]
    fn the_hash_of_the_setup() {
        let (a, b) = ("ab".repeat(32), "0C".repeat(32));
        let answer = format!(
            r#"{{"tag_name":"v2.0.0","name":"GCC LITE 2.0.0","assets":[
            {{"name": "GCC-LITE-Portable.exe","digest":"sha256:{a}","browser_download_url":"x"}},
            {{"name": "GCC-LITE-Setup.exe","uploader":{{"login":"y"}},"digest": "sha256:{b}","browser_download_url":"x"}},
            {{"name": "SHA256SUMS.txt","digest":"sha256:{a}","browser_download_url":"x"}}],
            "body":"says \\"name\\":\\"GCC-LITE-Setup.exe\\""}}"#
        );
        let release = Release::parse(&answer).unwrap();
        assert_eq!((release.version.as_str(), release.setup), ("2.0.0", Some([0x0C; 32])));
        assert!(release.is_newer());
        // A file without a hash does not get the one of the next.
        let without = answer.replace(&format!("\"digest\": \"sha256:{b}\""), "\"digest\": null");
        assert_eq!(Release::parse(&without).unwrap().setup, None);
        for bad in ["", "sha256:", "sha256:zz", "md5:00"] {
            let answer = answer.replace(&format!("sha256:{b}"), bad);
            assert_eq!(Release::parse(&answer).unwrap().setup, None, "{bad}");
        }
    }

    #[test]
    fn hashes_are_right() {
        let abc = unhex("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert!(abc.is_some() && sha256(b"abc") == abc);
        assert_ne!(sha256(b"abd"), abc);
    }

    #[test]
    fn the_project_has_an_address() {
        assert!(PROJECT.starts_with("https://github.com/") && !PROJECT.ends_with('/'));
    }
}
