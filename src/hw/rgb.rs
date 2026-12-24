//! The light controllers on the board (ITE IT5711, IT5702, IT8297, IT82950).
//!
//! They are HID devices on the internal USB bus, take 64-byte feature reports
//! and need no administrator rights. Most effects they play themselves, so the
//! lights go on when the program is closed. A wave that runs along a strip is not
//! among them: its pictures are sent one by one, see [`Controller::frame`].

use std::ptr::{null, null_mut};

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CR_SUCCESS};
use windows_sys::Win32::Devices::HumanInterfaceDevice::{HIDP_CAPS, HIDP_STATUS_SUCCESS};
use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows_sys::core::GUID;

use super::{Hw, HwError};
use crate::color::hsv;
use crate::dll::{cfgmgr32::*, hid::*};
use crate::lang::Name;
use crate::win::{Handle, last_error, wide};

const REPORT: usize = 64;
const REPORT_ID: u8 = 0xCC;
const VID: &str = "vid_048d";

/// Kind of light controller.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Chip {
    It5711,
    /// The IT5701 of some boards is one of these too
    It5702,
    It8297,
    It82950,
}

const CHIPS: [(&str, Chip); 5] = [
    ("pid_5711", Chip::It5711),
    ("pid_5702", Chip::It5702),
    ("pid_5701", Chip::It5702),
    ("pid_8297", Chip::It8297),
    ("pid_8950", Chip::It82950),
];

/// The controller behind the path of a HID device.
fn chip_of(path: &str) -> Option<Chip> {
    let path = path.to_ascii_lowercase();
    CHIPS.iter().find(|c| path.contains(VID) && path.contains(c.0)).map(|c| c.1)
}

/// The kind of light controller in this computer, without talking to it.
pub fn present() -> Option<Chip> {
    hid_paths().iter().find_map(|p| chip_of(p))
}

/// Highest step of brightness and speed.
pub const LEVEL_MAX: u8 = 9;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum ZoneKind {
    /// Lights on the board itself
    Onboard,
    /// Header for a 12 V strip with four pins
    Strip12V,
    /// Header for an addressable strip with three pins
    Argb,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Zone {
    /// 0, or 1 for the second controller of large boards
    pub mcu: u8,
    /// Number in the controller
    pub div: u8,
    pub kind: ZoneKind,
    pub name: Name,
}

impl Zone {
    /// Number of the zone in the settings file.
    pub fn key(&self) -> u8 {
        16 * self.mcu + self.div
    }
}

/// Every [`Zone::key`] is below this.
pub const KEYS: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Effect {
    Off,
    #[default]
    Static,
    Breath,
    Cycle,
    /// A rainbow that runs along an addressable strip. Drawn by this program.
    Wave,
    /// The colour follows the temperature of the processor. Needs this program too.
    Heat,
}

impl Effect {
    pub const ALL: [Effect; 6] =
        [Effect::Off, Effect::Static, Effect::Breath, Effect::Cycle, Effect::Wave, Effect::Heat];

    pub fn uses_color(self) -> bool {
        matches!(self, Effect::Static | Effect::Breath)
    }

    pub fn uses_speed(self) -> bool {
        matches!(self, Effect::Breath | Effect::Cycle | Effect::Wave)
    }

    pub fn uses_brightness(self) -> bool {
        // The controller decides itself how bright the breathing gets.
        !matches!(self, Effect::Off | Effect::Breath)
    }

    pub fn fits(self, kind: ZoneKind) -> bool {
        self != Effect::Wave || kind == ZoneKind::Argb
    }

    pub fn key(self) -> &'static str {
        match self {
            Effect::Off => "off",
            Effect::Static => "static",
            Effect::Breath => "breath",
            Effect::Cycle => "cycle",
            Effect::Wave => "wave",
            Effect::Heat => "heat",
        }
    }

    /// Settings of older versions know three more; the closest one takes their place.
    pub fn from_key(key: &str) -> Option<Effect> {
        match key {
            "flash" | "double" => Some(Effect::Breath),
            "random" => Some(Effect::Cycle),
            _ => Effect::ALL.into_iter().find(|e| e.key() == key),
        }
    }
}

