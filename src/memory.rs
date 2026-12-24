//! Memory modules, how much memory is in use, and by which programs.

use std::collections::HashMap;

use windows_sys::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
use windows_sys::Win32::System::SystemInformation::{
    GetSystemFirmwareTable, GlobalMemoryStatusEx, MEMORYSTATUSEX, RSMB,
};

use crate::win::from_wide;

#[derive(Clone, Debug, PartialEq)]
pub struct Module {
    pub megabytes: u64,
    /// `DDR5`
    pub kind: &'static str,
    pub maker: String,
    pub part: String,
    /// Transfers per second it runs at now, in millions; 0 if unknown
    pub speed: u32,
    /// What it was made for, as far as it can be told
    pub rated: u32,
    pub volts: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    /// As printed on the board, for example `A2`
    pub name: String,
    /// 0 for channel A, 1 for channel B
    pub channel: Option<usize>,
    pub module: Option<Module>,
}

/// Slots of the board, as the BIOS describes them.
pub fn slots() -> Vec<Slot> {
    parse(&firmware())
}

/// The socket of the processor. Some boards have an inner name there, which helps
/// nobody.
pub fn socket() -> Option<String> {
    let b = firmware();
    let name = tables(&b).iter().find(|t| t.fields[0] == 4)?.text(4);
    let good = ["AM", "LGA", "SP", "TR", "STR", "FCLGA"].iter().any(|s| name.to_ascii_uppercase().starts_with(s));
    (good && name.len() < 20).then_some(name)
}

/// What the BIOS says about the computer (SMBIOS)
fn firmware() -> Vec<u8> {
    unsafe {
        let n = GetSystemFirmwareTable(RSMB, 0, std::ptr::null_mut(), 0);
        let mut b = vec![0u8; (n as usize).min(1 << 20)];
        let n = GetSystemFirmwareTable(RSMB, 0, b.as_mut_ptr().cast(), b.len() as u32) as usize;
        // Eight bytes of version and length come first.
        b.get(8..n.min(b.len())).unwrap_or_default().to_vec()
    }
}

/// The two halves of an SMBIOS structure: its fields and its texts.
struct Table<'a> {
    fields: &'a [u8],
    texts: Vec<&'a [u8]>,
}

impl Table<'_> {
    fn word(&self, at: usize) -> u32 {
        self.fields.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]).into())
    }

    fn long(&self, at: usize) -> u32 {
        self.fields.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn text(&self, at: usize) -> String {
        let n = self.fields.get(at).copied().unwrap_or(0) as usize;
        let t = n.checked_sub(1).and_then(|n| self.texts.get(n)).copied().unwrap_or_default();
        String::from_utf8_lossy(t).trim().to_string()
    }
}

fn tables(mut b: &[u8]) -> Vec<Table<'_>> {
    let mut out = Vec::new();
    while b.len() >= 4 {
        let n = b[1] as usize;
        if n < 4 || n > b.len() {
            break;
        }
        let (fields, rest) = b.split_at(n);
        // The texts end with two zeros, even if there are none.
        let Some(end) = rest.windows(2).position(|w| w == [0, 0]) else { break };
        out.push(Table { fields, texts: rest[..end].split(|&c| c == 0).collect() });
        b = &rest[end + 2..];
        if fields[0] == 127 {
            break;
        }
    }
    out
}

fn parse(b: &[u8]) -> Vec<Slot> {
    let list: Vec<Table> = tables(b).into_iter().filter(|t| t.fields[0] == 17).collect();
    let mut channels: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for t in &list {
        let (place, bank) = (t.text(0x10), t.text(0x11));
        let channel = channel_of(&place).or_else(|| channel_of(&bank)).map(|c| {
            channels.iter().position(|x| *x == c).unwrap_or_else(|| {
                channels.push(c);
                channels.len() - 1
            })
        });
        out.push(Slot { name: slot_name(&place, channel), channel, module: module(t) });
    }
    // Two slots with the same name would be worse than the BIOS's own names.
    let same = out.iter().enumerate().any(|(i, s)| out[..i].iter().any(|o| o.name == s.name));
    if same {
        for (s, t) in out.iter_mut().zip(&list) {
            s.name = t.text(0x10);
        }
    }
    out
}

