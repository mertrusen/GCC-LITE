//! How busy the parts of the computer are: processor, graphics card, memory, a
//! drive and the network. Nothing here needs administrator rights or a driver.

use std::ffi::{CStr, c_void};
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::ptr::null_mut;
use std::sync::Mutex;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use windows_sys::Wdk::Graphics::Direct3D::{
    D3DKMT_ADAPTER_PERFDATA, D3DKMT_ADAPTERADDRESS, D3DKMT_ADAPTERINFO, D3DKMT_ADAPTERREGISTRYINFO,
    D3DKMT_CLOSEADAPTER, D3DKMT_ENUMADAPTERS2, D3DKMT_NODE_PERFDATA, D3DKMT_QUERYADAPTERINFO, D3DKMT_QUERYSTATISTICS,
    D3DKMT_QUERYSTATISTICS_ADAPTER, D3DKMT_QUERYSTATISTICS_NODE, D3DKMT_QUERYSTATISTICS_SEGMENT,
    D3DKMT_SEGMENTSIZEINFO, D3DKMTCloseAdapter, D3DKMTEnumAdapters2, D3DKMTQueryAdapterInfo, D3DKMTQueryStatistics,
    KMTQAITYPE_ADAPTERADDRESS, KMTQAITYPE_ADAPTERPERFDATA, KMTQAITYPE_ADAPTERREGISTRYINFO, KMTQAITYPE_ADAPTERTYPE,
    KMTQAITYPE_GETSEGMENTSIZE, KMTQAITYPE_NODEPERFDATA, KMTQUERYADAPTERINFOTYPE,
};
use windows_sys::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessorPerformanceInformation};
use windows_sys::Win32::Foundation::{HANDLE, LUID};
use windows_sys::Win32::NetworkManagement::IpHelper::{MIB_IF_ROW2, MIB_IF_TABLE2};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows_sys::Win32::System::Performance::{
    PerfAddCounters, PerfCloseQueryHandle, PerfOpenQueryHandle, PerfQueryCounterData,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
use windows_sys::core::w;

use crate::disk::{Counter, Work};
use crate::dll::iphlpapi;
use crate::memory::{self, Usage};
use crate::win::{self, from_wide};

/// What one measurement found. Shares are percents, traffic is bytes per second.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Load {
    /// What was asked for
    pub choice: Choice,
    pub cpu: Option<f32>,
    /// Every logical processor
    pub cores: Vec<f32>,
    /// MHz, of the cores that are at work
    pub clock: Option<f32>,
    /// What the processor draws, W
    pub watts: Option<f32>,
    pub memory: Usage,
    /// How many graphics cards there are, and what the chosen one does
    pub cards: usize,
    pub gpu: Option<Graphics>,
    pub disk: Option<Traffic>,
    pub disk_temp: Option<i16>,
    /// Received and sent
    pub net: Option<(f32, f32)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Graphics {
    pub name: String,
    /// The engine with the most work counts, as in the Task Manager
    pub busy: Option<f32>,
    pub temp: Option<f32>,
    /// Memory of the card: in use and all of it
    pub memory: (u64, u64),
    /// Memory of the computer the card uses
    pub shared: u64,
    pub clock: Option<f32>,
    /// Share of the highest power the card allows itself
    pub power: Option<f32>,
    pub watts: Option<f32>,
    pub rpm: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Traffic {
    pub busy: f32,
    pub read: f32,
    pub written: f32,
}

/// What to look at where there can be several.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    /// Place in the list of cards, the largest first
    pub card: usize,
    pub drive: Option<u32>,
    /// The drive tells its temperature
    pub warm: bool,
}

/// Compares every reading with the one before.
struct Meter {
    choice: Choice,
    cpu: Vec<[i64; 3]>,
    clock: Option<Clock>,
    energy: Option<Energy>,
    cards: Vec<Gpu>,
    drive: Option<Drive>,
    net: Option<(u64, u64)>,
    at: Instant,
}

struct Drive {
    counter: Counter,
    before: Work,
    temp: Option<i16>,
    turn: u32,
}

impl Meter {
    fn open(choice: Choice) -> Meter {
        let (cpu, net) = (processor_times(), network_bytes());
        let mut m = Meter {
            choice,
            cpu,
            clock: Clock::open(),
            energy: Energy::open(),
            cards: Gpu::all(),
            drive: None,
            net,
            at: Instant::now(),
        };
        m.choose(choice);
        // The clock is a mean since the last reading too.
        m.clock.as_mut().and_then(Clock::read);
        m.energy.as_mut().and_then(Energy::read);
        m
    }

    fn choose(&mut self, choice: Choice) {
        self.choice = choice;
        self.drive = choice.drive.and_then(|n| {
            let counter = Counter::open(n)?;
            let before = counter.read()?;
            Some(Drive { counter, before, temp: None, turn: 0 })
        });
        if let Some(card) = self.cards.get_mut(choice.card) {
            card.start();
        }
    }

    fn read(&mut self) -> Load {
        let seconds = self.at.elapsed().as_secs_f64().max(1e-3);
        self.at = Instant::now();
        let clock = self.clock.as_mut().and_then(Clock::read);
        let watts = self.energy.as_mut().and_then(Energy::read);
        let mut load = Load { choice: self.choice, clock, watts, memory: memory::usage(), ..Load::default() };

        let now = processor_times();
        (load.cpu, load.cores) = processor_load(&self.cpu, &now);
        self.cpu = now;

        // After an update of its driver a card has to be looked for again.
        if self.cards.iter().any(|g| !g.alive()) {
            self.cards = Gpu::all();
        }
        load.cards = self.cards.len();
        load.gpu = self.cards.get_mut(self.choice.card).map(Gpu::read);

        if let Some(d) = &mut self.drive
            && let Some(now) = d.counter.read()
        {
            load.disk = Some(traffic(&d.before, &now, seconds));
            d.before = now;
            // Changes slowly, and the drive itself has to answer.
            if self.choice.warm && d.turn.is_multiple_of(4) {
                d.temp = d.counter.temperature();
            }
            d.turn += 1;
            load.disk_temp = d.temp;
        }

        let now = network_bytes();
        load.net = self.net.zip(now).map(|(a, b)| {
            // An adapter that disappears takes its counters with it.
            let rate = |a: u64, b: u64| (b.saturating_sub(a) as f64 / seconds) as f32;
            (rate(a.0, b.0), rate(a.1, b.1))
        });
        self.net = now;
        load
    }
}

/// What to measure, and how often in ms
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Order {
    pub choice: Choice,
    pub every: u32,
}

/// Measures again and again on a thread of its own, until it is dropped.
pub struct Watch(Sender<Order>);

impl Watch {
    /// The first values come soon, so that nobody looks at an empty page.
    const FIRST: Duration = Duration::from_millis(250);

    pub fn start(mut order: Order, each: impl Fn(Load) + Send + 'static) -> Option<Watch> {
        let (tx, rx) = channel::<Order>();
        let run = move || {
            let mut meter = Meter::open(order.choice);
            let mut wait = Watch::FIRST;
            loop {
                match rx.recv_timeout(wait) {
                    Ok(new) => {
                        if order.choice != new.choice {
                            meter.choose(new.choice);
                        }
                        order = new;
                        wait = Watch::FIRST;
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        each(meter.read());
                        wait = Duration::from_millis(u64::from(order.every));
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        };
        std::thread::Builder::new().name("system".into()).stack_size(256 * 1024).spawn(run).ok()?;
        Some(Watch(tx))
    }

    pub fn change(&self, order: Order) {
        let _ = self.0.send(order);
    }
}

fn share(part: f64, whole: f64) -> f32 {
    if whole > 0.0 { (part * 100.0 / whole).clamp(0.0, 100.0) as f32 } else { 0.0 }
}

// ---------------------------------------------------------------- processor

/// `SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION`: idle, kernel (with idle) and user
/// time come first.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Times {
    first: [i64; 3],
    rest: [i64; 3],
}

fn processor_times() -> Vec<[i64; 3]> {
    let mut b = [Times::default(); 64];
    let mut n = 0;
    let size = size_of_val(&b) as u32;
    let class = SystemProcessorPerformanceInformation;
    if unsafe { NtQuerySystemInformation(class, b.as_mut_ptr().cast(), size, &mut n) } < 0 {
        return Vec::new();
    }
    b.iter().take(n as usize / size_of::<Times>()).map(|t| t.first).collect()
}

fn processor_load(before: &[[i64; 3]], now: &[[i64; 3]]) -> (Option<f32>, Vec<f32>) {
    if before.is_empty() || before.len() != now.len() {
        return (None, Vec::new());
    }
    let (mut busy_all, mut time_all) = (0.0, 0.0);
    let cores = before
        .iter()
        .zip(now)
        .map(|(a, b)| {
            let d = |i: usize| (b[i] - a[i]).max(0) as f64;
            let time = d(1) + d(2);
            let busy = (time - d(0)).max(0.0);
            (busy_all, time_all) = (busy_all + busy, time_all + time);
            share(busy, time)
        })
        .collect();
    ((time_all > 0.0).then(|| share(busy_all, time_all)), cores)
}

/// Counters the kernel keeps for the performance monitor. Asked directly: its
/// library takes a quarter of a second and five megabytes for the same numbers.
struct Counters<const N: usize>(HANDLE);

impl<const N: usize> Counters<N> {
    fn open(set: [u8; 16], ids: [u32; N], instance: &str) -> Option<Self> {
        let mut query = null_mut();
        if unsafe { PerfOpenQueryHandle(std::ptr::null(), &mut query) } != 0 {
            return None;
        }
        let counters = Counters(query);
        let mut instance: Vec<u8> = instance.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        instance.resize(instance.len().next_multiple_of(8), 0);
        let mut ask = Vec::<u8>::new();
        for id in ids {
            ask.extend(set);
            // Status, length, counter, any instance number, index, reserved
            for v in [0, 40 + instance.len() as u32, id, u32::MAX, 0, 0] {
                ask.extend(v.to_le_bytes());
            }
            ask.extend(&instance);
        }
        let ok = unsafe { PerfAddCounters(query, ask.as_mut_ptr().cast(), ask.len() as u32) } == 0;
        ok.then_some(counters)
    }

    fn read(&self) -> Option<[Option<u64>; N]> {
        // Aligned like the header it starts with
        let mut b = [0u64; 128];
        let mut n = 0;
        let size = size_of_val(&b) as u32;
        if unsafe { PerfQueryCounterData(self.0, b.as_mut_ptr().cast(), size, &mut n) } != 0 {
            return None;
        }
        let bytes: Vec<u8> = b.iter().flat_map(|v| v.to_le_bytes()).take(n as usize).collect();
        Some(counters(&bytes))
    }
}

impl<const N: usize> Drop for Counters<N> {
    fn drop(&mut self) {
        unsafe { PerfCloseQueryHandle(self.0) };
    }
}

/// `PERF_DATA_HEADER`, then a header and a value for each counter.
fn counters<const N: usize>(b: &[u8]) -> [Option<u64>; N] {
    let long = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?));
    let mut at = 48;
    std::array::from_fn(|_| {
        let (status, size) = (long(at)?, long(at + 8)? as usize);
        let (len, data) = (long(at + 16)? as usize, at + 24);
        at += size.max(16);
        let mut v = [0; 8];
        v.get_mut(..len)?.copy_from_slice(b.get(data..data + len)?);
        (status == 0 && len > 0).then_some(u64::from_le_bytes(v))
    })
}

/// Clock of the processor
struct Clock {
    counters: Counters<5>,
    before: Option<[Option<u64>; 5]>,
}

impl Clock {
    /// The counter set "Processor Information"
    const SET: [u8; 16] =
        [0x1A, 0x72, 0xFC, 0xB4, 0x78, 0x03, 0x6F, 0x47, 0x89, 0xBA, 0xA5, 0xA7, 0x9F, 0x81, 0x0B, 0x36];
    /// Nominal clock; share of it in use with its base; clock in use with its base
    const IDS: [u32; 5] = [17, 24, 25, 33, 34];

    fn open() -> Option<Clock> {
        Some(Clock { counters: Counters::open(Clock::SET, Clock::IDS, "_Total")?, before: None })
    }

    fn read(&mut self) -> Option<f32> {
        let now = self.counters.read()?;
        let before = self.before.replace(now)?;
        clock_between(&before, &now)
    }
}

/// Energy the processor has used, as it counts it itself. Windows 11 passes that on.
struct Energy {
    counters: Counters<2>,
    before: Option<[Option<u64>; 2]>,
}

impl Energy {
    /// The counter set "Energy Meter"
    const SET: [u8; 16] =
        [0x0D, 0xF2, 0xEB, 0x06, 0xFB, 0x17, 0x38, 0x43, 0xA0, 0x8D, 0x7A, 0x99, 0xF1, 0x7C, 0xA6, 0x78];
    /// Time in ms and energy in 10⁻¹² Wh
    const IDS: [u32; 2] = [1, 2];

    fn open() -> Option<Energy> {
        Some(Energy { counters: Counters::open(Energy::SET, Energy::IDS, "RAPL_Package0_PKG")?, before: None })
    }

    fn read(&mut self) -> Option<f32> {
        let now = self.counters.read()?;
        let before = self.before.replace(now)?;
        watts_between(&before, &now)
    }
}

fn watts_between(a: &[Option<u64>; 2], b: &[Option<u64>; 2]) -> Option<f32> {
    let ms = b[0]?.checked_sub(a[0]?).filter(|&ms| ms > 0)?;
    let used = b[1]?.checked_sub(a[1]?)?;
    let watts = used as f64 * 3.6e-6 / ms as f64;
    (0.1..2000.0).contains(&watts).then_some(watts as f32)
}

fn clock_between(a: &[Option<u64>; 5], b: &[Option<u64>; 5]) -> Option<f32> {
    // The bases have 32 bits and start over.
    let mean = |sum: usize, base: usize| {
        let n = (b[base]? as u32).wrapping_sub(a[base]? as u32);
        (n > 0).then(|| b[sum].zip(a[sum]).map(|(b, a)| b.wrapping_sub(a) as f64 / f64::from(n)))?
    };
    let mhz = mean(3, 4).or_else(|| Some(mean(1, 2)? * b[0]? as f64 / 100.0))?;
    (100.0..20_000.0).contains(&mhz).then_some(mhz as f32)
}

// ---------------------------------------------------------------- graphics card

struct Gpu {
    handle: u32,
    luid: LUID,
    name: String,
    total: u64,
    nodes: u32,
    segments: u32,
    /// Working time of every engine until then, 100 ns
    ran: Vec<i64>,
    at: Instant,
    /// The highest power it allows itself, W
    limit: Option<u32>,
    turn: u32,
}

impl Drop for Gpu {
    fn drop(&mut self) {
        unsafe { D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: self.handle }) };
    }
}