/// The light of one zone.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Light {
    pub effect: Effect,
    /// 0xRRGGBB
    pub color: u32,
    /// 0–9
    pub brightness: u8,
    /// 0–9
    pub speed: u8,
}

impl Default for Light {
    fn default() -> Self {
        Light { effect: Effect::Static, color: 0x20C8FF, brightness: 8, speed: 5 }
    }
}

impl Light {
    /// What comes closest to an effect the zone cannot show.
    pub fn on(self, zone: &Zone) -> Light {
        if self.effect.fits(zone.kind) { self } else { Light { effect: Effect::Cycle, ..self } }
    }

    /// What the controller can go on with when this program ends.
    pub fn at_rest(self) -> Light {
        match self.effect {
            Effect::Wave => Light { effect: Effect::Cycle, ..self },
            Effect::Heat => self.warm(HEAT.0),
            _ => self,
        }
    }

    /// The colour for a temperature, as a light the controller knows.
    pub fn warm(self, celsius: f32) -> Light {
        Light { effect: Effect::Static, color: heat(celsius), ..self }
    }
}

/// Where the colours of [`Effect::Heat`] begin and end, °C.
pub const HEAT: (f32, f32) = (40.0, 85.0);

/// Blue while it is cool, over green and yellow to red.
pub fn heat(celsius: f32) -> u32 {
    let k = ((celsius - HEAT.0) / (HEAT.1 - HEAT.0)).clamp(0.0, 1.0);
    hsv(210.0 * (1.0 - k), 1.0, 1.0)
}

/// LEDs of a strip that get a colour of their own.
pub const LEDS: usize = 64;
/// LEDs from one red to the next in a wave
pub const RAINBOW: usize = 24;

/// The colour of one LED in a wave at this moment.
pub fn wave(light: &Light, led: usize, ms: u64) -> u32 {
    /// How long one rainbow takes to pass by, ms
    const PASS: [u64; 10] = [12_000, 9500, 7500, 6000, 4800, 3800, 3000, 2400, 1900, 1500];
    let pass = PASS[light.speed.min(LEVEL_MAX) as usize];
    let along = led as f32 / RAINBOW as f32 - (ms % pass) as f32 / pass as f32;
    let bright = BRIGHTNESS[light.brightness.min(LEVEL_MAX) as usize];
    hsv(along * 360.0, 1.0, f32::from(bright) / 255.0)
}

/// Feature reports of one controller. The tests put a recorder in its place.
pub trait Port {
    fn set(&self, p: &[u8; REPORT]) -> Hw<()>;
    fn get(&self, p: &mut [u8; REPORT]) -> Hw<()>;
    /// Time the controller needs for itself
    fn pause(&self, ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}

impl Port for Handle {
    fn set(&self, p: &[u8; REPORT]) -> Hw<()> {
        let ok = unsafe { HidD_SetFeature(self.0, p.as_ptr().cast(), REPORT as u32) } != 0;
        if ok { Ok(()) } else { Err(HwError::Win32(last_error())) }
    }

    fn get(&self, p: &mut [u8; REPORT]) -> Hw<()> {
        let ok = unsafe { HidD_GetFeature(self.0, p.as_mut_ptr().cast(), REPORT as u32) } != 0;
        if ok { Ok(()) } else { Err(HwError::Win32(last_error())) }
    }
}

/// The most addressable headers one controller has.
const STRIPS: usize = 6;

/// How a header is driven LED by LED.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Strip {
    /// Number of the command that takes its colours
    command: u8,
    /// Its bit among the headers that do not play an effect
    bit: u8,
    index: usize,
}