/// What tells channels apart: `P0 CHANNEL A`, `Controller1-ChannelA-DIMM0`, `DIMM_B2`.
fn channel_of(text: &str) -> Option<String> {
    let t = text.to_ascii_uppercase();
    if let Some((before, after)) = t.split_once("CHANNEL") {
        let letter = after.trim_start_matches([' ', '_', '-']).chars().next()?;
        return letter.is_ascii_alphanumeric().then(|| format!("{before}{letter}"));
    }
    let short = t.rsplit([' ', '_', '-']).next()?.as_bytes();
    match short {
        [c @ b'A'..=b'H', b'0'..=b'9'] => Some((*c as char).into()),
        _ => None,
    }
}

fn slot_name(place: &str, channel: Option<usize>) -> String {
    let up = place.to_ascii_uppercase();
    let last = up.rsplit([' ', '_', '-']).next().unwrap_or_default();
    if let [b'A'..=b'H', b'0'..=b'9'] = last.as_bytes() {
        return last.into();
    }
    // The board counts from one, the BIOS from zero.
    let digit = last.trim_start_matches("DIMM").parse::<u32>().ok();
    match (channel, digit) {
        (Some(c @ 0..8), Some(n @ 0..=3)) => format!("{}{}", (b'A' + c as u8) as char, n + 1),
        _ => place.into(),
    }
}

fn module(t: &Table) -> Option<Module> {
    let megabytes = match t.word(0x0C) {
        0 | 0xFFFF => return None,
        0x7FFF => u64::from(t.long(0x1C) & 0x7FFF_FFFF),
        // The highest bit means kilobytes.
        n if n & 0x8000 != 0 => u64::from(n & 0x7FFF) / 1024,
        n => n.into(),
    };
    let kind = match t.fields.get(0x12)? {
        0x18 => "DDR3",
        0x1A => "DDR4",
        0x1E => "LPDDR4",
        0x22 => "DDR5",
        0x23 => "LPDDR5",
        _ => "RAM",
    };
    let speed = |at: usize, long: usize| match t.word(at) {
        0xFFFF => t.long(long),
        n => n,
    };
    let part = t.text(0x1A);
    let rated = speed(0x15, 0x54).max(speed_in(&part));
    let mut now = speed(0x20, 0x58);
    // Some BIOSes give the clock, which is half the number of transfers.
    if now > 0 && (2 * now).abs_diff(rated) * 50 < rated {
        now *= 2;
    }
    let known =
        |s: String| if matches!(s.to_ascii_uppercase().as_str(), "UNKNOWN" | "UNDEFINED") { String::new() } else { s };
    Some(Module {
        megabytes,
        kind,
        maker: maker(&known(t.text(0x17))),
        part: known(part),
        speed: now,
        rated,
        volts: t.word(0x26) as f32 / 1000.0,
    })
}

/// Makers write the speed into the name: `F5-6000J3038F16G`, `CMK32GX5M2B6000C36`.
fn speed_in(part: &str) -> u32 {
    part.split(|c: char| !c.is_ascii_digit())
        .filter(|n| n.len() == 4)
        .filter_map(|n| n.parse::<u32>().ok())
        .find(|n| (2133..=9600).contains(n) && (n % 100 == 0 || matches!(n % 100, 33 | 66)))
        .unwrap_or(0)
}

/// Some BIOSes give only the number of the maker.
fn maker(s: &str) -> String {
    let id = if s.len() == 4 { u16::from_str_radix(s, 16).ok() } else { None };
    match id.map(|id| id & 0x7F7F) {
        Some(0x004E) => "Samsung".into(),
        Some(0x002D) => "SK hynix".into(),
        Some(0x002C) => "Micron".into(),
        Some(0x051B) => "Crucial".into(),
        Some(0x0118) => "Kingston".into(),
        Some(0x021E) => "Corsair".into(),
        Some(0x044D) => "G.Skill".into(),
        Some(0x044B) => "ADATA".into(),
        _ => s.into(),
    }
}

// ---------------------------------------------------------------- what the slots tell

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hint {
    /// All modules are in one channel. The slot for a second one, if it is clear
    OneChannel(Option<usize>),
    /// Runs slower than the modules can: rated and present speed
    Slow(u32, u32),
}

