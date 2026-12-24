//! Language of the interface. Turkish and English are written where they are used:
//! `t!("Fanlar", "Fans")`. The other languages are in `texts.txt`, found by the
//! English text.

use std::fmt::{Display, Write};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::t;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
pub enum Lang {
    /// The language of Windows if there is a translation, English otherwise
    #[default]
    Auto,
    English,
    Chinese,
    Russian,
    Spanish,
    Portuguese,
    German,
    Turkish,
}

impl Lang {
    pub const ALL: [Lang; 7] =
        [Lang::English, Lang::Chinese, Lang::Russian, Lang::Spanish, Lang::Portuguese, Lang::German, Lang::Turkish];

    /// In the language itself, so that everybody finds their own.
    pub fn name(self) -> &'static str {
        match self {
            Lang::Auto => t!("Otomatik", "Automatic"),
            Lang::English => "English",
            Lang::Chinese => "简体中文",
            Lang::Russian => "Русский",
            Lang::Spanish => "Español",
            Lang::Portuguese => "Português (Brasil)",
            Lang::German => "Deutsch",
            Lang::Turkish => "Türkçe",
        }
    }

    /// In the settings file and in `texts.txt`
    pub fn code(self) -> &'static str {
        match self {
            Lang::Auto => "auto",
            Lang::English => "en",
            Lang::Chinese => "zh",
            Lang::Russian => "ru",
            Lang::Spanish => "es",
            Lang::Portuguese => "pt",
            Lang::German => "de",
            Lang::Turkish => "tr",
        }
    }

    pub fn from_code(code: &str) -> Lang {
        Lang::ALL.into_iter().find(|l| l.code() == code).unwrap_or(Lang::Auto)
    }

    /// The language of Windows.
    pub fn system() -> Lang {
        // The lower ten bits are the language without its region.
        match unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() } & 0x3FF {
            0x04 => Lang::Chinese,
            0x07 => Lang::German,
            0x0A => Lang::Spanish,
            0x16 => Lang::Portuguese,
            0x19 => Lang::Russian,
            0x1F => Lang::Turkish,
            _ => Lang::English,
        }
    }
}

static NOW: AtomicU8 = AtomicU8::new(Lang::Turkish as u8);

// Tests run side by side, and some of them change the language.
#[cfg(test)]
thread_local!(static OWN: std::cell::Cell<Option<Lang>> = const { std::cell::Cell::new(None) });

pub fn set(lang: Lang) {
    let lang = if lang == Lang::Auto { Lang::system() } else { lang };
    #[cfg(test)]
    OWN.set(Some(lang));
    #[cfg(not(test))]
    NOW.store(lang as u8, Ordering::Relaxed);
}

/// The language on screen, never `Auto`.
pub fn now() -> Lang {
    #[cfg(test)]
    if let Some(l) = OWN.get() {
        return l;
    }
    let n = NOW.load(Ordering::Relaxed);
    Lang::ALL.into_iter().find(|&l| l as u8 == n).unwrap_or(Lang::English)
}

/// A text in Turkish and in English.
pub type Name = (&'static str, &'static str);

pub fn pick(name: Name) -> &'static str {
    match now() {
        Lang::Turkish => name.0,
        Lang::English => name.1,
        other => translate(other, name.1).unwrap_or(name.1),
    }
}

#[macro_export]
macro_rules! t {
    ($tr:expr, $en:expr) => {
        $crate::lang::pick(($tr, $en))
    };
}

/// Puts values into a text: `fill(t!("{0} sn önce", "{0} s ago"), &[&12])`. Every
/// language can place them where they belong.
pub fn fill(pattern: &str, values: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(pattern.len() + 16);
    let mut rest = pattern;
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        let place = rest[at + 1..].split_once('}').and_then(|(n, after)| Some((n.parse::<usize>().ok()?, after)));
        let Some((n, after)) = place else {
            out.push('{');
            rest = &rest[at + 1..];
            continue;
        };
        if let Some(v) = values.get(n) {
            let _ = write!(out, "{v}");
        }
        rest = after;
    }
    out + rest
}

// ---------------------------------------------------------------- translations

const TEXTS: &str = include_str!("texts.txt");
/// Texts with a number are in the list once, with `#` in its place.
const NUMBERS: std::ops::RangeInclusive<u8> = 1..=13;