impl Gpu {
    /// Every real graphics card, the one with the most memory first.
    fn all() -> Vec<Gpu> {
        let mut ask = D3DKMT_ENUMADAPTERS2 { NumAdapters: 0, pAdapters: null_mut() };
        if unsafe { D3DKMTEnumAdapters2(&mut ask) } < 0 || ask.NumAdapters == 0 {
            return Vec::new();
        }
        let empty: D3DKMT_ADAPTERINFO = unsafe { std::mem::zeroed() };
        let mut list = vec![empty; ask.NumAdapters as usize + 4];
        ask = D3DKMT_ENUMADAPTERS2 { NumAdapters: list.len() as u32, pAdapters: list.as_mut_ptr() };
        if unsafe { D3DKMTEnumAdapters2(&mut ask) } < 0 {
            return Vec::new();
        }
        list.truncate(ask.NumAdapters as usize);
        let mut all: Vec<Gpu> = list
            .iter()
            .map(|a| Gpu {
                handle: a.hAdapter,
                luid: a.AdapterLuid,
                name: String::new(),
                total: 0,
                nodes: 0,
                segments: 0,
                ran: Vec::new(),
                at: Instant::now(),
                limit: None,
                turn: 0,
            })
            .collect();
        all.retain_mut(|g| g.describe().is_some());
        all.sort_by_key(|g| std::cmp::Reverse(g.total));
        all
    }