pub fn hints(slots: &[Slot]) -> Vec<Hint> {
    let mut out = Vec::new();
    let full: Vec<&Slot> = slots.iter().filter(|s| s.module.is_some()).collect();
    let all_known = !slots.is_empty() && slots.iter().all(|s| s.channel.is_some());
    if all_known
        && let Some(first) = full.first()
        && full.iter().all(|s| s.channel == first.channel)
        && slots.iter().any(|s| s.channel != first.channel)
    {
        // The matching slot of the next channel: beside A2 it is B2.
        let mate = slots.iter().position(|s| {
            s.channel != first.channel && s.name.get(1..) == first.name.get(1..) && s.name.len() == 2 && full.len() == 1
        });
        out.push(Hint::OneChannel(mate));
    }
    let speed = full.iter().filter_map(|s| s.module.as_ref()).map(|m| (m.rated, m.speed));
    // The slowest module sets the pace for all.
    let rated = speed.clone().map(|s| s.0).min().unwrap_or(0);
    let now = speed.map(|s| s.1).min().unwrap_or(0);
    if now > 0 && rated > now + 50 {
        out.push(Hint::Slow(rated, now));
    }
    out
}

// ---------------------------------------------------------------- use

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Usage {
    pub total: u64,
    pub used: u64,
}

pub fn usage() -> Usage {
    unsafe {
        let mut m: MEMORYSTATUSEX = std::mem::zeroed();
        m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        GlobalMemoryStatusEx(&mut m);
        Usage { total: m.ullTotalPhys, used: m.ullTotalPhys.saturating_sub(m.ullAvailPhys) }
    }
}

/// All processes of one program.
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub name: String,
    pub processes: u32,
    /// Memory that nobody else uses, like in the Task Manager
    pub bytes: u64,
}

/// The programs that use the most memory. `buffer` is kept between calls.
pub fn top(count: usize, buffer: &mut Vec<u64>) -> Vec<Program> {
    let mut all: HashMap<String, (u32, u64)> = HashMap::new();
    processes(buffer, |name, _, bytes, _| {
        let e = all.entry(name).or_default();
        *e = (e.0 + 1, e.1.saturating_add(bytes));
    });
    let mut list: Vec<Program> = all
        .into_iter()
        .map(|(name, (processes, bytes))| Program { name: short(&name).into(), processes, bytes })
        .collect();
    list.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    list.truncate(count);
    list
}

/// A name without `.exe`
pub fn short(name: &str) -> &str {
    name.strip_suffix(".exe").or_else(|| name.strip_suffix(".EXE")).unwrap_or(name)
}

/// Tells `each` about every process: its name, its number, the memory that belongs
/// to it alone, and how long it has worked (100 ns).
pub fn processes(buffer: &mut Vec<u64>, each: impl FnMut(String, u32, u64, u64)) {
    for _ in 0..4 {
        let mut need = 0;
        let status = unsafe {
            NtQuerySystemInformation(
                SystemProcessInformation,
                buffer.as_mut_ptr().cast(),
                size_of_val(&buffer[..]) as u32,
                &mut need,
            )
        };
        if status >= 0 {
            return unsafe { walk(buffer, each) };
        }
        // Too small; new processes may start before the next try.
        buffer.resize(need as usize / 8 + 8192, 0);
    }
}