fn strip(chip: Chip, zone: &Zone) -> Option<Strip> {
    const COMMANDS: [u8; STRIPS] = [0x58, 0x59, 0x62, 0x63, 0x64, 0x65];
    const BITS: [u8; STRIPS] = [0x01, 0x02, 0x08, 0x10, 0x20, 0x40];
    let first = if chip == Chip::It82950 { 2 } else { 5 };
    let count = if chip == Chip::It5711 { STRIPS } else { 2 };
    let index = usize::from(zone.div.checked_sub(first)?);
    let there = zone.kind == ZoneKind::Argb && index < count;
    there.then(|| Strip { command: COMMANDS[index], bit: BITS[index], index })
}

/// Where red, green and blue go in the three bytes of an LED. The controller
/// tells the place of blue, green and red in this order.
fn order(places: u32) -> [usize; 3] {
    let [blue, green, red, _] = places.to_le_bytes().map(usize::from);
    let mut all = [red, green, blue];
    all.sort_unstable();
    if all == [0, 1, 2] { [red, green, blue] } else { [2, 1, 0] }
}

struct Device {
    port: Box<dyn Port>,
    chip: Chip,
    /// Position on boards with more than one controller
    index: u8,
    /// What it calls itself, for example `IT5711-GIGABYTE V1.0.28.5`
    name: String,
    orders: [[usize; 3]; STRIPS],
    /// Headers that wait for colours instead of playing an effect. `None` until
    /// this program has decided about it.
    direct: Option<u8>,
}

/// All light controllers of the board.
pub struct Controller {
    list: Vec<Device>,
}

// A handle does not belong to a thread, and only one thread uses these.
unsafe impl Send for Controller {}

impl Controller {
    pub fn open() -> Hw<Controller> {
        let (mut list, mut denied) = (Vec::new(), false);
        for path in hid_paths() {
            let Some(chip) = chip_of(&path) else { continue };
            match open_path(&path) {
                Ok(Some(dev)) => list.push(Device::new(Box::new(dev), chip)?),
                Ok(None) => {}
                Err(_) => denied = true,
            }
        }
        if list.is_empty() {
            return Err(if denied { HwError::Busy } else { HwError::NoInterface });
        }
        list.sort_by_key(|d| d.index);
        Ok(Controller { list })
    }

    pub fn name(&self) -> String {
        self.list.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(" + ")
    }

    /// Writes the lights that changed and starts them all at once. `all` are the
    /// lights of every zone: they decide which headers wait for a wave.
    pub fn apply(&mut self, changed: &[(Zone, Light)], all: &[(Zone, Light)]) -> Hw<()> {
        for (d, device) in self.list.iter_mut().enumerate() {
            let waves = waves(device.chip, d, all).fold(0, |bits, (_, strip)| bits | strip.bit);
            device.direct(waves, changed.iter().any(|(z, _)| usize::from(z.mcu) == d && z.kind == ZoneKind::Argb))?;
        }
        for (d, p) in packets(self.list.iter().map(|d| d.chip), changed) {
            self.list[d].port.set(&p)?;
        }
        Ok(())
    }

    /// Sends the colours of every wave at this moment.
    pub fn frame(&self, all: &[(Zone, Light)], ms: u64) -> Hw<()> {
        for (d, device) in self.list.iter().enumerate() {
            for (light, strip) in waves(device.chip, d, all) {
                let [red, green, blue] = device.orders[strip.index];
                let mut colors = [0u8; 3 * LEDS];
                for (i, led) in colors.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                    let [_, r, g, b] = wave(light, i, ms).to_be_bytes();
                    (led[red], led[green], led[blue]) = (r, g, b);
                }
                // 19 LEDs fit into one report.
                for (n, part) in colors.chunks(57).enumerate() {
                    let [lo, hi] = (57 * n as u16).to_le_bytes();
                    let mut p = packet(&[strip.command, lo, hi, part.len() as u8]);
                    p[5..5 + part.len()].copy_from_slice(part);
                    device.port.set(&p)?;
                }
            }
        }
        Ok(())
    }
}