type Table = Vec<(&'static str, &'static str)>;

fn translate(lang: Lang, english: &str) -> Option<&'static str> {
    // Only the language in use is ever read.
    static TABLES: [OnceLock<Table>; 8] = [const { OnceLock::new() }; 8];
    let table = TABLES[lang as usize].get_or_init(|| table(lang.code()));
    table.binary_search_by(|e| e.0.cmp(english)).ok().map(|i| table[i].1)
}

/// The list is made of paragraphs: the English text, then a line for each language.
fn table(code: &str) -> Table {
    let mut all = Table::new();
    for part in TEXTS.split("\n\n") {
        let mut lines = part.lines().filter(|l| !l.starts_with('#') && !l.is_empty());
        let Some(english) = lines.next() else { continue };
        let own = lines.find_map(|l| l.strip_prefix(code)?.strip_prefix(' '));
        let Some(own) = own else { continue };
        if english.contains('#') {
            let numbered = |s: &str, n: u8| -> &'static str { Box::leak(s.replace('#', &n.to_string()).into()) };
            all.extend(NUMBERS.map(|n| (numbered(english, n), numbered(own, n))));
        } else {
            all.push((english, own));
        }
    }
    all.sort_unstable();
    all
}

// ---------------------------------------------------------------- numbers and dates

/// A decimal number with the comma or point of the language.
pub fn decimal(v: f32, digits: usize) -> String {
    let s = format!("{v:.digits$}");
    if matches!(now(), Lang::English | Lang::Chinese) { s } else { s.replace('.', ",") }
}

/// A whole number with separators: `1.234.567`, in English `1,234,567`.
pub fn number(n: u64) -> String {
    let mark = match now() {
        Lang::English | Lang::Chinese => ',',
        Lang::Russian => '\u{A0}',
        _ => '.',
    };
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(mark);
        }
        out.push(c);
    }
    out
}

/// `%38` in Turkish, `38 %` or `38%` elsewhere
pub fn percent(v: impl std::fmt::Display) -> String {
    match now() {
        Lang::Turkish => format!("%{v}"),
        Lang::English | Lang::Chinese | Lang::Portuguese => format!("{v}%"),
        _ => format!("{v}\u{A0}%"),
    }
}

/// `24.12.2026`
pub fn date(year: u16, month: u8, day: u8) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    match now() {
        Lang::Chinese => format!("{year}-{month:02}-{day:02}"),
        Lang::Spanish | Lang::Portuguese => format!("{day:02}/{month:02}/{year}"),
        Lang::Turkish | Lang::German | Lang::Russian => format!("{day:02}.{month:02}.{year}"),
        _ => format!("{day} {} {year}", MONTHS[(usize::from(month) + 11) % 12]),
    }
}

