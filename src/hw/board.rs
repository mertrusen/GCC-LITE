//! Identity of the board, and the names of its headers.

use super::curve::Role;
use super::rgb;
use super::zones::{self, Layout};
use crate::lang::Name;
use crate::net::date::Date;
use crate::win::{Root, reg_bytes, reg_subkeys, reg_text};

#[derive(Clone, Default, Debug)]
pub struct Board {
    pub maker: String,
    pub model: String,
    pub bios: String,
    pub bios_date: Option<Date>,
    /// Board tag used in GIGABYTE's BIOS list, for example `8ARPL327`.
    pub tag: Option<String>,
    /// What the BIOS says about the lights, see [`super::zones`]
    pub lights: Option<u32>,
}

impl Board {
    /// The BIOS functions and light commands belong to GIGABYTE. Nobody knows what
    /// they do on a board of another brand, so they are never tried there.
    pub fn is_gigabyte(&self) -> bool {
        self.maker.to_ascii_lowercase().contains("gigabyte")
    }

    /// The light zones. `asked` is what the BIOS answered when it was asked
    /// directly, which takes administrator rights.
    pub fn zones(&self, asked: Option<u32>) -> Layout {
        let chip = if self.is_gigabyte() { rgb::present() } else { None };
        zones::layout(&self.model, asked.or(self.lights), chip)
    }
}

const BIOS_KEY: &str = r"HARDWARE\DESCRIPTION\System\BIOS";
const SSDT_KEY: &str = r"HARDWARE\ACPI\SSDT";

/// Reads what is known about the board. Needs no administrator rights.
pub fn read() -> Board {
    let get = |name| reg_text(Root::Machine, BIOS_KEY, name, 0).unwrap_or_default().trim().to_string();
    let mut board = Board {
        maker: get("BaseBoardManufacturer"),
        model: get("BaseBoardProduct"),
        bios: get("BIOSVersion"),
        bios_date: Date::from_smbios(&get("BIOSReleaseDate")),
        ..Board::default()
    };
    if board.is_gigabyte() {
        (board.tag, board.lights) = search_acpi();
    }
    board
}

/// Both are constants in one of the tables Windows keeps in the registry.
fn search_acpi() -> (Option<String>, Option<u32>) {
    let mut tables = Vec::new();
    for oem in reg_subkeys(Root::Machine, SSDT_KEY, 256) {
        for table in reg_subkeys(Root::Machine, &format!(r"{SSDT_KEY}\{oem}"), 256) {
            let first = oem.trim_matches('_') == "GBT" && table.starts_with("GSWApp");
            tables.push((!first, format!(r"{SSDT_KEY}\{oem}\{table}")));
        }
    }
    // The most likely one first.
    tables.sort();
    let (mut tag, mut lights) = (None, None);
    for (_, path) in tables {
        for rev in reg_subkeys(Root::Machine, &path, 256) {
            let Some(aml) = reg_bytes(Root::Machine, &format!(r"{path}\{rev}"), "00000000") else { continue };
            tag = tag.or_else(|| scan_tag(&aml));
            lights = lights.or_else(|| scan_lights(&aml));
            if tag.is_some() && lights.is_some() {
                return (tag, lights);
            }
        }
    }
    (tag, lights)
}

/// The number for the lights in the method behind [`super::wmi::HW_LED`]. Its
/// code compares the question with 0, 4, 8, … and stores a constant for each:
/// `If (_T_0 == 8) { Local0 = 0x014001DF }`.
fn scan_lights(aml: &[u8]) -> Option<u32> {
    /// Finds the answer to one question and where the code goes on.
    fn answer(aml: &[u8], question: u8) -> Option<(u32, usize)> {
        const LEN: usize = 4 + 2 + 2 + 4 + 1;
        aml.windows(LEN).enumerate().find_map(|(i, w)| {
            let fits = w[..3] == *b"_T_" && w[4..8] == [0x0A, question, 0x70, 0x0C] && w[12] == 0x60;
            fits.then(|| (u32::from_le_bytes([w[8], w[9], w[10], w[11]]), i + LEN))
        })
    }
    let mut rest = aml;
    // The two questions follow each other; other methods look similar.
    while let Some((_, end)) = answer(rest, 4) {
        rest = &rest[end..];
        if let Some((id, at)) = answer(rest, 8)
            && at <= 32
        {
            return Some(id);
        }
    }
    None
}

/// The first ACPI string made of `8`, four capital letters and three digits.
fn scan_tag(aml: &[u8]) -> Option<String> {
    // ACPI marks a string with 0x0D and ends it with NUL.
    aml.windows(10).find_map(|w| {
        let s = &w[1..9];
        let ok = w[0] == 0x0D
            && w[9] == 0
            && s[0] == b'8'
            && s[1..5].iter().all(u8::is_ascii_uppercase)
            && s[5..].iter().all(u8::is_ascii_digit);
        ok.then(|| String::from_utf8_lossy(s).into_owned())
    })
}