    fn describe(&mut self) -> Option<()> {
        let kind: u32 = self.info(KMTQAITYPE_ADAPTERTYPE)?;
        // Bit 0: it can draw; bit 2: a program pretends to be a card
        if kind & 0b101 != 1 {
            return None;
        }
        let about: D3DKMT_ADAPTERREGISTRYINFO = self.info(KMTQAITYPE_ADAPTERREGISTRYINFO)?;
        let size: D3DKMT_SEGMENTSIZEINFO = self.info(KMTQAITYPE_GETSEGMENTSIZE)?;
        self.name = short_name(&from_wide(&about.AdapterString));
        self.total = size.DedicatedVideoMemorySize;
        let stats = self.statistics(D3DKMT_QUERYSTATISTICS_ADAPTER, 0)?;
        let a = unsafe { stats.QueryResult.AdapterInformation };
        (self.nodes, self.segments) = (a.NodeCount.min(64), a.NbSegments.min(32));
        Some(())
    }

    fn alive(&self) -> bool {
        self.info::<u32>(KMTQAITYPE_ADAPTERTYPE).is_some()
    }

    /// `T` is one of the plain structures of Windows that belongs to `kind`.
    fn info<T: Copy>(&self, kind: KMTQUERYADAPTERINFOTYPE) -> Option<T> {
        let mut out: T = unsafe { std::mem::zeroed() };
        let mut ask = D3DKMT_QUERYADAPTERINFO {
            hAdapter: self.handle,
            Type: kind,
            pPrivateDriverData: (&raw mut out).cast(),
            PrivateDriverDataSize: size_of::<T>() as u32,
        };
        (unsafe { D3DKMTQueryAdapterInfo(&mut ask) } >= 0).then_some(out)
    }