/// The headers of a controller that show a wave.
fn waves(chip: Chip, d: usize, all: &[(Zone, Light)]) -> impl Iterator<Item = (&Light, Strip)> {
    let mine = all.iter().filter(move |(z, l)| usize::from(z.mcu) == d && l.effect == Effect::Wave);
    mine.filter_map(move |(z, l)| Some((l, strip(chip, z)?)))
}

/// The effects for the zones, and what starts them.
fn packets(chips: impl Iterator<Item = Chip>, lights: &[(Zone, Light)]) -> Vec<(usize, [u8; REPORT])> {
    let (mut all, mut start) = (Vec::new(), Vec::new());
    for (d, chip) in chips.enumerate() {
        let waits = |z: &Zone, l: &Light| l.effect == Effect::Wave && strip(chip, z).is_some();
        let mine = || lights.iter().filter(|(z, l)| usize::from(z.mcu) == d && !waits(z, l));
        all.extend(mine().map(|(z, light)| (d, effect_packet(z.div, light))));
        let [lo, hi] = mine().fold(0u16, |mask, (z, _)| mask | 1 << z.div).to_le_bytes();
        // Only the newest controller has more than eight zones.
        let hi = if chip == Chip::It5711 { hi } else { 0 };
        if (lo, hi) != (0, 0) {
            start.push((d, packet(&[0x28, lo, hi])));
        }
    }
    all.extend(start);
    all
}

impl Device {
    fn new(port: Box<dyn Port>, chip: Chip) -> Hw<Device> {
        let ask = |what: u8| {
            port.set(&packet(&[what]))?;
            let mut r = [0u8; REPORT];
            r[0] = REPORT_ID;
            port.get(&mut r).map(|()| r)
        };
        let info = ask(0x60)?;
        let long = |r: &[u8; REPORT], at: usize| order(u32::from_le_bytes([r[at], r[at + 1], r[at + 2], r[at + 3]]));
        let mut orders = [[2, 1, 0]; STRIPS];
        (orders[0], orders[1]) = (long(&info, 44), long(&info, 48));
        if chip == Chip::It5711
            && let Ok(more) = ask(0x61)
        {
            for (i, o) in orders[2..].iter_mut().enumerate() {
                *o = long(&more, 4 + 4 * i);
            }
        }
        let (index, name) = parse_info(&info);
        Ok(Device { port, chip, index, name, orders, direct: None })
    }

    /// Decides which headers wait for colours; the others play effects.
    /// `touched`: one of the addressable headers gets a new light.
    fn direct(&mut self, bits: u8, touched: bool) -> Hw<()> {
        let new = self.direct != Some(bits);
        if !new && !touched || self.direct.is_none() && bits == 0 && !touched {
            return Ok(());
        }
        if new && bits != 0 {
            // Up to 64 LEDs on every header
            self.port.set(&packet(&[0x34, 0x11, 0x11, 0x11]))?;
        }
        self.port.set(&packet(&[0x32, bits]))?;
        if new && (bits != 0 || self.direct.is_some()) {
            self.port.pause(50);
        }
        self.direct = Some(bits);
        Ok(())
    }
}

fn packet(body: &[u8]) -> [u8; REPORT] {
    let mut p = [0u8; REPORT];
    p[0] = REPORT_ID;
    p[1..1 + body.len()].copy_from_slice(body);
    p
}

/// Position and name of a controller.
fn parse_info(r: &[u8; REPORT]) -> (u8, String) {
    let text = &r[12..40];
    let n = text.iter().position(|&b| b == 0).unwrap_or(text.len());
    (r[2], String::from_utf8_lossy(&text[..n]).trim().to_string())
}

const BRIGHTNESS: [u8; 10] = [26, 51, 77, 102, 128, 153, 179, 204, 255, 255];
const BREATH: [u16; 10] = [1600, 1400, 1200, 1000, 900, 800, 700, 600, 500, 400];
const CYCLE: [(u16, u16); 10] = [
    (2400, 2200),
    (1100, 900),
    (1000, 800),
    (900, 700),
    (800, 600),
    (700, 500),
    (600, 400),
    (500, 300),
    (400, 200),
    (300, 100),
];