// ---------------------------------------------------------------- header names

pub const TEMPS: usize = 9;
pub const FANS: usize = 13;
pub const VOLTS: usize = 6;
/// Fan headers of the main chip.
pub const MAIN_FANS: usize = 6;

/// Sensors and fan headers of a board, in the order of the chips: fans 0–5 are
/// on the main chip, 6–8 on the second one, 9–12 on the light controller.
/// Temperatures 6–8 are inputs of the second chip.
#[derive(Clone, Debug, PartialEq)]
pub struct Labels {
    /// The board is in the table; otherwise the names are only the usual ones
    pub known: bool,
    pub temps: [Option<Name>; TEMPS],
    pub fans: [Option<(Name, Role)>; FANS],
    pub volts: [Option<Name>; VOLTS],
    /// Speed input of each header of the main chip
    pub tach: [u8; MAIN_FANS],
}

/// What is connected where, one line per board:
///
/// `A A008090A C123O-ef4 SHCGVe4f2 SM`
///
/// - `A` or `I` for an AMD or Intel processor; the same number can stand for
///   different boards;
/// - the number the BIOS gives for the board's sensors (`HWConfig` 4);
/// - one letter per fan header, see [`fan_name`];
/// - one letter per temperature, see [`temp_name`];
/// - the last two voltages, see [`volt_name`];
/// - optionally `3=4`: the speed of header 3 is on input 4.
const TABLE: &str = include_str!("boards.txt");

/// The usual wiring. Every header that has a pump on some board counts as a pump
/// header until the user says otherwise.
const USUAL: &str = "C1bcO???????? SHCGV?????? --";

/// Names for a board. The list lives as long as the program does.
pub fn labels(sensors: u32, intel: bool) -> &'static Labels {
    let key = format!("{} {sensors:08X} ", if intel { 'I' } else { 'A' });
    let row = TABLE.lines().find_map(|l| l.strip_prefix(&key));
    let mut l = parse(row.unwrap_or(USUAL));
    l.known = row.is_some();
    Box::leak(Box::new(l))
}

pub fn is_intel() -> bool {
    const CPU: &str = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";
    reg_text(Root::Machine, CPU, "VendorIdentifier", 0).is_some_and(|v| v.contains("Intel"))
}

fn parse(row: &str) -> Labels {
    let mut col = row.split(' ');
    let mut letters = || col.next().unwrap_or_default().bytes();
    let mut l = Labels {
        known: false,
        temps: [None; TEMPS],
        fans: [None; FANS],
        volts: [None; VOLTS],
        tach: std::array::from_fn(|i| i as u8),
    };
    for (i, (o, c)) in l.fans.iter_mut().zip(letters()).enumerate() {
        *o = fan_name(c, i);
    }
    for (i, (o, c)) in l.temps.iter_mut().zip(letters()).enumerate() {
        *o = temp_name(c, i);
    }
    l.volts[..4].copy_from_slice(&VOLT_NAMES);
    for (o, c) in l.volts[4..].iter_mut().zip(letters()) {
        *o = volt_name(c);
    }
    if let [fan, b'=', input] = *letters().collect::<Vec<u8>>() {
        l.tach[usize::from(fan - b'0')] = input - b'0';
    }
    l
}

