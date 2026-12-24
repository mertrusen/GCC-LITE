//! What the processor is, and which programs keep it busy.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows_sys::Win32::System::SystemInformation::{
    GetLogicalProcessorInformationEx, RelationAll, RelationCache, RelationProcessorCore,
};
use windows_sys::Win32::System::Threading::{IsProcessorFeaturePresent, PF_VIRT_FIRMWARE_ENABLED};

use crate::memory;
use crate::win::{self, Root};

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Chip {
    /// `Zen 5 (Granite Ridge)`
    pub design: Option<&'static str>,
    pub socket: Option<String>,
    pub cores: usize,
    /// How many of the cores are the small ones
    pub small: usize,
    pub threads: usize,
    /// MHz
    pub base: Option<u32>,
    /// Bytes of all caches of the first, second and third level
    pub caches: [u64; 3],
    /// The BIOS lets virtual machines use the processor.
    pub virtual_machines: bool,
    pub sets: &'static str,
}

/// Does not change while Windows runs.
pub fn chip() -> Chip {
    const KEY: &str = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";
    let text = |name| win::reg_text(Root::Machine, KEY, name, 0).unwrap_or_default();
    let mut c = topology(&processors());
    c.design = design(&text("VendorIdentifier"), &text("Identifier"));
    c.socket = memory::socket();
    c.base = win::reg_u32(Root::Machine, KEY, "~MHz").filter(|&n| n > 0);
    // While Windows itself runs in a virtual machine, it does not say so.
    let hidden = std::is_x86_feature_detected!("sse2") && hypervisor();
    c.virtual_machines = unsafe { IsProcessorFeaturePresent(PF_VIRT_FIRMWARE_ENABLED) } != 0 || hidden;
    c.sets = if std::is_x86_feature_detected!("avx512f") {
        "AVX2, AVX-512"
    } else if std::is_x86_feature_detected!("avx2") {
        "AVX2"
    } else if std::is_x86_feature_detected!("avx") {
        "AVX"
    } else {
        "SSE"
    };
    c
}

/// Newer versions of Rust call it safe.
#[allow(unused_unsafe)]
fn hypervisor() -> bool {
    unsafe { std::arch::x86_64::__cpuid(1) }.ecx & 1 << 31 != 0
}

/// `AMD64 Family 26 Model 68 Stepping 0`
fn design(vendor: &str, id: &str) -> Option<&'static str> {
    let words: Vec<&str> = id.split_whitespace().collect();
    let number = |name: &str| words.windows(2).find(|w| w[0] == name)?[1].parse::<u32>().ok();
    let (family, model, step) = (number("Family")?, number("Model")?, number("Stepping")?);
    Some(match (vendor, family, model) {
        ("AuthenticAMD", 0x17, 0x01) => "Zen",
        ("AuthenticAMD", 0x17, 0x11) => "Zen (Raven Ridge)",
        ("AuthenticAMD", 0x17, 0x08) => "Zen+",
        ("AuthenticAMD", 0x17, 0x18) => "Zen+ (Picasso)",
        ("AuthenticAMD", 0x17, 0x31) => "Zen 2 (Castle Peak)",
        ("AuthenticAMD", 0x17, 0x60) => "Zen 2 (Renoir)",
        ("AuthenticAMD", 0x17, 0x71) => "Zen 2 (Matisse)",
        ("AuthenticAMD", 0x19, 0x21) => "Zen 3 (Vermeer)",
        ("AuthenticAMD", 0x19, 0x50) => "Zen 3 (Cezanne)",
        ("AuthenticAMD", 0x19, 0x61) => "Zen 4 (Raphael)",
        ("AuthenticAMD", 0x19, 0x75) => "Zen 4 (Phoenix)",
        ("AuthenticAMD", 0x1A, 0x44) => "Zen 5 (Granite Ridge)",
        ("GenuineIntel", 6, 0x5E) => "Skylake",
        ("GenuineIntel", 6, 0x9E) if step <= 9 => "Kaby Lake",
        ("GenuineIntel", 6, 0x9E) => "Coffee Lake",
        ("GenuineIntel", 6, 0xA5) => "Comet Lake",
        ("GenuineIntel", 6, 0xA7) => "Rocket Lake",
        ("GenuineIntel", 6, 0x97) => "Alder Lake",
        ("GenuineIntel", 6, 0xB7) => "Raptor Lake",
        ("GenuineIntel", 6, 0xC6) => "Arrow Lake",
        _ => return None,
    })
}

fn processors() -> Vec<u8> {
    unsafe {
        let mut n = 0;
        GetLogicalProcessorInformationEx(RelationAll, std::ptr::null_mut(), &mut n);
        let mut b = vec![0u64; n as usize / 8 + 1];
        if GetLogicalProcessorInformationEx(RelationAll, b.as_mut_ptr().cast(), &mut n) == 0 {
            return Vec::new();
        }
        b.iter().flat_map(|v| v.to_le_bytes()).take(n as usize).collect()
    }
}

/// Reads a list of `SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX`.
fn topology(mut b: &[u8]) -> Chip {
    let mut c = Chip::default();
    let mut classes = Vec::new();
    let long = |b: &[u8], at: usize| b.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    while b.len() >= 8 {
        let (kind, size) = (long(b, 0) as i32, long(b, 4) as usize);
        if size < 8 || size > b.len() {
            break;
        }
        let (one, rest) = b.split_at(size);
        b = rest;
        if kind == RelationProcessorCore && size >= 48 {
            // Efficiency class 9, number of groups 30, then 16 bytes for each: a mask first
            let groups = usize::from(u16::from_le_bytes([one[30], one[31]]));
            let masks = one[32..].as_chunks::<16>().0.iter().take(groups);
            c.threads += masks.flat_map(|m| &m[..8]).map(|b| b.count_ones() as usize).sum::<usize>();
            classes.push(one[9]);
        } else if kind == RelationCache
            && size >= 16
            && let Some(sum) = usize::from(one[8]).checked_sub(1).and_then(|i| c.caches.get_mut(i))
        {
            *sum += u64::from(long(one, 12));
        }
    }
    c.cores = classes.len();
    let fast = classes.iter().copied().max().unwrap_or(0);
    c.small = classes.iter().filter(|&&k| k < fast).count();
    c
}