/// The packet for the effect of one zone.
fn effect_packet(div: u8, light: &Light) -> [u8; REPORT] {
    let b = BRIGHTNESS[light.brightness.min(LEVEL_MAX) as usize];
    let lv = light.speed.min(LEVEL_MAX) as usize;
    let mut mode = 1u8;
    let mut max = b;
    let mut color = light.color & 0xFF_FFFF;
    let mut time = [0u16; 4];
    // Control bytes: number of colours, repetitions, more options
    let mut ctrl = [0u8; 4];
    match light.effect {
        Effect::Off => color = 0,
        Effect::Static => {}
        Effect::Breath => {
            mode = 2;
            max = 100;
            time = [BREATH[lv], BREATH[lv], 200, 0];
            ctrl[1] = 1;
        }
        // A wave needs LEDs of its own; other zones run through its colours.
        Effect::Cycle | Effect::Wave => {
            mode = 4;
            time = [CYCLE[lv].0, CYCLE[lv].1, 0, 0];
            ctrl[0] = 7;
        }
        Effect::Heat => color = heat(HEAT.0),
    }

    let mut p = [0u8; REPORT];
    p[0] = REPORT_ID;
    p[1] = if div < 8 { 0x20 + div } else { 0x90 + (div - 8) };
    p[2..6].copy_from_slice(&(1u32 << div).to_le_bytes());
    p[11] = mode;
    p[12] = max;
    p[14..18].copy_from_slice(&color.to_le_bytes());
    for (i, t) in time.iter().enumerate() {
        p[22 + 2 * i..24 + 2 * i].copy_from_slice(&t.to_le_bytes());
    }
    p[30..34].copy_from_slice(&ctrl);
    p
}

// ---------------------------------------------------------------- HID

const GUID_HID: GUID = GUID::from_u128(0x4D1E55B2_F16F_11CF_88CB_001111000030);

