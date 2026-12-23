//! The drives of this computer and the health records they keep.
//!
//! Everything is asked through the storage driver of Windows, on a handle that
//! allows neither reading nor writing. So it needs no administrator rights and
//! cannot change anything on a drive.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::{
    AtaDataTypeIdentify, AtaDataTypeLogPage, DISK_PERFORMANCE, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX,
    IOCTL_DISK_PERFORMANCE, IOCTL_STORAGE_GET_DEVICE_NUMBER, IOCTL_STORAGE_PREDICT_FAILURE,
    IOCTL_STORAGE_QUERY_PROPERTY, NVMeDataTypeLogPage, ProtocolTypeAta, ProtocolTypeNvme,
    StorageAdapterProtocolSpecificProperty, StorageDeviceProperty, StorageDeviceProtocolSpecificProperty,
    StorageDeviceSeekPenaltyProperty, StorageDeviceTemperatureProperty,
};
use windows_sys::Win32::System::Power::GetDevicePowerState;

use crate::lang::Name;
use crate::win::{Handle, wide};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bus {
    Nvme,
    Sata,
    Usb,
    Other,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Ssd,
    Hdd,
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Volume {
    pub letter: char,
    /// Total and free bytes
    pub space: Option<(u64, u64)>,
}

#[derive(Clone, Debug)]
pub struct Disk {
    pub number: u32,
    pub model: String,
    pub firmware: String,
    pub bus: Bus,
    pub kind: Kind,
    pub size: u64,
    pub volumes: Vec<Volume>,
    /// Spun down. Its health is not asked for, that would wake it up.
    pub asleep: bool,
    pub temp: Option<i16>,
    /// The drive slows itself down or takes damage above this
    pub limit: Option<i16>,
    pub health: Option<Health>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Verdict {
    Good,
    Caution,
    Bad,
}

/// Why a drive is not simply good.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Problem {
    /// The drive itself predicts that it will fail
    Failing,
    /// Too few spare cells are left
    SpareLow,
    ReadOnly,
    Degraded,
    WornOut,
    /// Sectors that could not be read or were replaced
    BadSectors(u64),
    /// Data that could not be read back correctly
    LostData(u64),
    Hot,
}

impl Problem {
    pub fn verdict(self) -> Verdict {
        match self {
            Problem::Failing | Problem::SpareLow | Problem::ReadOnly | Problem::Degraded => Verdict::Bad,
            _ => Verdict::Caution,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Amount {
    Count(u64),
    Percent(u64),
    Celsius(i64),
    Bytes(u64),
    Hours(u64),
    Minutes(u64),
    /// Several numbers packed into one
    Packed(u64),
}

/// One line of the health records.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    /// Number of a SMART attribute
    pub id: Option<u8>,
    pub name: Name,
    /// Normalized value now and at its worst
    pub level: Option<(u8, u8)>,
    pub amount: Amount,
    pub alert: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Health {
    pub problems: Vec<Problem>,
    /// What is left of the rated life, percent
    pub life: Option<u8>,
    pub written: Option<u64>,
    pub hours: Option<u64>,
    pub starts: Option<u64>,
    pub records: Vec<Record>,
}

impl Health {
    pub fn verdict(&self) -> Verdict {
        self.problems.iter().map(|p| p.verdict()).max().unwrap_or(Verdict::Good)
    }
}

/// Every drive. Can take a moment, so not for the window's thread.
pub fn all() -> Vec<Disk> {
    let volumes = volumes();
    let mut list: Vec<Disk> = (0..32).filter_map(|n| read(n, &volumes)).collect();
    // The drive with Windows on it comes first, then those with letters.
    list.sort_by_key(|d| (d.volumes.iter().map(|v| v.letter).min().unwrap_or('~'), d.number));
    list
}

fn read(number: u32, volumes: &[(u32, Volume)]) -> Option<Disk> {
    let dev = Device::open(&format!(r"\\.\PhysicalDrive{number}"))?;
    let about = parse_descriptor(&dev.query(StorageDeviceProperty, 1024)?)?;
    // Mounted images are not hardware, and an empty card reader has no size.
    if matches!(about.bus, 14 | 15) {
        return None;
    }
    let size =
        dev.control(IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[], 256).and_then(|b| u64_at(&b, 24)).filter(|&n| n > 0)?;
    let bus = match about.bus {
        17 => Bus::Nvme,
        3 | 11 => Bus::Sata,
        7 => Bus::Usb,
        _ => Bus::Other,
    };
    let penalty = dev.query(StorageDeviceSeekPenaltyProperty, 16).and_then(|b| b.get(8).copied());
    let mut disk = Disk {
        number,
        model: about.model,
        firmware: about.firmware,
        bus,
        kind: match (penalty, bus) {
            (Some(0), _) => Kind::Ssd,
            // Memory sticks say the same as hard disks.
            (Some(_), Bus::Sata | Bus::Other) => Kind::Hdd,
            _ => Kind::Unknown,
        },
        size,
        volumes: volumes.iter().filter(|v| v.0 == number).map(|v| v.1.clone()).collect(),
        asleep: dev.asleep(),
        temp: None,
        limit: None,
        health: None,
    };
    if disk.asleep {
        return Some(disk);
    }
    for v in &mut disk.volumes {
        v.space = space(v.letter);
    }
    if bus == Bus::Usb {
        // Enclosures do not pass these questions on.
        return Some(disk);
    }
    (disk.temp, disk.limit) =
        dev.query(StorageDeviceTemperatureProperty, 512).map_or((None, None), |b| parse_temperature(&b));
    disk.health = match dev.nvme_health() {
        Some(log) if bus != Bus::Sata => parse_nvme(&log),
        _ => dev.ata_health(&mut disk.kind, &disk.model),
    };
    if let Some(h) = &mut disk.health {
        disk.temp = disk.temp.or_else(|| {
            h.records.iter().find_map(|r| match r.amount {
                Amount::Celsius(t) => i16::try_from(t).ok(),
                _ => None,
            })
        });
        if disk.temp.zip(disk.limit).is_some_and(|(t, limit)| t >= limit) && !h.problems.contains(&Problem::Hot) {
            h.problems.push(Problem::Hot);
        }
    }
    Some(disk)
}

/// Letters of the local volumes with the number of their drive.
fn volumes() -> Vec<(u32, Volume)> {
    let present = unsafe { GetLogicalDrives() };
    ('A'..='Z')
        .enumerate()
        .filter(|(i, _)| present >> i & 1 != 0)
        .filter_map(|(_, letter)| {
            let root = wide(format!(r"{letter}:\"));
            // 2 removable, 3 fixed; network drives would make this wait.
            if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3) {
                return None;
            }
            let dev = Device::open(&format!(r"\\.\{letter}:"))?;
            let b = dev.control(IOCTL_STORAGE_GET_DEVICE_NUMBER, &[], 12)?;
            // 7: a disk
            (u32_at(&b, 0)? == 7).then_some((u32_at(&b, 4)?, Volume { letter, space: None }))
        })
        .collect()
}

fn space(letter: char) -> Option<(u64, u64)> {
    let root = wide(format!(r"{letter}:\"));
    let (mut total, mut free) = (0, 0);
    let ok = unsafe { GetDiskFreeSpaceExW(root.as_ptr(), null_mut(), &mut total, &mut free) };
    (ok != 0).then_some((total, free))
}

/// What a drive did since Windows started: bytes, and time in 100 ns.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Work {
    pub read: u64,
    pub written: u64,
    pub idle: i64,
    pub time: i64,
}

/// The counters Windows keeps for a drive. Reading them does not wake it up.
pub struct Counter(Device);

impl Counter {
    pub fn open(number: u32) -> Option<Counter> {
        Device::open(&format!(r"\\.\PhysicalDrive{number}")).map(Counter)
    }

    pub fn read(&self) -> Option<Work> {
        parse_work(&self.0.control(IOCTL_DISK_PERFORMANCE, &[], size_of::<DISK_PERFORMANCE>())?)
    }

    /// °C now. A drive that sleeps is not asked.
    pub fn temperature(&self) -> Option<i16> {
        if self.0.asleep() {
            return None;
        }
        parse_temperature(&self.0.query(StorageDeviceTemperatureProperty, 512)?).0
    }
}

/// `DISK_PERFORMANCE`
fn parse_work(b: &[u8]) -> Option<Work> {
    Some(Work { read: u64_at(b, 0)?, written: u64_at(b, 8)?, idle: u64_at(b, 32)? as i64, time: u64_at(b, 56)? as i64 })
}

// ---------------------------------------------------------------- asking a drive

struct Device(Handle);

const SECTOR: usize = 512;

impl Device {
    fn open(path: &str) -> Option<Device> {
        let path = wide(path);
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE;
        // Access 0: questions only.
        let h = unsafe { CreateFileW(path.as_ptr(), 0, share, null(), OPEN_EXISTING, 0, null_mut()) };
        (h != INVALID_HANDLE_VALUE).then(|| Device(Handle(h)))
    }

    fn control(&self, code: u32, input: &[u32], size: usize) -> Option<Vec<u8>> {
        let mut out = vec![0u8; size];
        let mut n = 0;
        let ok = unsafe {
            DeviceIoControl(
                self.0.0,
                code,
                input.as_ptr().cast(),
                size_of_val(input) as u32,
                out.as_mut_ptr().cast(),
                size as u32,
                &mut n,
                null_mut(),
            )
        };
        out.truncate(n as usize);
        (ok != 0).then_some(out)
    }

    fn query(&self, property: i32, size: usize) -> Option<Vec<u8>> {
        self.control(IOCTL_STORAGE_QUERY_PROPERTY, &[property as u32, 0, 0], size)
    }

    /// One page in the language of the drive itself (`STORAGE_PROTOCOL_SPECIFIC_DATA`).
    fn page(&self, property: i32, protocol: i32, kind: i32, value: u32, sub: u32) -> Option<Vec<u8>> {
        const HEAD: u32 = 40;
        let ask = [property as u32, 0, protocol as u32, kind as u32, value, sub, HEAD, SECTOR as u32, 0, 0, 0, 0];
        let b = self.control(IOCTL_STORAGE_QUERY_PROPERTY, &ask, 8 + HEAD as usize + SECTOR)?;
        let (from, len) = (8 + u32_at(&b, 24)? as usize, u32_at(&b, 28)? as usize);
        (len >= SECTOR).then(|| b.get(from..from + SECTOR).map(<[u8]>::to_vec))?
    }

    fn asleep(&self) -> bool {
        let mut on = 1;
        unsafe { GetDevicePowerState(self.0.0, &mut on) != 0 && on == 0 }
    }

    fn nvme_health(&self) -> Option<Vec<u8>> {
        // Page 2 of the logs. Some drivers know only one of the two ways.
        [StorageDeviceProtocolSpecificProperty, StorageAdapterProtocolSpecificProperty]
            .into_iter()
            .find_map(|p| self.page(p, ProtocolTypeNvme, NVMeDataTypeLogPage, 2, 0))
    }

    fn ata_health(&self, kind: &mut Kind, model: &str) -> Option<Health> {
        let ata = |what, log, page| self.page(StorageDeviceProtocolSpecificProperty, ProtocolTypeAta, what, log, page);
        let mut stats = Statistics { sector: SECTOR as u64, ..Statistics::default() };
        if let Some(id) = ata(AtaDataTypeIdentify, 0, 0) {
            let word = |n: usize| u16::from_le_bytes([id[2 * n], id[2 * n + 1]]);
            match word(217) {
                1 => *kind = Kind::Ssd,
                0x401..=0xFFFE => *kind = Kind::Hdd,
                _ => {}
            }
            // Bit 14 set and 15 clear: the word means something. Bit 12: long sectors.
            if word(106) >> 12 & 0b1101 == 0b0101 {
                stats.sector = 2 * (u64::from(word(118)) << 16 | u64::from(word(117)));
            }
            // The directory of the logs tells whether the statistics (4) exist.
            let has_logs = word(87) >> 14 == 1 && word(87) >> 5 & 1 != 0;
            let directory = if has_logs { ata(AtaDataTypeLogPage, 0, 0) } else { None };
            if directory.is_some_and(|d| d[8] > 0)
                && let Some(list) = ata(AtaDataTypeLogPage, 4, 0)
            {
                let pages = &list[9..9 + usize::from(list[8]).min(32)];
                let get = |n: u8| if pages.contains(&n) { ata(AtaDataTypeLogPage, 4, u32::from(n)) } else { None };
                (stats.general, stats.ssd) = (get(1), get(7));
            }
        }
        let smart = self.control(IOCTL_STORAGE_PREDICT_FAILURE, &[], 4 + SECTOR);
        parse_ata(*kind, model, smart.as_deref(), &stats)
    }
}

// ---------------------------------------------------------------- reading the answers

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

struct About {
    bus: u32,
    model: String,
    firmware: String,
}

/// `STORAGE_DEVICE_DESCRIPTOR`
fn parse_descriptor(b: &[u8]) -> Option<About> {
    let text = |at: usize| {
        let from = u32_at(b, at).unwrap_or(0) as usize;
        let bytes = if from == 0 { &[] } else { b.get(from..).unwrap_or_default() };
        let n = bytes.iter().position(|&c| c == 0).unwrap_or(bytes.len());
        String::from_utf8_lossy(&bytes[..n]).split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let (vendor, product) = (text(12), text(16));
    // Drives without a vendor field put the first letters of the name there.
    let model = if vendor.is_empty() || product.starts_with(&vendor) { product } else { format!("{vendor} {product}") };
    Some(About { bus: u32_at(b, 28)?, model: model.trim_start_matches("NVMe ").into(), firmware: text(20) })
}

/// `STORAGE_TEMPERATURE_DATA_DESCRIPTOR`: temperature now and the drive's limit.
fn parse_temperature(b: &[u8]) -> (Option<i16>, Option<i16>) {
    let at = |n: usize| {
        let v = i16::from_le_bytes([*b.get(n)?, *b.get(n + 1)?]);
        (1..=150).contains(&v).then_some(v)
    };
    let count = b.get(12).copied().unwrap_or(0);
    let now = if count > 0 { at(26) } else { None };
    (now, at(10).or_else(|| at(28)))
}

/// SMART / health information log of an NVMe drive.
fn parse_nvme(b: &[u8]) -> Option<Health> {
    // 128-bit counters; none of them can really pass 64 bits.
    let long = |at: usize| u64_at(b, at);
    let (warning, spare, least, used) = (*b.first()?, *b.get(3)?, *b.get(4)?, *b.get(5)?);
    let celsius = i64::from(u16::from_le_bytes([b[1], b[2]])) - 273;
    let units = |at| Some(long(at)?.saturating_mul(1000 * SECTOR as u64));
    let mut h = Health {
        life: Some(100u8.saturating_sub(used)),
        written: units(48),
        starts: long(112),
        hours: long(128),
        ..Health::default()
    };
    // A drive that fills the page with zeros keeps no records.
    if b[..200].iter().all(|&v| v == 0) {
        return None;
    }
    let lost = long(160)?;
    for (bad, problem) in [
        (warning & 1 != 0 || spare < least, Problem::SpareLow),
        (warning & 4 != 0, Problem::Degraded),
        (warning & 8 != 0, Problem::ReadOnly),
        (warning & 2 != 0, Problem::Hot),
        (used >= 90, Problem::WornOut),
        (lost > 0, Problem::LostData(lost)),
    ] {
        if bad {
            h.problems.push(problem);
        }
    }
    let mut add = |name, amount, alert| h.records.push(Record { id: None, name, level: None, amount, alert });
    use Amount::*;
    add(("Kritik uyarı", "Critical warning"), Count(warning.into()), warning != 0);
    add(("Sıcaklık", "Temperature"), Celsius(celsius), warning & 2 != 0);
    add(("Yedek hücre", "Available spare"), Percent(spare.into()), spare < least);
    add(("Yedek hücre sınırı", "Spare limit"), Percent(least.into()), false);
    add(("Kullanılan ömür", "Life used"), Percent(used.into()), used >= 90);
    add(("Okunan veri", "Data read"), Bytes(units(32)?), false);
    add(("Yazılan veri", "Data written"), Bytes(units(48)?), false);
    add(("Okuma komutu", "Read commands"), Count(long(64)?), false);
    add(("Yazma komutu", "Write commands"), Count(long(80)?), false);
    add(("Meşgul süre", "Busy time"), Minutes(long(96)?), false);
    add(("Açılış sayısı", "Power cycles"), Count(long(112)?), false);
    add(("Çalışma süresi", "Power-on time"), Hours(long(128)?), false);
    add(("Beklenmedik kapanma", "Unsafe shutdowns"), Count(long(144)?), false);
    add(("Düzeltilemeyen veri hatası", "Unrecovered data errors"), Count(lost), lost > 0);
    add(("Hata kaydı", "Error log entries"), Count(long(176)?), false);
    add(("Uyarı sıcaklığında geçen süre", "Time above warning temperature"), Minutes(u32_at(b, 192)?.into()), false);
    add(("Kritik sıcaklıkta geçen süre", "Time above critical temperature"), Minutes(u32_at(b, 196)?.into()), false);
    Some(h)
}

/// Pages of the standard device statistics of SATA drives.
#[derive(Default)]
struct Statistics {
    sector: u64,
    general: Option<Vec<u8>>,
    ssd: Option<Vec<u8>>,
}

/// One statistic. The two highest bits say that it exists and is valid.
fn statistic(page: &Option<Vec<u8>>, at: usize, bits: u32) -> Option<u64> {
    let q = u64_at(page.as_ref()?, at)?;
    (q >> 62 == 3).then_some(q & ((1 << bits) - 1))
}

struct Attribute {
    id: u8,
    now: u8,
    worst: u8,
    raw: u64,
}

fn attributes(table: &[u8]) -> Vec<Attribute> {
    let rows = table.get(2..362).unwrap_or_default().as_chunks::<12>().0;
    let mut list: Vec<Attribute> = rows
        .iter()
        .filter(|a| a[0] != 0)
        .map(|a| Attribute {
            id: a[0],
            now: a[3],
            worst: a[4],
            raw: u64::from_le_bytes([a[5], a[6], a[7], a[8], a[9], a[10], 0, 0]),
        })
        .collect();
    list.sort_by_key(|a| a.id);
    list.dedup_by_key(|a| a.id);
    list
}

/// `smart` is `STORAGE_PREDICT_FAILURE`: the drive's own verdict and its table.
fn parse_ata(kind: Kind, model: &str, smart: Option<&[u8]>, stats: &Statistics) -> Option<Health> {
    let list = attributes(smart.and_then(|s| s.get(4..)).unwrap_or_default());
    let find = |id: u8| list.iter().find(|a| a.id == id);
    let low = |id: u8| find(id).map(|a| a.raw & 0xFFFF_FFFF);
    if list.is_empty() && stats.general.is_none() && stats.ssd.is_none() {
        return None;
    }
    let sectors = |at| Some(statistic(&stats.general, at, 48)?.saturating_mul(stats.sector));
    let ssd = kind == Kind::Ssd;
    let life = statistic(&stats.ssd, 8, 8).map(|used| 100u8.saturating_sub(used as u8));
    let mut h = Health {
        life: life.or_else(|| if ssd { life_by_maker(model, &list) } else { None }),
        written: sectors(24),
        hours: statistic(&stats.general, 16, 32).or_else(|| low(9)),
        starts: statistic(&stats.general, 8, 32).or_else(|| low(12)),
        ..Health::default()
    };
    if smart.and_then(|s| u32_at(s, 0)).is_some_and(|v| v != 0) {
        h.problems.push(Problem::Failing);
    }
    if h.life.is_some_and(|l| l <= 10) {
        h.problems.push(Problem::WornOut);
    }
    // On hard disks these count damaged places. SSDs use the same numbers for
    // other things, so there they prove nothing.
    let damaged = |id: u8| !ssd && matches!(id, 5 | 197 | 198);
    let bad = [5, 197, 198].into_iter().filter(|&id| damaged(id)).filter_map(low).max().unwrap_or(0);
    if bad > 0 && bad != 0xFFFF_FFFF {
        h.problems.push(Problem::BadSectors(bad));
    }
    h.records = list
        .iter()
        .map(|a| Record {
            id: Some(a.id),
            name: attribute_name(a.id, ssd),
            level: Some((a.now, a.worst)),
            amount: match a.id {
                190 | 194 => Amount::Celsius((a.raw as u8 as i8).into()),
                _ if a.raw >> 32 != 0 => Amount::Packed(a.raw),
                9 => Amount::Hours(a.raw),
                _ => Amount::Count(a.raw),
            },
            alert: damaged(a.id) && a.raw & 0xFFFF_FFFF > 0,
        })
        .collect();
    Some(h)
}

/// Older SSDs without the standard statistics: attributes whose meaning the
/// maker has published. The normalized value counts down from 100.
fn life_by_maker(model: &str, list: &[Attribute]) -> Option<u8> {
    let model = model.to_ascii_uppercase();
    let begins = |names: &[&str]| names.iter().any(|n| model.starts_with(n));
    let id = if begins(&["SAMSUNG"]) {
        177
    } else if begins(&["CRUCIAL", "CT", "MICRON", "MTFD"]) {
        202
    } else if begins(&["INTEL"]) {
        233
    } else if begins(&["KINGSTON"]) {
        231
    } else {
        return None;
    };
    list.iter().find(|a| a.id == id).map(|a| a.now).filter(|v| (1..=100).contains(v))
}

fn attribute_name(id: u8, ssd: bool) -> Name {
    match id {
        1 => ("Okuma hata oranı", "Read error rate"),
        2 => ("Aktarım başarımı", "Throughput performance"),
        3 if !ssd => ("Dönmeye başlama süresi", "Spin-up time"),
        4 => ("Başlatma ve durdurma", "Start/stop count"),
        5 => ("Yeri değiştirilen sektör", "Reallocated sectors"),
        7 if !ssd => ("Kafa arama hata oranı", "Seek error rate"),
        8 if !ssd => ("Kafa arama başarımı", "Seek performance"),
        9 => ("Çalışma süresi", "Power-on time"),
        10 if !ssd => ("Yeniden döndürme denemesi", "Spin retry count"),
        11 if !ssd => ("Yeniden ayar denemesi", "Calibration retries"),
        12 => ("Açılış sayısı", "Power cycles"),
        170 if ssd => ("Yedek blok", "Reserve blocks"),
        171 if ssd => ("Yazma hatası", "Program failures"),
        172 if ssd => ("Silme hatası", "Erase failures"),
        173 if ssd => ("Hücre silme sayısı", "Cell erase count"),
        174 if ssd => ("Beklenmedik kapanma", "Unexpected power loss"),
        177 if ssd => ("Hücre aşınması", "Wear leveling"),
        183 => ("SATA hız düşüşü", "SATA downshifts"),
        184 => ("Uçtan uca hata", "End-to-end errors"),
        187 => ("Düzeltilemeyen hata", "Uncorrectable errors"),
        188 => ("Komut zaman aşımı", "Command timeouts"),
        189 if !ssd => ("Yüksek kafa uçuşu", "High fly writes"),
        190 | 194 => ("Sıcaklık", "Temperature"),
        191 if !ssd => ("Sarsıntı", "Shock events"),
        192 if !ssd => ("Ani kapanmada kafa çekilmesi", "Power-off head parks"),
        193 if !ssd => ("Kafa park sayısı", "Head park cycles"),
        196 => ("Sektör değiştirme olayı", "Reallocation events"),
        197 => ("Bekleyen bozuk sektör", "Pending bad sectors"),
        198 => ("Okunamayan sektör", "Unreadable sectors"),
        199 => ("Kablo ve bağlantı hatası", "Cable (CRC) errors"),
        200 if !ssd => ("Yazma hata oranı", "Write error rate"),
        231 if ssd => ("Kalan ömür", "Life left"),
        232 if ssd => ("Yedek alan", "Available spare"),
        241 => ("Toplam yazılan", "Total written"),
        242 => ("Toplam okunan", "Total read"),
        _ => ("Üreticiye özel", "Vendor specific"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The drives of this computer: `cargo test -- --ignored --nocapture drives_here`
    #[test]
    #[ignore = "depends on the computer"]
    fn drives_here() {
        let t = std::time::Instant::now();
        let list = all();
        println!("{} drives in {:.1} ms", list.len(), t.elapsed().as_secs_f64() * 1000.0);
        for d in list {
            println!("{d:#?}");
        }
    }

    /// Values of a real drive.
    fn nvme() -> Vec<u8> {
        let mut b = vec![0u8; SECTOR];
        b[1..6].copy_from_slice(&[0x3C, 0x01, 100, 10, 0]);
        for (at, v) in [(32, 20_202_687u64), (48, 9_047_138), (64, 114_646_503), (80, 64_147_792), (96, 2171)] {
            b[at..at + 8].copy_from_slice(&v.to_le_bytes());
        }
        for (at, v) in [(112, 33u64), (128, 269), (144, 3), (160, 0), (176, 0)] {
            b[at..at + 8].copy_from_slice(&v.to_le_bytes());
        }
        b
    }

    #[test]
    fn nvme_log_is_read() {
        let h = parse_nvme(&nvme()).unwrap();
        assert_eq!((h.verdict(), h.life, h.hours, h.starts), (Verdict::Good, Some(100), Some(269), Some(33)));
        assert_eq!(h.written, Some(9_047_138 * 512_000));
        assert_eq!(h.records[1].amount, Amount::Celsius(43));
        assert!(h.records.iter().all(|r| !r.alert));
        assert!(parse_nvme(&[0; SECTOR]).is_none() && parse_nvme(&[]).is_none());
    }

    #[test]
    fn nvme_problems_are_found() {
        let with = |at: usize, v: u8| {
            let mut b = nvme();
            b[at] = v;
            let h = parse_nvme(&b).unwrap();
            (h.verdict(), h.problems)
        };
        assert_eq!(with(0, 1), (Verdict::Bad, vec![Problem::SpareLow]));
        assert_eq!(with(3, 9), (Verdict::Bad, vec![Problem::SpareLow]));
        assert_eq!(with(0, 4), (Verdict::Bad, vec![Problem::Degraded]));
        assert_eq!(with(0, 8), (Verdict::Bad, vec![Problem::ReadOnly]));
        assert_eq!(with(0, 2), (Verdict::Caution, vec![Problem::Hot]));
        assert_eq!(with(5, 89), (Verdict::Good, vec![]));
        assert_eq!(with(5, 90), (Verdict::Caution, vec![Problem::WornOut]));
        assert_eq!(with(160, 2), (Verdict::Caution, vec![Problem::LostData(2)]));
        // Drives count on above 100 %.
        let mut b = nvme();
        b[5] = 130;
        assert_eq!(parse_nvme(&b).unwrap().life, Some(0));
    }

    fn smart(failing: bool, rows: &[(u8, u8, u64)]) -> Vec<u8> {
        let mut b = vec![0u8; 4 + SECTOR];
        b[0] = failing.into();
        for (i, &(id, now, raw)) in rows.iter().enumerate() {
            let at = 6 + 12 * i;
            b[at] = id;
            b[at + 3] = now;
            b[at + 4] = now;
            b[at + 5..at + 11].copy_from_slice(&raw.to_le_bytes()[..6]);
        }
        b
    }

    fn page(values: &[(usize, u64)]) -> Option<Vec<u8>> {
        let mut b = vec![0u8; SECTOR];
        for &(at, v) in values {
            b[at..at + 8].copy_from_slice(&v.to_le_bytes());
        }
        Some(b)
    }

    #[test]
    fn standard_statistics_of_a_real_sata_drive() {
        let stats = Statistics {
            sector: 512,
            general: page(&[
                (8, 0xC000_0000_0000_08E5),
                (16, 0xC000_0000_0000_14CD),
                (24, 0xC000_0009_301C_6009),
                (40, 0xC000_0011_F92B_9B22),
            ]),
            ssd: page(&[(8, 0xE000_0000_0000_0007)]),
        };
        let table = smart(false, &[(5, 100, 0), (9, 100, 5325), (194, 60, 0x3C_000F_0028), (241, 100, 18816)]);
        let h = parse_ata(Kind::Ssd, "WDC WDS480G2G0A-00JH30", Some(&table), &stats).unwrap();
        assert_eq!((h.verdict(), h.life, h.hours, h.starts), (Verdict::Good, Some(93), Some(5325), Some(2277)));
        // The drive's own attribute says 18816 GiB.
        assert_eq!(h.written.unwrap() >> 30, 18816);
        assert_eq!(h.records[2].amount, Amount::Celsius(40));
        assert_eq!(h.records.len(), 4);
        // Without the statistics nothing is guessed for this maker.
        let h = parse_ata(Kind::Ssd, "WDC WDS480G2G0A-00JH30", Some(&table), &Statistics::default()).unwrap();
        assert_eq!((h.life, h.written, h.hours), (None, None, Some(5325)));
    }

    #[test]
    fn statistics_that_are_not_valid_are_ignored() {
        let p = page(&[(8, 0x8000_0000_0000_0007), (16, 7), (24, 0xC0FF_FFFF_FFFF_FFFF)]);
        assert_eq!((statistic(&p, 8, 8), statistic(&p, 16, 8)), (None, None));
        assert_eq!(statistic(&p, 24, 48), Some(0xFFFF_FFFF_FFFF));
        assert_eq!((statistic(&p, 508, 8), statistic(&None, 8, 8)), (None, None));
    }

    #[test]
    fn hard_disk_problems_are_found() {
        let none = Statistics::default();
        let run = |kind, table: &[u8]| parse_ata(kind, "ST4000DM004-2CV104", Some(table), &none).unwrap().problems;
        assert_eq!(run(Kind::Hdd, &smart(false, &[(5, 100, 0), (197, 100, 0)])), []);
        assert_eq!(run(Kind::Hdd, &smart(false, &[(5, 100, 8), (197, 100, 24)])), [Problem::BadSectors(24)]);
        assert_eq!(run(Kind::Hdd, &smart(true, &[(5, 1, 0)])), [Problem::Failing]);
        assert_eq!(run(Kind::Ssd, &smart(false, &[(5, 100, 8)])), [], "means something else on SSDs");
        assert!(parse_ata(Kind::Hdd, "", None, &none).is_none());
        assert!(parse_ata(Kind::Hdd, "", Some(&[]), &none).is_none());
    }

    #[test]
    fn life_of_older_ssds_by_maker() {
        let life = |model: &str| {
            let table = smart(false, &[(177, 91, 80), (202, 92, 8), (231, 93, 7), (233, 94, 6)]);
            parse_ata(Kind::Ssd, model, Some(&table), &Statistics::default()).unwrap().life
        };
        assert_eq!(life("Samsung SSD 850 EVO 250GB"), Some(91));
        assert_eq!(life("CT500MX500SSD1"), Some(92));
        assert_eq!(life("KINGSTON SA400S37480G"), Some(93));
        assert_eq!(life("INTEL SSDSC2BW240A4"), Some(94));
        assert_eq!(life("Some other SSD"), None);
    }

    #[test]
    fn descriptor_and_temperature_are_read() {
        let mut b = vec![0u8; 120];
        for (at, v) in [(12, 0u32), (16, 40), (20, 80), (28, 17)] {
            b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        b[40..64].copy_from_slice(b"NVMe Lexar SSD NM990 1TB");
        b[80..88].copy_from_slice(b"GTd2aeeb");
        let a = parse_descriptor(&b).unwrap();
        assert_eq!((a.bus, a.model.as_str(), a.firmware.as_str()), (17, "Lexar SSD NM990 1TB", "GTd2aeeb"));
        assert!(parse_descriptor(&b[..20]).is_none());

        let real = [
            0x28, 0, 0, 0, 0x28, 0, 0, 0, 0, 0x80, 0x5F, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x28, 0, 0x5F, 0,
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        assert_eq!(parse_temperature(&real), (Some(40), Some(95)));
        assert_eq!(parse_temperature(&[]), (None, None));
    }
}