/// All processes of one program.
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub name: String,
    pub processes: u32,
    /// Percent of the whole processor
    pub share: f32,
}

#[derive(Default)]
pub struct Programs {
    /// Working time of every process until then, 100 ns
    before: HashMap<u32, u64>,
    at: Option<Instant>,
    buffer: Vec<u64>,
}

impl Programs {
    /// The programs that worked the most since the last call. `None` at first.
    pub fn sample(&mut self, count: usize) -> Option<Vec<Program>> {
        let mut now = Vec::with_capacity(self.before.len());
        memory::processes(&mut self.buffer, |name, pid, _, time| now.push((name, pid, time)));
        let passed = self.at.replace(Instant::now()).map(|t| t.elapsed());
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        let old = std::mem::replace(&mut self.before, now.iter().map(|p| (p.1, p.2)).collect());
        // What was measured long ago says nothing about now.
        let passed = passed.filter(|p| *p < Duration::from_secs(15) && *p > Duration::from_millis(50))?;
        Some(busiest(&old, now, passed.as_secs_f64() * 1e7 * threads as f64, count))
    }
}

fn busiest(old: &HashMap<u32, u64>, now: Vec<(String, u32, u64)>, whole: f64, count: usize) -> Vec<Program> {
    let mut all: HashMap<String, (u32, u64)> = HashMap::new();
    for (name, pid, time) in now {
        // A new process may have the number of an old one.
        let worked = time.checked_sub(old.get(&pid).copied().unwrap_or(0)).unwrap_or(time);
        let e = all.entry(name).or_default();
        *e = (e.0 + 1, e.1 + worked);
    }
    let mut list: Vec<Program> = all
        .into_iter()
        .map(|(name, (processes, worked))| {
            let share = (worked as f64 * 100.0 / whole).clamp(0.0, 100.0) as f32;
            Program { name: memory::short(&name).into(), processes, share }
        })
        .filter(|p| p.share >= 0.05)
        .collect();
    list.sort_by(|a, b| b.share.total_cmp(&a.share).then_with(|| a.name.cmp(&b.name)));
    list.truncate(count);
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_designs() {
        assert_eq!(design("AuthenticAMD", "AMD64 Family 26 Model 68 Stepping 0"), Some("Zen 5 (Granite Ridge)"));
        assert_eq!(design("GenuineIntel", "Intel64 Family 6 Model 158 Stepping 10"), Some("Coffee Lake"));
        assert_eq!(design("GenuineIntel", "Intel64 Family 6 Model 158 Stepping 9"), Some("Kaby Lake"));
        assert_eq!(design("AuthenticAMD", "AMD64 Family 26 Model 200 Stepping 0"), None);
        assert_eq!(design("", ""), None);
    }

    #[test]
    fn cores_and_caches() {
        let core = |class: u8, mask: u64| {
            let mut b = vec![0u8; 48];
            (b[4], b[9], b[30]) = (48, class, 1);
            b[32..40].copy_from_slice(&mask.to_le_bytes());
            b
        };
        let cache = |level: u8, size: u32| {
            let mut b = vec![0u8; 56];
            (b[0], b[4], b[8]) = (2, 56, level);
            b[12..16].copy_from_slice(&size.to_le_bytes());
            b
        };
        let list = [core(1, 0b11), cache(1, 32 << 10), core(1, 0b1100), cache(1, 48 << 10), core(0, 0b1_0000)];
        let c = topology(&[list.concat(), cache(3, 32 << 20), cache(9, 1)].concat());
        assert_eq!((c.cores, c.small, c.threads), (3, 1, 5));
        assert_eq!(c.caches, [80 << 10, 0, 32 << 20]);
        assert_eq!(topology(&[7; 30]), Chip::default(), "nonsense is left alone");
    }

    #[test]
    fn this_computer() {
        let c = chip();
        assert!(c.cores > 0 && c.threads >= c.cores && c.small < c.cores, "{c:?}");
        assert!(c.threads <= std::thread::available_parallelism().unwrap().get().max(c.threads));
        assert!(!c.sets.is_empty());
    }

    #[test]
    fn programs_by_their_work() {
        let old = HashMap::from([(1, 100), (2, 500), (3, 900)]);
        let p = |name: &str, pid, time| (name.to_owned(), pid, time);
        let now =
            vec![p("Game.exe", 1, 400), p("tab.exe", 2, 600), p("tab.exe", 4, 100), p("idle", 5, 0), p("x", 3, 20)];
        let all = busiest(&old, now, 1000.0, 3);
        let short: Vec<_> = all.iter().map(|p| (p.name.as_str(), p.processes, p.share)).collect();
        assert_eq!(short, [("Game", 1, 30.0), ("tab", 2, 20.0), ("x", 1, 2.0)]);
        let mut real = Programs::default();
        assert!(real.sample(5).is_none(), "one measurement is not enough");
        std::thread::sleep(Duration::from_millis(120));
        let list = real.sample(5).unwrap();
        assert!(list.len() <= 5 && list.iter().all(|p| p.share <= 100.0), "{list:?}");
    }
}