const CASE: [Name; 8] = [
    ("Kasa fanı 1", "System fan 1"),
    ("Kasa fanı 2", "System fan 2"),
    ("Kasa fanı 3", "System fan 3"),
    ("Kasa fanı 4", "System fan 4"),
    ("Kasa fanı 5", "System fan 5"),
    ("Kasa fanı 6", "System fan 6"),
    ("Kasa fanı 7", "System fan 7"),
    ("Kasa fanı 8", "System fan 8"),
];
const PUMP: [Name; 8] = [
    ("Kasa fanı 1 / pompa", "System fan 1 / pump"),
    ("Kasa fanı 2 / pompa", "System fan 2 / pump"),
    ("Kasa fanı 3 / pompa", "System fan 3 / pump"),
    ("Kasa fanı 4 / pompa", "System fan 4 / pump"),
    ("Kasa fanı 5 / pompa", "System fan 5 / pump"),
    ("Kasa fanı 6 / pompa", "System fan 6 / pump"),
    ("Kasa fanı 7 / pompa", "System fan 7 / pump"),
    ("Kasa fanı 8 / pompa", "System fan 8 / pump"),
];
const PLAIN: [Name; FANS] = [
    ("Fan 1", "Fan 1"),
    ("Fan 2", "Fan 2"),
    ("Fan 3", "Fan 3"),
    ("Fan 4", "Fan 4"),
    ("Fan 5", "Fan 5"),
    ("Fan 6", "Fan 6"),
    ("Fan 7", "Fan 7"),
    ("Fan 8", "Fan 8"),
    ("Fan 9", "Fan 9"),
    ("Fan 10", "Fan 10"),
    ("Fan 11", "Fan 11"),
    ("Fan 12", "Fan 12"),
    ("Fan 13", "Fan 13"),
];
const PLAIN_TEMPS: [Name; TEMPS] = [
    ("Sıcaklık 1", "Temperature 1"),
    ("Sıcaklık 2", "Temperature 2"),
    ("Sıcaklık 3", "Temperature 3"),
    ("Sıcaklık 4", "Temperature 4"),
    ("Sıcaklık 5", "Temperature 5"),
    ("Sıcaklık 6", "Temperature 6"),
    ("Sıcaklık 7", "Temperature 7"),
    ("Sıcaklık 8", "Temperature 8"),
    ("Sıcaklık 9", "Temperature 9"),
];
const VOLT_NAMES: [Option<Name>; 4] = [
    Some(("İşlemci Vcore", "CPU Vcore")),
    Some(("+3,3 V", "+3.3 V")),
    Some(("+12 V", "+12 V")),
    Some(("+5 V", "+5 V")),
];

/// `1`–`8` system fan, `a`–`h` system fan or pump, `?` unknown header.
fn fan_name(letter: u8, index: usize) -> Option<(Name, Role)> {
    Some(match letter {
        b'C' => (("İşlemci fanı", "CPU fan"), Role::Cpu),
        b'O' => (("CPU OPT / pompa", "CPU OPT / pump"), Role::Pump),
        b'1'..=b'8' => (CASE[usize::from(letter - b'1')], Role::Case),
        b'a'..=b'h' => (PUMP[usize::from(letter - b'a')], Role::Pump),
        b'W' => (("Güçlü pompa", "High power pump"), Role::Pump),
        b'P' => (("Yonga seti fanı", "Chipset fan"), Role::Board),
        b'V' => (("VRM fanı", "VRM fan"), Role::Board),
        b'D' => (("Bellek fanı", "Memory fan"), Role::Board),
        b'M' => (("M.2 fanı", "M.2 fan"), Role::Board),
        b'?' => (PLAIN[index], Role::Pump),
        _ => return None,
    })
}

fn temp_name(letter: u8, index: usize) -> Option<Name> {
    Some(match letter {
        b'S' => ("Kasa", "Case"),
        b'2' => ("Kasa 2", "Case 2"),
        b'H' => ("Yonga seti", "Chipset"),
        b'C' => ("İşlemci", "CPU"),
        b'G' => ("Ekran kartı yuvası", "PCIe x16 slot"),
        b'g' => ("PCIe x16 yuvası 2", "PCIe x16 slot 2"),
        b'8' => ("PCIe x8 yuvası", "PCIe x8 slot"),
        b'4' => ("PCIe x4 yuvası", "PCIe x4 slot"),
        b'V' => ("VRM", "VRM"),
        b'v' => ("VRM 2", "VRM 2"),
        b'O' => ("VRM (SoC)", "VRM (SoC)"),
        b'e' => ("Harici algılayıcı 1", "External sensor 1"),
        b'f' => ("Harici algılayıcı 2", "External sensor 2"),
        b'?' => PLAIN_TEMPS[index],
        _ => return None,
    })
}