    fn statistics(&self, kind: i32, n: u32) -> Option<D3DKMT_QUERYSTATISTICS> {
        let mut ask: D3DKMT_QUERYSTATISTICS = unsafe { std::mem::zeroed() };
        ask.Type = kind;
        ask.AdapterLuid = self.luid;
        // An engine and a part of the memory are asked for by the same number.
        ask.Anonymous.QueryNode.NodeId = n;
        (unsafe { D3DKMTQueryStatistics(&raw mut ask) } >= 0).then_some(ask)
    }

    fn running(&self) -> Vec<i64> {
        let one = |n| {
            let s = self.statistics(D3DKMT_QUERYSTATISTICS_NODE, n)?;
            Some(unsafe { s.QueryResult.NodeInformation }.GlobalInformation.RunningTime)
        };
        (0..self.nodes).map(|n| one(n).unwrap_or(0)).collect()
    }

    /// Bytes in use: memory of the card, and of the computer
    fn used(&self) -> (u64, u64) {
        let all = (0..self.segments).filter_map(|n| self.statistics(D3DKMT_QUERYSTATISTICS_SEGMENT, n));
        all.fold((0, 0), |(own, shared), s| {
            let s = unsafe { s.QueryResult.SegmentInformation };
            if s.Aperture == 0 { (own + s.BytesResident, shared) } else { (own, shared + s.BytesResident) }
        })
    }