/// Text as it stands in XML → as it is meant
pub fn unescape(s: &str) -> String {
    let marks = [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&amp;", "&")];
    marks.iter().fold(s.to_owned(), |s, (from, to)| s.replace(from, to))
}

/// `24.12`
pub fn day(month: u16, day: u16) -> String {
    match now() {
        Lang::English | Lang::Auto => format!("{month:02}/{day:02}"),
        Lang::Chinese => format!("{month:02}-{day:02}"),
        Lang::Spanish | Lang::Portuguese => format!("{day:02}/{month:02}"),
        _ => format!("{day:02}.{month:02}"),
    }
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
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::Path;

    const OTHERS: [Lang; 5] = [Lang::Chinese, Lang::Russian, Lang::Spanish, Lang::Portuguese, Lang::German];

    #[test]
    fn numbers_and_sizes() {
        // Other tests change the language at the same time.
        let plain = |s: String| s.replace([',', '\u{A0}'], ".");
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

    #[test]
    fn values_go_where_the_text_says() {
        assert_eq!(fill("{1} of {0}, {1}", &[&"a{1}", &2]), "2 of a{1}, 2");
        assert_eq!(fill("{ {x} {7}.", &[&1]), "{ {x} .");
        assert_eq!(fill("", &[]), "");
    }

    #[test]
    fn codes_and_names() {
        for l in Lang::ALL {
            assert_eq!(Lang::from_code(l.code()), l);
        }
        assert_eq!((Lang::from_code("xx"), Lang::from_code("auto")), (Lang::Auto, Lang::Auto));
        assert_eq!(translate(Lang::German, "Fans"), Some("Lüfter"));
        assert!(translate(Lang::Russian, "System fan 3 / pump").is_some_and(|s| s.contains('3')));
        assert_eq!(translate(Lang::Spanish, "not in the list"), None);
    }

    /// The text of a string literal and what follows it.
    fn literal(s: &str) -> Option<(String, &str)> {
        let mut chars = s.trim_start().strip_prefix('"')?.char_indices().peekable();
        let body = &s.trim_start()[1..];
        let mut out = String::new();
        while let Some((i, c)) = chars.next() {
            match c {
                '"' => return Some((out, &body[i + 1..])),
                '\\' => match chars.next()?.1 {
                    'n' => out.push('\n'),
                    '\n' => while chars.next_if(|c| c.1.is_whitespace()).is_some() {},
                    c => out.push(c),
                },
                c => out.push(c),
            }
        }
        None
    }

    /// Every pair of texts in the source, with the files it is in.
    fn pairs() -> BTreeMap<String, BTreeSet<String>> {
        fn visit(dir: &Path, out: &mut BTreeMap<String, BTreeSet<String>>) {
            for f in std::fs::read_dir(dir).unwrap().flatten() {
                let path = f.path();
                if path.is_dir() {
                    visit(&path, out);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
                    // The tests stand at the end; the pictures use texts of their own.
                    let code = text.split("#[cfg(test)]\nmod tests").next().unwrap();
                    if path.ends_with("shots.rs") || path.ends_with("lang.rs") {
                        continue;
                    }
                    for (i, _) in code.match_indices('(') {
                        let Some((tr, rest)) = literal(&code[i + 1..]) else { continue };
                        let Some((en, rest)) = rest.trim_start().strip_prefix(',').and_then(literal) else { continue };
                        let end = rest.trim_start().trim_start_matches(',').trim_start().starts_with(')');
                        let macro_ = code[..i].ends_with("t!");
                        let names = ["disk.rs", "board.rs", "zones.rs", "rgb.rs"].iter().any(|n| path.ends_with(n));
                        if end && (macro_ || names) {
                            out.entry(en).or_default().insert(tr);
                        }
                    }
                }
            }
        }
        let mut out = BTreeMap::new();
        visit(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut out);
        assert!(out.len() > 300, "{}", out.len());
        out
    }

    #[test]
    fn every_text_is_translated() {
        // The same in every language
        let plain = |s: &str| !s.contains(char::is_alphabetic) || KEEP.contains(&s) || s.starts_with("LED_C");
        const KEEP: [&str; 14] = [
            "Logo",
            "CPU",
            "CPU Vcore",
            "CPU Vcore 2",
            "CPU SoC",
            "CPU Misc",
            "CPU VDDP",
            "DRAM C/D",
            "VRM",
            "VRM 2",
            "VRM (SoC)",
            "+3.3 V",
            "+12 V",
            "+5 V",
        ];
        let pairs = pairs();
        let mut missing = Vec::new();
        let slots = |s: &str| (0..5).map(|i| s.matches(&format!("{{{i}}}")).count()).collect::<Vec<_>>();
        for (en, tr) in &pairs {
            assert_eq!(tr.len(), 1, "“{en}” stands for {tr:?}, but there can be only one translation");
            assert_eq!(slots(tr.first().unwrap()), slots(en), "{en}");
            for l in OTHERS {
                match translate(l, en) {
                    Some(own) => {
                        assert_eq!(slots(own), slots(en), "{en} → {own}");
                        assert!(!own.trim().is_empty() && own == own.trim(), "{en}");
                    }
                    None if plain(en) => {}
                    None => missing.push(format!("{} {en}", l.code())),
                }
            }
        }
        assert!(missing.is_empty(), "{} missing:\n{}", missing.len(), missing.join("\n"));
        // Nothing that is no longer used stays behind.
        for (en, _) in table("de") {
            let numbered = en.chars().any(|c| c.is_ascii_digit());
            assert!(numbered || pairs.contains_key(en), "not used any more: {en}");
        }
    }
}
