//! Language of the interface. Texts are written in both languages where they are used:
//! `t!("Fanlar", "Fans")`.

use std::sync::atomic::{AtomicBool, Ordering};

static TURKISH: AtomicBool = AtomicBool::new(true);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Lang {
    /// Turkish if that is the language of Windows, English otherwise
    #[default]
    Auto,
    Turkish,
    English,
}

/// A text in Turkish and in English.
pub type Name = (&'static str, &'static str);

pub fn set(lang: Lang) {
    let turkish = match lang {
        Lang::Turkish => true,
        Lang::English => false,
        Lang::Auto => system_is_turkish(),
    };
    TURKISH.store(turkish, Ordering::Relaxed);
}

pub fn is_turkish() -> bool {
    TURKISH.load(Ordering::Relaxed)
}

pub fn pick(name: Name) -> &'static str {
    if is_turkish() { name.0 } else { name.1 }
}

#[macro_export]
macro_rules! t {
    ($tr:expr, $en:expr) => {
        if $crate::lang::is_turkish() { $tr } else { $en }
    };
}

fn system_is_turkish() -> bool {
    // The lower ten bits are the language without its region; Turkish is 0x1F.
    unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() & 0x3FF == 0x1F }
}

/// A decimal number; Turkish writes it with a comma.
pub fn decimal(v: f32, digits: usize) -> String {
    let s = format!("{v:.digits$}");
    if is_turkish() { s.replace('.', ",") } else { s }
}

/// A whole number with separators: `1.234.567`, in English `1,234,567`.
pub fn number(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(if is_turkish() { '.' } else { ',' });
        }
        out.push(c);
    }
    out
}

/// An amount of data. `step` is 1000 for what the makers of drives write on
/// them, and 1024 for what Windows shows.
pub fn size(bytes: u64, step: u64) -> String {
    let (mut v, mut unit) = (bytes as f64, 0);
    while v >= step as f64 * 0.9995 && unit < 5 {
        v /= step as f64;
        unit += 1;
    }
    let digits = match v {
        _ if unit < 2 || v >= 99.95 => 0,
        9.995.. => 1,
        _ => 2,
    };
    // No zeros at the end: `1 TB`, not `1.00 TB`.
    let text = decimal(v as f32, digits);
    let text = if digits > 0 { text.trim_end_matches('0').trim_end_matches(['.', ',']) } else { &text };
    format!("{text} {}", ["B", "KB", "MB", "GB", "TB", "PB"][unit])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_sizes() {
        // Other tests change the language at the same time.
        let plain = |s: String| s.replace(',', ".");
        assert_eq!(plain(number(0)), "0");
        assert_eq!(plain(number(999)), "999");
        assert_eq!(plain(number(1000)), "1.000");
        assert_eq!(plain(number(114_649_459)), "114.649.459");
        for (bytes, step, want) in [
            (1_024_209_543_168, 1000, "1.02 TB"),
            (480_103_981_056, 1000, "480 GB"),
            (1_000_170_586_112, 1000, "1 TB"),
            (20_204_469_883_392, 1000, "20.2 TB"),
            (16 << 30, 1024, "16 GB"),
            (512_544_948_224, 1024, "477 GB"),
            (10_747_351_040, 1024, "10 GB"),
            (999_999_999, 1000, "1 GB"),
            (662 << 10, 1024, "662 KB"),
            (0, 1024, "0 B"),
            (u64::MAX, 1000, "18447 PB"),
        ] {
            let got = plain(size(bytes, step));
            assert!(got == want || got == want.replace("10 GB", "10.0 GB"), "{got} {want}");
        }
    }
}