/// Interface paths of the HID devices that are connected.
fn hid_paths() -> Vec<String> {
    unsafe {
        let mut len = 0u32;
        let flags = CM_GET_DEVICE_INTERFACE_LIST_PRESENT;
        if CM_Get_Device_Interface_List_SizeW(&mut len, &GUID_HID, null(), flags) != CR_SUCCESS || len < 2 {
            return Vec::new();
        }
        let mut buf = vec![0u16; len as usize];
        if CM_Get_Device_Interface_ListW(&GUID_HID, null(), buf.as_mut_ptr(), len, flags) != CR_SUCCESS {
            return Vec::new();
        }
        buf.split(|&c| c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
    }
}

/// Opens the device; `None` if it is not the interface for the lights.
fn open_path(path: &str) -> Hw<Option<Handle>> {
    let p = wide(path);
    unsafe {
        let h = CreateFileW(
            p.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null(),
            OPEN_EXISTING,
            0,
            null_mut(),
        );
        if h == INVALID_HANDLE_VALUE {
            return Err(HwError::Win32(last_error()));
        }
        let dev = Handle(h);
        let mut data = 0isize;
        if HidD_GetPreparsedData(dev.0, &mut data) == 0 {
            return Ok(None);
        }
        let mut caps: HIDP_CAPS = std::mem::zeroed();
        let ok = HidP_GetCaps(data, &mut caps) == HIDP_STATUS_SUCCESS;
        HidD_FreePreparsedData(data);
        let ours = ok && caps.UsagePage == 0xFF89 && caps.FeatureReportByteLength as usize == REPORT;
        Ok(ours.then_some(dev))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    fn light(effect: Effect) -> Light {
        Light { effect, color: 0x112233, brightness: 8, speed: 5 }
    }

    #[test]
    fn static_packet_layout() {
        let p = effect_packet(4, &light(Effect::Static));
        assert_eq!(p[..2], [0xCC, 0x24]);
        assert_eq!(p[2..11], [0x10, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!((p[11], p[12], p[13]), (1, 255, 0));
        assert_eq!(p[14..18], [0x33, 0x22, 0x11, 0]);
        assert!(p[18..].iter().all(|&b| b == 0));
    }

    #[test]
    fn high_zones_use_the_second_command_block() {
        assert_eq!(effect_packet(7, &light(Effect::Static))[1], 0x27);
        let p = effect_packet(8, &light(Effect::Static));
        assert_eq!(p[1], 0x90);
        assert_eq!(p[2..6], [0, 1, 0, 0]);
        assert_eq!(effect_packet(10, &light(Effect::Static))[1], 0x92);
    }

    #[test]
    fn off_is_black_not_dim() {
        let p = effect_packet(2, &light(Effect::Off));
        assert_eq!(p[11], 1);
        assert_eq!(p[14..18], [0; 4]);
    }

    #[test]
    fn timings_match_the_controller_tables() {
        let t = |p: &[u8; 64], i: usize| u16::from_le_bytes([p[22 + 2 * i], p[23 + 2 * i]]);
        let breath = [1600, 1400, 1200, 1000, 900, 800, 700, 600, 500, 400];
        for lv in 0..=9u8 {
            let p = effect_packet(5, &Light { speed: lv, ..light(Effect::Breath) });
            assert_eq!((t(&p, 0), t(&p, 1), t(&p, 2)), (breath[lv as usize], breath[lv as usize], 200));
            assert_eq!((p[11], p[12], p[30], p[31]), (2, 100, 0, 1));
        }
        let p = effect_packet(5, &light(Effect::Cycle));
        assert_eq!((p[11], t(&p, 0), t(&p, 1), p[30]), (4, 700, 500, 7));
    }

    #[test]
    fn bad_levels_do_not_panic() {
        for e in Effect::ALL {
            let l = Light { effect: e, color: u32::MAX, brightness: 255, speed: 255 };
            effect_packet(5, &l);
            wave(&l, usize::MAX, u64::MAX);
            assert_eq!(Effect::from_key(e.key()), Some(e));
            assert!(!matches!(l.at_rest().effect, Effect::Wave | Effect::Heat));
        }
        assert_eq!((heat(-300.0), heat(f32::MAX)), (0x00_80FF, 0xFF_0000));
    }

    #[test]
    fn effects_of_older_versions_are_replaced() {
        let old = ["flash", "double", "random", "wave", "disco"].map(Effect::from_key);
        assert_eq!(old, [Some(Effect::Breath), Some(Effect::Breath), Some(Effect::Cycle), Some(Effect::Wave), None]);
    }

    #[test]
    fn a_wave_moves_along_the_strip() {
        let l = Light { speed: 9, brightness: 9, ..light(Effect::Wave) };
        // Red at the first LED reaches the seventh after a quarter of the time.
        assert_eq!((wave(&l, 0, 0), wave(&l, RAINBOW, 0)), (0xFF_0000, 0xFF_0000));
        assert_eq!(wave(&l, RAINBOW / 4, 375), 0xFF_0000);
        assert_ne!(wave(&l, 0, 375), 0xFF_0000);
        assert_eq!(wave(&Light { brightness: 0, ..l }, 0, 0), 0x1A_0000);
    }

    #[test]
    fn info_is_parsed() {
        let mut r = [0u8; 64];
        r[12..37].copy_from_slice(b"IT5711-GIGABYTE V1.0.28.5");
        r[2] = 1;
        assert_eq!(parse_info(&r), (1, "IT5711-GIGABYTE V1.0.28.5".into()));
    }

    #[test]
    fn controllers_are_recognized_by_their_path() {
        let path = |id: &str| format!(r"\\?\HID#{id}#7&2a1b&0&0000#{{4d1e55b2-f16f-11cf-88cb-001111000030}}");
        assert_eq!(chip_of(&path("VID_048D&PID_5711&MI_01")), Some(Chip::It5711));
        assert_eq!(chip_of(&path("VID_048D&PID_5702&Col02")), Some(Chip::It5702));
        assert_eq!(chip_of(&path("VID_048D&PID_8297")), Some(Chip::It8297));
        assert_eq!(chip_of(&path("VID_048D&PID_8950")), Some(Chip::It82950));
        assert_eq!(chip_of(&path("VID_048D&PID_1234")), None);
        assert_eq!(chip_of(&path("VID_1532&PID_5711")), None);
    }

    /// Keeps what was sent, and answers like the controller of an X870 board.
    #[derive(Default)]
    pub struct Recorder {
        pub sent: Rc<RefCell<Vec<Vec<u8>>>>,
        pub broken: Rc<Cell<bool>>,
    }

    impl Port for Recorder {
        fn set(&self, p: &[u8; REPORT]) -> Hw<()> {
            if self.broken.get() {
                return Err(HwError::Win32(31));
            }
            assert_eq!(p[0], REPORT_ID);
            self.sent.borrow_mut().push(p[1..].to_vec());
            Ok(())
        }
        fn get(&self, p: &mut [u8; REPORT]) -> Hw<()> {
            p[12..18].copy_from_slice(b"IT5711");
            let last = self.sent.borrow().last().map(|p| p[0]);
            for at in if last == Some(0x60) { vec![44, 48] } else { vec![4, 8, 12, 16] } {
                p[at..at + 4].copy_from_slice(&0x0001_0002u32.to_le_bytes());
            }
            Ok(())
        }
        fn pause(&self, ms: u64) {
            self.sent.borrow_mut().push(vec![0, ms as u8]);
        }
    }

    type Sent = Rc<RefCell<Vec<Vec<u8>>>>;

    /// A controller that notes in `sent` what it gets.
    pub fn recorded(chips: &[Chip], sent: &Sent) -> Controller {
        let device = |&chip| {
            let r = Recorder { sent: sent.clone(), ..Recorder::default() };
            Device::new(Box::new(r), chip).unwrap()
        };
        let c = Controller { list: chips.iter().map(device).collect() };
        sent.borrow_mut().clear();
        c
    }

    fn zone(mcu: u8, div: u8, kind: ZoneKind) -> Zone {
        Zone { mcu, div, kind, name: ("", "") }
    }

    /// The first bytes of everything that was sent since the last time.
    fn short(sent: &Sent) -> Vec<[u8; 4]> {
        let list = std::mem::take(&mut *sent.borrow_mut());
        list.iter().map(|p| std::array::from_fn(|i| p.get(i).copied().unwrap_or(0))).collect()
    }

    #[test]
    fn effects_come_before_the_start_and_go_to_the_right_controller() {
        let l = light(Effect::Static);
        let set = [
            (zone(0, 4, ZoneKind::Strip12V), l),
            (zone(0, 5, ZoneKind::Argb), l),
            (zone(0, 10, ZoneKind::Onboard), l),
            (zone(1, 6, ZoneKind::Onboard), l),
        ];
        let sent = Sent::default();
        recorded(&[Chip::It5711, Chip::It5711], &sent).apply(&set, &set).unwrap();
        let effects = [[0x32, 0, 0, 0], [0x24, 0x10, 0, 0], [0x25, 0x20, 0, 0], [0x92, 0, 4, 0], [0x26, 0x40, 0, 0]];
        assert_eq!(short(&sent), [&effects[..], &[[0x28, 0x30, 4, 0], [0x28, 0x40, 0, 0]]].concat());
        let order: Vec<usize> =
            packets([Chip::It5711, Chip::It5711].into_iter(), &set).iter().map(|(d, _)| *d).collect();
        assert_eq!(order, [0, 0, 0, 1, 0, 1]);
        // Without the second controller its zones are left out; older ones know
        // eight zones only.
        recorded(&[Chip::It5702], &sent).apply(&set, &set).unwrap();
        let sent = short(&sent);
        assert_eq!((sent.len(), sent[4]), (5, [0x28, 0x30, 0, 0]));
        assert!(packets([Chip::It5711].into_iter(), &[]).is_empty());
    }

    #[test]
    fn a_wave_takes_its_headers_away_from_the_effects_and_gives_them_back() {
        let (board, fans, pump) =
            (zone(0, 2, ZoneKind::Onboard), zone(0, 5, ZoneKind::Argb), zone(0, 7, ZoneKind::Argb));
        let sent = &Sent::default();
        let mut c = recorded(&[Chip::It5711], sent);
        let (still, moving) = (light(Effect::Static), light(Effect::Wave));
        let all = [(board, still), (fans, moving), (pump, moving)];
        c.apply(&all, &all).unwrap();
        let start = [[0x34, 0x11, 0x11, 0x11], [0x32, 0x09, 0, 0], [0, 50, 0, 0]];
        assert_eq!(short(sent), [&start[..], &[[0x22, 4, 0, 0], [0x28, 4, 0, 0]]].concat());

        c.frame(&all, 0).unwrap();
        let first = sent.borrow()[0].clone();
        // The first LED is red, and red is the second byte on this board.
        assert_eq!(first[..8], [0x58, 0, 0, 57, 0, 255, 0, 64]);
        let parts = |n: u8| [[n, 0, 0, 57], [n, 57, 0, 57], [n, 114, 0, 57], [n, 171, 0, 21]];
        assert_eq!(short(sent), [parts(0x58), parts(0x62)].concat());

        // One of the two back to an effect: the other one goes on.
        let all = [(board, still), (fans, still), (pump, moving)];
        c.apply(&all[1..2], &all).unwrap();
        let back = [[0x34, 0x11, 0x11, 0x11], [0x32, 8, 0, 0], [0, 50, 0, 0], [0x25, 0x20, 0, 0], [0x28, 0x20, 0, 0]];
        assert_eq!(short(sent), back);
        let all = all.map(|(z, l)| (z, l.at_rest()));
        c.apply(&all[2..], &all).unwrap();
        assert_eq!(short(sent), [[0x32, 0, 0, 0], [0, 50, 0, 0], [0x27, 0x80, 0, 0], [0x28, 0x80, 0, 0]]);
        c.frame(&all, 5).unwrap();
        assert!(sent.borrow().is_empty());
    }

    #[test]
    fn headers_for_waves() {
        let argb = |chip, div| strip(chip, &zone(0, div, ZoneKind::Argb)).map(|s| (s.command, s.bit));
        assert_eq!(
            [5, 6, 7, 10].map(|d| argb(Chip::It5711, d)),
            [Some((0x58, 1)), Some((0x59, 2)), Some((0x62, 8)), Some((0x65, 0x40))]
        );
        assert_eq!([4, 5, 6, 7].map(|d| argb(Chip::It8297, d)), [None, Some((0x58, 1)), Some((0x59, 2)), None]);
        assert_eq!([2, 3, 4].map(|d| argb(Chip::It82950, d)), [Some((0x58, 1)), Some((0x59, 2)), None]);
        assert_eq!(strip(Chip::It5711, &zone(0, 9, ZoneKind::Onboard)), None);
        assert_eq!([0x0001_0002, 0x0002_0100, 0, 0x0007_0001].map(order), [[1, 0, 2], [2, 1, 0], [2, 1, 0], [2, 1, 0]]);
    }

    #[test]
    fn errors_of_the_controller_are_passed_on() {
        let r = Recorder::default();
        let broken = r.broken.clone();
        let mut c = Controller { list: vec![Device::new(Box::new(r), Chip::It5711).unwrap()] };
        let all = [(zone(0, 5, ZoneKind::Argb), light(Effect::Wave))];
        c.apply(&all, &all).unwrap();
        broken.set(true);
        assert_eq!(c.frame(&all, 0), Err(HwError::Win32(31)));
        assert_eq!(c.apply(&all, &all), Err(HwError::Win32(31)));
    }
}
