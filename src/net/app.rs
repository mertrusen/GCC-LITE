//! Is there a newer release of this program?

use super::http::{Client, NetError};

/// Address of the project, for example `https://github.com/someone/GCC-LITE`.
pub const PROJECT: &str = env!("CARGO_PKG_REPOSITORY");

/// Page with the latest release.
pub fn release_page() -> String {
    format!("{PROJECT}/releases/latest")
}

/// The latest release if it is newer than this program.
pub fn check() -> Result<Option<String>, NetError> {
    let Some(repo) = PROJECT.strip_prefix("https://github.com/") else { return Ok(None) };
    let client = Client::new("api.github.com")?;
    let answer = match client.get(&format!("/repos/{repo}/releases/latest"), 1 << 20) {
        // No release yet.
        Err(NetError::Status(404)) => return Ok(None),
        a => a?,
    };
    let tag = tag(&String::from_utf8_lossy(&answer)).ok_or(NetError::BadData)?;
    Ok(newer(&tag, env!("CARGO_PKG_VERSION")).then_some(tag))
}

/// `"tag_name": "v1.2.0"` → `1.2.0`
fn tag(json: &str) -> Option<String> {
    let rest = json.split_once("\"tag_name\"")?.1.trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    let v = rest.split_once('"')?.0.trim_start_matches('v');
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
    fn the_project_has_an_address() {
        assert!(PROJECT.starts_with("https://github.com/") && !PROJECT.ends_with('/'));
    }
}