    fn start(&mut self) {
        (self.ran, self.at) = (self.running(), Instant::now());
    }

    fn read(&mut self) -> Graphics {
        let (before, since) = (std::mem::take(&mut self.ran), self.at);
        self.start();
        let time = (self.at - since).as_secs_f64() * 1e7;
        let busiest = self.ran.iter().zip(&before).map(|(b, a)| (b - a).max(0)).max();
        let data: Option<D3DKMT_ADAPTER_PERFDATA> = self.info(KMTQAITYPE_ADAPTERPERFDATA);
        let node: Option<D3DKMT_NODE_PERFDATA> = self.info(KMTQAITYPE_NODEPERFDATA);
        // Not at the start: the first values should come soon.
        self.turn = self.turn.saturating_add(1);
        if self.turn == 2 && self.name.starts_with("NVIDIA") {
            let address: Option<D3DKMT_ADAPTERADDRESS> = self.info(KMTQAITYPE_ADAPTERADDRESS);
            self.limit = address.and_then(|a| ask_limit(a.BusNumber));
        }
        // Drivers leave what they do not know at zero.
        let tenth = |v: u32| (v > 0).then_some(v as f32 / 10.0);
        let (own, shared) = self.used();
        let power = data.and_then(|d| tenth(d.Power));
        Graphics {
            name: self.name.clone(),
            busy: busiest.map(|b| share(b as f64, time)),
            temp: data.and_then(|d| tenth(d.Temperature)).filter(|t| *t < 150.0),
            memory: (own.min(self.total), self.total),
            shared,
            clock: node.map(|n| n.Frequency as f32 / 1e6).filter(|&f| f > 0.0),
            power,
            watts: power.zip(self.limit).map(|(share, limit)| share * limit as f32 / 100.0),
            rpm: data.map(|d| d.FanRPM).filter(|&r| r > 0),
        }
    }
}