/// Walks the list of `SYSTEM_PROCESS_INFORMATION`.
///
/// # Safety
/// The names in it are pointers into the same buffer, as Windows left them.
unsafe fn walk(buffer: &[u64], mut each: impl FnMut(String, u32, u64, u64)) {
    // NextEntryOffset 0, WorkingSetPrivateSize 8, UserTime 40, KernelTime 48,
    // ImageName 56 (length) and 64 (pointer), UniqueProcessId 80
    const LEN: usize = 88;
    let size = size_of_val(buffer);
    let base = buffer.as_ptr().cast::<u8>();
    let mut at = 0;
    while at + LEN <= size {
        unsafe {
            let p = base.add(at);
            let bytes = p.add(8).cast::<u64>().read_unaligned();
            let time = p.add(40).cast::<u64>().read_unaligned().wrapping_add(p.add(48).cast::<u64>().read_unaligned());
            let len = p.add(56).cast::<u16>().read_unaligned() as usize / 2;
            let text = p.add(64).cast::<*const u16>().read_unaligned();
            let pid = p.add(80).cast::<u64>().read_unaligned() as u32;
            if !text.is_null() && len > 0 {
                each(from_wide(std::slice::from_raw_parts(text, len)), pid, bytes, time);
            }
            let next = p.cast::<u32>().read_unaligned() as usize;
            if next == 0 {
                break;
            }
            at += next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `cargo test -- --ignored --nocapture memory_here`
    #[test]
    #[ignore = "depends on the computer"]
    fn memory_here() {
        let s = slots();
        println!("{s:#?}\n{:?}\n{:?}", hints(&s), usage());
        let mut b = Vec::new();
        top(8, &mut b);
        let t = std::time::Instant::now();
        let list = top(8, &mut b);
        println!("{:.2} ms, {} KB\n{list:#?}", t.elapsed().as_secs_f64() * 1000.0, b.len() / 128);
    }

    struct Stick {
        place: &'static str,
        bank: &'static str,
        size: u16,
        speed: (u16, u16),
        part: &'static str,
    }

    fn smbios(list: &[Stick]) -> Vec<u8> {
        let mut out = vec![0, 24, 0, 0];
        out.extend([0; 20]);
        out.extend(b"BIOS maker\0\0");
        // A structure without texts
        out.extend([16, 23, 1, 0]);
        out.extend([0; 19]);
        out.extend([0, 0]);
        for s in list {
            let mut t = [0u8; 92];
            t[..4].copy_from_slice(&[17, 92, 2, 0]);
            t[0x0C..0x0E].copy_from_slice(&s.size.to_le_bytes());
            t[0x12] = 0x22;
            t[0x15..0x17].copy_from_slice(&s.speed.0.to_le_bytes());
            // An empty text has the number 0 and is not in the list.
            let maker = if s.size == 0 { "Unknown" } else { "PATRIOT" };
            let mut texts = Vec::new();
            for (at, text) in [(0x10, s.place), (0x11, s.bank), (0x17, maker), (0x1A, s.part)] {
                if !text.is_empty() {
                    texts.push(text);
                    t[at] = texts.len() as u8;
                }
            }
            t[0x20..0x22].copy_from_slice(&s.speed.1.to_le_bytes());
            t[0x26..0x28].copy_from_slice(&1100u16.to_le_bytes());
            out.extend(t);
            for text in texts {
                out.extend(text.as_bytes());
                out.push(0);
            }
            out.push(0);
        }
        out.extend([127, 4, 3, 0, 0, 0]);
        out
    }

    fn stick(place: &'static str, bank: &'static str, size: u16, speed: (u16, u16), part: &'static str) -> Stick {
        Stick { place, bank, size, speed, part }
    }

    fn am5(second: u16) -> Vec<Slot> {
        parse(&smbios(&[
            stick("DIMM 0", "P0 CHANNEL A", 0, (0, 0), "Unknown"),
            stick("DIMM 1", "P0 CHANNEL A", 16384, (6000, 6000), "6000 Series"),
            stick("DIMM 0", "P0 CHANNEL B", 0, (0, 0), "Unknown"),
            stick("DIMM 1", "P0 CHANNEL B", second, (6000, 6000), "6000 Series"),
        ]))
    }

    #[test]
    fn slots_of_a_real_board() {
        let s = am5(0);
        assert_eq!(s.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["A1", "A2", "B1", "B2"]);
        let m = s[1].module.as_ref().unwrap();
        assert_eq!((m.megabytes, m.kind, m.speed, m.maker.as_str(), m.volts), (16384, "DDR5", 6000, "PATRIOT", 1.1));
        assert!(s[0].module.is_none() && s[2].module.is_none());
        assert_eq!(hints(&s), [Hint::OneChannel(Some(3))]);
        assert_eq!(hints(&am5(16384)), []);
    }

    #[test]
    fn names_of_other_boards() {
        let names = |list: &[(&'static str, &'static str)]| -> Vec<String> {
            let sticks: Vec<Stick> = list.iter().map(|&(p, b)| stick(p, b, 8192, (3200, 3200), "")).collect();
            parse(&smbios(&sticks)).into_iter().map(|s| s.name).collect()
        };
        let intel = [
            ("Controller0-ChannelA-DIMM0", "BANK 0"),
            ("Controller0-ChannelA-DIMM1", "BANK 0"),
            ("Controller1-ChannelA-DIMM0", "BANK 0"),
            ("Controller1-ChannelA-DIMM1", "BANK 0"),
        ];
        assert_eq!(names(&intel), ["A1", "A2", "B1", "B2"]);
        assert_eq!(names(&[("ChannelA-DIMM0", "BANK 0"), ("ChannelB-DIMM0", "BANK 2")]), ["A1", "B1"]);
        assert_eq!(names(&[("DIMM_A1", "BANK 0"), ("DIMM_B1", "BANK 1")]), ["A1", "B1"]);
        // Nothing is made up where the BIOS does not name the channel.
        let plain =
            parse(&smbios(&[stick("DIMM 0", "BANK 0", 8192, (0, 0), ""), stick("DIMM 1", "BANK 1", 0, (0, 0), "")]));
        assert_eq!(plain[0].name, "DIMM 0");
        assert_eq!((plain[0].channel, hints(&plain).len()), (None, 0));
        // The same place twice
        assert_eq!(names(&[("DIMM 0", "CHANNEL A"), ("DIMM 0", "CHANNEL A")]), ["DIMM 0", "DIMM 0"]);
    }

    #[test]
    fn slow_memory_is_noticed() {
        let run = |speed, part| {
            hints(&parse(&smbios(&[
                stick("DIMM_A2", "", 16384, speed, part),
                stick("DIMM_B2", "", 16384, speed, part),
            ])))
        };
        assert_eq!(run((4800, 4800), "F5-6000J3038F16G"), [Hint::Slow(6000, 4800)]);
        assert_eq!(run((6000, 6000), "F5-6000J3038F16G"), []);
        assert_eq!(run((3200, 2133), "KF3200C16D4/8GX"), [Hint::Slow(3200, 2133)]);
        assert_eq!(run((3200, 1600), "CMK16GX4M2B3200C16"), [], "a clock, not transfers");
        assert_eq!(run((4800, 4800), "KF560C36BBE-16"), [], "no speed in the name");
        assert_eq!(run((4800, 0), "x"), [], "unknown");
        // Four digits that are not a speed
        assert_eq!((speed_in("99U5471-056.A00LF"), speed_in("CT16G4DFRA32A"), speed_in("M378A1K43CB2-CTD")), (0, 0, 0));
    }

    #[test]
    fn sizes_and_makers() {
        let size =
            |s: u16| parse(&smbios(&[stick("DIMM 0", "", s, (0, 0), "")]))[0].module.as_ref().map(|m| m.megabytes);
        assert_eq!((size(0), size(0xFFFF), size(8192), size(0x8000 | 4096)), (None, None, Some(8192), Some(4)));
        assert_eq!(
            (maker("04CD"), maker("80CE"), maker("G.Skill"), maker("ABCD")),
            ("G.Skill".into(), "Samsung".into(), "G.Skill".into(), "ABCD".into())
        );
    }

    #[test]
    fn broken_tables_do_no_harm() {
        let good = smbios(&[stick("DIMM 0", "P0 CHANNEL A", 16384, (6000, 6000), "6000 Series")]);
        for n in 0..good.len() {
            parse(&good[..n]);
        }
        let mut seed = 7u32;
        for _ in 0..3000 {
            let mut b = good.clone();
            for _ in 0..4 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let at = (seed >> 8) as usize % b.len();
                b[at] = seed as u8;
            }
            hints(&parse(&b));
        }
    }

    #[test]
    fn programs_are_listed() {
        let mut b = Vec::new();
        let list = top(500, &mut b);
        assert!(list.windows(2).all(|w| w[0].bytes >= w[1].bytes));
        let me = std::env::current_exe().unwrap().file_stem().unwrap().to_string_lossy().into_owned();
        // Windows cuts long names in this list.
        let mine = list.iter().find(|p| me.starts_with(&p.name) || p.name.starts_with(&me));
        assert!(mine.is_some_and(|p| p.processes >= 1 && p.bytes > 100_000), "{me} {mine:?}");
        let u = usage();
        assert!(u.total > 1 << 30 && u.used > 0 && u.used < u.total);
    }
}
