//! WiFi measurements and update checks.

pub mod app;
pub mod bios;
pub mod cable;
pub mod channels;
pub mod compass;
pub mod date;
pub mod devices;
pub mod drivers;
pub mod drops;
pub mod guest;
pub mod http;
pub mod latency;
pub mod names;
pub mod repair;
pub mod speed;
pub mod updates;
pub mod wlan;

/// GIGABYTE's download server.
pub const GIGABYTE: &str = "mb.download.gigabyte.com";

/// GIGABYTE publishes its lists as UTF-16 or UTF-8.
fn decode(b: &[u8]) -> String {
    match b {
        [0xFF, 0xFE, rest @ ..] => String::from_utf16_lossy(&crate::win::units_le(rest)),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(b).into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_encodings() {
        let utf16: Vec<u8> = [0xFEFFu16].into_iter().chain("Ağ".encode_utf16()).flat_map(u16::to_le_bytes).collect();
        assert_eq!(decode(&utf16), "Ağ");
        assert_eq!(decode("\u{feff}Ağ".as_bytes()), "Ağ");
        assert_eq!(decode(b"abc"), "abc");
    }
}