fn volt_name(letter: u8) -> Option<Name> {
    Some(match letter {
        b'S' => ("İşlemci SoC", "CPU SoC"),
        b'M' => ("İşlemci Misc", "CPU Misc"),
        b'P' => ("İşlemci VDDP", "CPU VDDP"),
        b'1' => ("İşlemci Vcore 2", "CPU Vcore 2"),
        b'D' => ("Bellek C/D", "DRAM C/D"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_is_found_in_aml() {
        let mut aml = b"\x08GGGA\x12\x34\x06\x0dF13e\0\x0dX870 AORUS ELITE WIFI7 ICE\0\x0d8ARPL327\0\x0c".to_vec();
        assert_eq!(scan_tag(&aml).as_deref(), Some("8ARPL327"));
        aml.clear();
        assert_eq!(scan_tag(&aml), None);
        assert_eq!(scan_tag(b"\x0d8arpl327\0"), None);
        assert_eq!(scan_tag(b"\x0d8ARPL3270\0"), None);
    }

    /// `cargo test -- --ignored --nocapture this_computer`: only reads.
    #[test]
    #[ignore = "depends on the computer"]
    fn this_computer() {
        let b = read();
        let z = b.zones(None);
        let names: Vec<&str> = z.zones.iter().map(|z| z.name.1).collect();
        println!("{b:?}\n{:?} exact={} missing={} {names:?}", rgb::present(), z.exact, z.missing);
        println!("intel={}", is_intel());
    }

    #[test]
    fn light_number_is_found_in_aml() {
        // From a real board: questions 0, 4, 8 and 12.
        let aml = b"\xa0\x0d\x93_T_0\x00\x70GGGC\x60\xa1\x4c\x07\xa0\x0f\x93_T_0\x0a\x04\x70\x0c\x0a\x09\x08\xa0\x60\
            \xa1\x49\x06\xa0\x0f\x93_T_0\x0a\x08\x70\x0c\xdf\x01\x40\x01\x60\xa1\x46\x05\xa0\x0d\x93_T_0\x0a\x0c\x70\x0b\x45\x1f\x60";
        assert_eq!(scan_lights(aml), Some(0x0140_01DF));
        for n in 0..aml.len() - 24 {
            assert_eq!(scan_lights(&aml[..n]), None, "cut after {n} bytes");
        }
        // Another method that only looks similar comes first.
        let mut two = b"_T_1\x0a\x04\x70\x0c\x01\x02\x03\x04\x60".to_vec();
        two.extend([0; 40]);
        two.extend(aml);
        assert_eq!(scan_lights(&two), Some(0x0140_01DF));
    }

    fn english(l: &Labels) -> (Vec<&str>, Vec<&str>) {
        (
            l.fans.iter().map(|f| f.map_or("", |f| f.0.1)).collect(),
            l.temps.iter().map(|t| t.map_or("", |t| t.1)).collect(),
        )
    }

    #[test]
    fn a_known_board_has_its_own_names() {
        let l = labels(0xA008_090A, false);
        assert!(l.known);
        let (fans, temps) = english(l);
        assert_eq!(fans[..5], ["CPU fan", "System fan 1", "System fan 2", "System fan 3", "CPU OPT / pump"]);
        assert_eq!(fans[5..9], ["", "System fan 5 / pump", "System fan 6 / pump", "System fan 4"]);
        assert_eq!(temps[..5], ["Case", "Chipset", "CPU", "PCIe x16 slot", "VRM"]);
        assert_eq!(temps[5..], ["External sensor 1", "PCIe x4 slot", "External sensor 2", "Case 2"]);
        assert_eq!(l.volts[4].unwrap().1, "CPU SoC");
    }

    #[test]
    fn an_unknown_board_gets_the_usual_names() {
        let l = labels(0x1234_5678, false);
        assert!(!l.known);
        assert_eq!(l.fans.iter().flatten().count(), FANS);
        assert_eq!(l.fans[0].unwrap().1, Role::Cpu);
        // Only the first system header can be told to stand still right away.
        assert!(l.fans[2..].iter().flatten().all(|f| f.1 == Role::Pump));
        assert_eq!(l.volts[4], None);
    }

    #[test]
    fn the_processor_tells_boards_with_the_same_number_apart() {
        let (amd, intel) = (labels(0x4005_0607, false), labels(0x4005_0607, true));
        assert_eq!(amd.fans[3].unwrap().0.1, "Chipset fan");
        assert_eq!(intel.fans[3].unwrap().0.1, "System fan 3 / pump");
        assert_eq!((amd.temps[5].unwrap().1, intel.temps[5].unwrap().1), ("Chipset", "Case 2"));
    }

    #[test]
    fn every_line_of_the_table_is_valid() {
        let mut seen = std::collections::HashSet::new();
        for line in TABLE.lines() {
            let (key, row) = line.split_at(11);
            assert!(seen.insert(key), "{key} twice");
            assert!(matches!(&key[..2], "A " | "I ") && u32::from_str_radix(&key[2..10], 16).is_ok(), "{line}");
            let l = parse(row);
            let col: Vec<&str> = row.split(' ').collect();
            let used = |s: &str| s.bytes().filter(|&b| b != b'-').count();
            assert_eq!(l.fans.iter().flatten().count(), used(col[0]), "{line}");
            assert_eq!(l.temps.iter().flatten().count(), used(col[1]), "{line}");
            assert_eq!(l.volts[4..].iter().flatten().count(), used(col[2]), "{line}");
            assert!(col.len() == 3 || col.len() == 4 && l.tach[3] == 4, "{line}");
            assert_eq!(l.fans[0].unwrap().1, Role::Cpu, "{line}");
            assert_eq!(l.temps[2].unwrap().1, "CPU", "{line}");
            for (name, role) in l.fans.iter().flatten() {
                assert_eq!(name.1.contains("pump"), *role == Role::Pump, "{line}");
            }
        }
        assert_eq!(seen.len(), 245);
    }
}