/// Limits that were already asked for, by the place of the card
static LIMITS: Mutex<Vec<(u32, Option<u32>)>> = Mutex::new(Vec::new());

/// Windows only tells how much of the highest power a card draws. The library that
/// knows the watts keeps 22 MB even after it is closed, so a second copy of the
/// program asks it once and ends.
fn ask_limit(bus: u32) -> Option<u32> {
    let mut known = LIMITS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(l) = known.iter().find(|l| l.0 == bus) {
        return l.1;
    }
    let ask = || {
        let mut child = Command::new(win::exe_path())
            .arg(format!("{CARD_LIMIT}{bus}"))
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .ok()?;
        for _ in 0..60 {
            std::thread::sleep(Duration::from_millis(50));
            if let Some(end) = child.try_wait().ok()? {
                return end.code().and_then(|w| u32::try_from(w).ok()).filter(|w| (10..2000).contains(w));
            }
        }
        let _ = child.kill();
        None
    };
    // The tests are another program.
    let limit = if cfg!(test) { None } else { ask() };
    known.push((bus, limit));
    limit
}

/// Argument of that second copy, followed by the bus the card is on
pub const CARD_LIMIT: &str = "--card-limit=";

/// The highest power of an NVIDIA card in W, 0 if it cannot be told.
pub fn card_limit(bus: u32) -> u32 {
    type Init = unsafe extern "C" fn() -> i32;
    type Find = unsafe extern "C" fn(*const u8, *mut *mut c_void) -> i32;
    type Limit = unsafe extern "C" fn(*mut c_void, *mut u32) -> i32;
    let place = format!("00000000:{bus:02X}:00.0\0");
    let (mut card, mut milliwatts) = (null_mut(), 0);
    unsafe {
        let library = LoadLibraryExW(w!("nvml.dll"), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if library.is_null() {
            return 0;
        }
        let get = |name: &'static CStr| GetProcAddress(library, name.as_ptr().cast());
        let all = (
            get(c"nvmlInit_v2"),
            get(c"nvmlDeviceGetHandleByPciBusId_v2"),
            get(c"nvmlDeviceGetPowerManagementDefaultLimit"),
        );
        let (Some(init), Some(find), Some(limit)) = all else { return 0 };
        let init = std::mem::transmute::<unsafe extern "system" fn() -> isize, Init>(init);
        let find = std::mem::transmute::<unsafe extern "system" fn() -> isize, Find>(find);
        let limit = std::mem::transmute::<unsafe extern "system" fn() -> isize, Limit>(limit);
        let ok = init() == 0 && find(place.as_ptr(), &mut card) == 0 && limit(card, &mut milliwatts) == 0;
        if ok { milliwatts / 1000 } else { 0 }
    }
}

/// `AMD Radeon(TM) Graphics` → `AMD Radeon Graphics`
fn short_name(s: &str) -> String {
    s.replace("(TM)", "").replace("(R)", "").split_whitespace().collect::<Vec<_>>().join(" ")
}

// ---------------------------------------------------------------- drive and network

fn traffic(a: &Work, b: &Work, seconds: f64) -> Traffic {
    let (idle, time) = ((b.idle - a.idle).max(0) as f64, (b.time - a.time) as f64);
    let rate = |a: u64, b: u64| (b.saturating_sub(a) as f64 / seconds) as f32;
    let busy = if time > 0.0 { 100.0 - share(idle, time) } else { 0.0 };
    Traffic { busy, read: rate(a.read, b.read), written: rate(a.written, b.written) }
}

/// Bytes all network adapters received and sent so far.
fn network_bytes() -> Option<(u64, u64)> {
    unsafe {
        let mut table: *mut MIB_IF_TABLE2 = null_mut();
        if iphlpapi::GetIfTable2(&mut table) != 0 || table.is_null() {
            return None;
        }
        let first: *const MIB_IF_ROW2 = (&raw const (*table).Table).cast();
        let rows = std::slice::from_raw_parts(first, (*table).NumEntries as usize);
        // Bit 0: real hardware; bit 1: a filter that counts the same bytes again
        let real = rows.iter().filter(|r| r.InterfaceAndOperStatusFlags._bitfield & 0b11 == 1);
        let sum = real.fold((0u64, 0u64), |s, r| (s.0.wrapping_add(r.InOctets), s.1.wrapping_add(r.OutOctets)));
        iphlpapi::FreeMibTable(table.cast());
        Some(sum)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processor_shares() {
        let a = [[100, 200, 100], [0, 0, 0]];
        // First core: 100 idle of 200. Second: always idle.
        let b = [[200, 350, 150], [200, 200, 0]];
        let (all, cores) = processor_load(&a, &b);
        assert_eq!(cores, [50.0, 0.0]);
        assert_eq!(all, Some(25.0));
        assert_eq!(processor_load(&a, &a), (None, vec![0.0, 0.0]), "no time has passed");
        assert_eq!(processor_load(&a, &b[..1]), (None, vec![]));
        assert_eq!(processor_load(&[], &[]), (None, vec![]));
    }

    #[test]
    fn clock_from_counters() {
        let block = |v: [Option<u64>; 5]| {
            let mut b = vec![0u8; 48];
            for v in v {
                let (status, len) = if v.is_some() { (0u32, 8u32) } else { (232, 0) };
                let head = [status, 1, 16 + if len > 0 { 16 } else { 0 }, 0];
                b.extend(head.iter().flat_map(|x| x.to_le_bytes()));
                if let Some(v) = v {
                    b.extend([8u32, 16].iter().flat_map(|x| x.to_le_bytes()));
                    b.extend(v.to_le_bytes());
                }
            }
            b
        };
        let a = [Some(3800), Some(1000), Some(10), Some(4_000_000), Some(u64::from(u32::MAX) - 499)];
        let b = [Some(3800), Some(24_000), Some(210), Some(8_419_000), Some(500)];
        assert_eq!(counters(&block(a)), a);
        assert_eq!(clock_between(&a, &b), Some(4419.0), "the base started over");
        // Windows without the direct counter: share of the nominal clock.
        let old = |v: [Option<u64>; 5]| [v[0], v[1], v[2], None, None];
        assert_eq!(counters(&block(old(b))), old(b));
        assert_eq!(clock_between(&old(a), &old(b)), Some(4370.0));
        assert_eq!(clock_between(&a, &a), None);
        assert_eq!(counters(&[]), [None; 5]);
        assert_eq!(counters(&block(a)[..70]), [None; 5]);
    }

    #[test]
    fn watts_from_counters() {
        let a = [Some(676_067), Some(6_070_854_487_500)];
        let b = [Some(677_073), Some(6_078_071_529_166)];
        assert_eq!(watts_between(&a, &b).map(|w| (w * 10.0).round()), Some(258.0));
        assert_eq!(watts_between(&b, &a), None, "started over");
        assert_eq!(watts_between(&a, &a), None);
        assert_eq!(watts_between(&[None; 2], &b), None);
    }

    #[test]
    fn drive_traffic() {
        let a = Work { read: 1000, written: 0, idle: 0, time: 10 };
        let b = Work { read: 3000, written: 500, idle: 75, time: 110 };
        assert_eq!(traffic(&a, &b, 2.0), Traffic { busy: 25.0, read: 1000.0, written: 250.0 });
        assert_eq!(traffic(&b, &b, 1.0), Traffic::default());
    }

    #[test]
    fn everything_can_be_read_here() {
        let mut m = Meter::open(Choice { drive: Some(0), warm: true, card: 0 });
        std::thread::sleep(Duration::from_millis(30));
        let l = m.read();
        assert!(l.cpu.is_some_and(|v| (0.0..=100.0).contains(&v)));
        assert!(!l.cores.is_empty() && l.cores.iter().all(|v| (0.0..=100.0).contains(v)));
        assert!(l.memory.used > 0 && l.memory.used < l.memory.total);
        assert_eq!(l.gpu.is_some(), l.cards > 0);
        if let Some(g) = &l.gpu {
            assert!(!g.name.is_empty() && g.memory.0 <= g.memory.1);
            assert!(g.busy.is_none_or(|v| (0.0..=100.0).contains(&v)));
        }
        // Neither of these exists.
        m.choose(Choice { card: 99, drive: Some(999), warm: true });
        let l = m.read();
        assert_eq!((l.gpu, l.disk, l.disk_temp), (None, None, None));
    }

    #[test]
    fn watching_ends_with_the_watch() {
        let (tx, rx) = channel();
        let w = Watch::start(Order { choice: Choice::default(), every: 1000 }, move |l| drop(tx.send(l))).unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(20)).is_ok());
        w.change(Order { choice: Choice { card: 1, ..Choice::default() }, every: 500 });
        drop(w);
        // The thread drops its sender when it ends.
        while let Ok(_late) = rx.recv_timeout(Duration::from_secs(20)) {}
        assert_eq!(rx.try_recv(), Err(std::sync::mpsc::TryRecvError::Disconnected));
    }

    /// Megabytes this process has for itself alone
    fn private() -> f64 {
        use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let mut m: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut m, size_of_val(&m) as u32) };
        m.PagefileUsage as f64 / 1e6
    }

    /// Prints what this computer does: `cargo test load_here -- --ignored --nocapture`
    #[test]
    #[ignore = "only prints"]
    fn load_here() {
        let (t, before) = (Instant::now(), private());
        let mut m = Meter::open(Choice { drive: Some(1), warm: true, card: 0 });
        println!("open {:?}, +{:.2} MB", t.elapsed(), private() - before);
        for _ in 0..4 {
            std::thread::sleep(Duration::from_secs(1));
            let t = Instant::now();
            let l = m.read();
            println!("{:?}: {l:.1?}", t.elapsed());
        }
        println!("+{:.2} MB", private() - before);
        drop(m);
        println!("closed +{:.2} MB", private() - before);
    }

    /// What each part of a measurement costs: `cargo test cost_here -- --ignored --nocapture`
    #[test]
    #[ignore = "only prints"]
    fn cost_here() {
        fn time(name: &str, mut f: impl FnMut()) {
            let mut all: Vec<f64> = (0..8)
                .map(|_| {
                    std::thread::sleep(Duration::from_millis(100));
                    let t = Instant::now();
                    f();
                    t.elapsed().as_secs_f64() * 1e3
                })
                .collect();
            all.sort_by(f64::total_cmp);
            println!("{name:<18} median {:.2} ms, worst {:.2} ms", all[4], all[7]);
        }
        time("processor", || _ = processor_times());
        let mut clock = Clock::open();
        time("clock", || _ = clock.as_mut().map(Clock::read));
        time("network", || _ = network_bytes());
        let drive = Counter::open(0);
        time("drive", || _ = drive.as_ref().map(Counter::read));
        for g in &mut Gpu::all() {
            println!("{}: {} engines, {} segments", g.name, g.nodes, g.segments);
            time("  alive", || _ = g.alive());
            time("  running", || _ = g.running());
            time("  used", || _ = g.used());
            time("  temperature", || _ = g.info::<D3DKMT_ADAPTER_PERFDATA>(KMTQAITYPE_ADAPTERPERFDATA));
            time("  clock", || _ = g.info::<D3DKMT_NODE_PERFDATA>(KMTQAITYPE_NODEPERFDATA));
            let a = g.running();
            std::thread::sleep(Duration::from_secs(1));
            let b = g.running();
            let all: Vec<(usize, f64)> = a.iter().zip(&b).map(|(a, b)| (b - a) as f64 / 1e5).enumerate().collect();
            println!("  engines at work: {:.1?}", all.iter().filter(|x| x.1 > 0.05).collect::<Vec<_>>());
        }
    }
}
