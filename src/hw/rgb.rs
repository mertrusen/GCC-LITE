//! The light controllers on the board (ITE IT5711, IT5702, IT8297, IT82950).
//!
//! They are HID devices on the internal USB bus, take 64-byte feature reports
//! and need no administrator rights. They play the effects themselves, so the
//! lights go on when the program is closed.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CR_SUCCESS};
use windows_sys::Win32::Devices::HumanInterfaceDevice::{HIDP_CAPS, HIDP_STATUS_SUCCESS};
use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows_sys::core::GUID;

use super::{Hw, HwError};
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
    Flash,
    DoubleFlash,
    Cycle,
    Random,
    /// Only on addressable strips
    Wave,
}

impl Effect {
    pub const ALL: [Effect; 8] = [
        Effect::Off,
        Effect::Static,
        Effect::Breath,
        Effect::Flash,
        Effect::DoubleFlash,
        Effect::Cycle,
        Effect::Random,
        Effect::Wave,
    ];

    pub fn uses_color(self) -> bool {
        matches!(self, Effect::Static | Effect::Breath | Effect::Flash | Effect::DoubleFlash)
    }

    pub fn uses_speed(self) -> bool {
        matches!(self, Effect::Breath | Effect::Flash | Effect::DoubleFlash | Effect::Cycle | Effect::Wave)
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
            Effect::Flash => "flash",
            Effect::DoubleFlash => "double",
            Effect::Cycle => "cycle",
            Effect::Random => "random",
            Effect::Wave => "wave",
        }
    }

    pub fn from_key(key: &str) -> Option<Effect> {
        Effect::ALL.into_iter().find(|e| e.key() == key)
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

struct Device {
    dev: Handle,
    chip: Chip,
    /// Position on boards with more than one controller
    index: u8,
    /// What it calls itself, for example `IT5711-GIGABYTE V1.0.28.5`
    name: String,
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
                Ok(Some(dev)) => list.push(Device::new(dev, chip)?),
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

    /// Writes the lights of these zones and starts them all at once.
    pub fn apply(&self, lights: &[(Zone, Light)]) -> Hw<()> {
        for (d, p) in packets(self.list.iter().map(|d| d.chip), lights) {
            self.list[d].send(&p)?;
        }
        Ok(())
    }
}

/// What to send to which controller.
fn packets(chips: impl Iterator<Item = Chip>, lights: &[(Zone, Light)]) -> Vec<(usize, [u8; REPORT])> {
    let (mut all, mut start) = (Vec::new(), Vec::new());
    for (d, chip) in chips.enumerate() {
        let mine = || lights.iter().filter(|(z, _)| usize::from(z.mcu) == d);
        if mine().any(|(z, _)| z.kind == ZoneKind::Argb) {
            // Gives the strips back to the controller's own effects.
            all.push((d, packet(&[0x32, 0])));
        }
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
    fn new(dev: Handle, chip: Chip) -> Hw<Device> {
        let mut d = Device { dev, chip, index: 0, name: String::new() };
        d.send(&packet(&[0x60]))?;
        let mut r = [0u8; REPORT];
        r[0] = REPORT_ID;
        if unsafe { HidD_GetFeature(d.dev.0, r.as_mut_ptr().cast(), REPORT as u32) } == 0 {
            return Err(HwError::Win32(last_error()));
        }
        (d.index, d.name) = parse_info(&r);
        Ok(d)
    }

    fn send(&self, p: &[u8; REPORT]) -> Hw<()> {
        if unsafe { HidD_SetFeature(self.dev.0, p.as_ptr().cast(), REPORT as u32) } != 0 {
            Ok(())
        } else {
            Err(HwError::Win32(last_error()))
        }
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
const WAVE: [u16; 10] = [300, 250, 205, 165, 130, 100, 75, 55, 40, 30];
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
    let v = lv as u16;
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
        Effect::Flash => {
            mode = 3;
            time = [100, 100, 2400 - 200 * v, 0];
            ctrl[1] = 1;
            ctrl[2] = 1;
        }
        Effect::DoubleFlash => {
            mode = 3;
            time = [100, 100, 2600 - 200 * v, 0];
            ctrl[1] = 1;
            ctrl[2] = 2;
        }
        Effect::Cycle => {
            mode = 4;
            time = [CYCLE[lv].0, CYCLE[lv].1, 0, 0];
            ctrl[0] = 7;
        }
        Effect::Random => {
            mode = 8;
            time[0] = 100;
            ctrl[0] = 5;
        }
        Effect::Wave => {
            mode = 6;
            time[0] = WAVE[lv];
            ctrl[0] = 7;
            ctrl[1] = 1;
        }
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
mod tests {
    use super::*;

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
            let l = |effect| Light { speed: lv, ..light(effect) };
            let p = effect_packet(5, &l(Effect::Breath));
            assert_eq!((t(&p, 0), t(&p, 1), t(&p, 2)), (breath[lv as usize], breath[lv as usize], 200));
            assert_eq!((p[11], p[12], p[30], p[31]), (2, 100, 0, 1));
            let p = effect_packet(5, &l(Effect::Flash));
            assert_eq!((t(&p, 0), t(&p, 1), t(&p, 2)), (100, 100, 2400 - 200 * lv as u16));
            assert_eq!((p[11], p[30], p[31], p[32]), (3, 0, 1, 1));
            let p = effect_packet(5, &l(Effect::DoubleFlash));
            assert_eq!((t(&p, 2), p[32]), (2600 - 200 * lv as u16, 2));
        }
        let p = effect_packet(5, &light(Effect::Wave));
        assert_eq!((p[11], t(&p, 0), p[30], p[31]), (6, 100, 7, 1));
        let p = effect_packet(5, &light(Effect::Cycle));
        assert_eq!((p[11], t(&p, 0), t(&p, 1), p[30]), (4, 700, 500, 7));
    }

    #[test]
    fn bad_levels_do_not_panic() {
        for e in Effect::ALL {
            effect_packet(5, &Light { effect: e, color: u32::MAX, brightness: 255, speed: 255 });
            assert_eq!(Effect::from_key(e.key()), Some(e));
        }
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

    #[test]
    fn effects_come_before_the_start_and_go_to_the_right_controller() {
        let zone = |mcu, div, kind| Zone { mcu, div, kind, name: ("", "") };
        let l = light(Effect::Static);
        let set = [
            (zone(0, 4, ZoneKind::Strip12V), l),
            (zone(0, 5, ZoneKind::Argb), l),
            (zone(0, 10, ZoneKind::Onboard), l),
            (zone(1, 6, ZoneKind::Onboard), l),
        ];
        let short = |chips: &[Chip]| -> Vec<(usize, u8, u8, u8)> {
            packets(chips.iter().copied(), &set).iter().map(|(d, p)| (*d, p[1], p[2], p[3])).collect()
        };
        let two = [
            (0, 0x32, 0, 0),
            (0, 0x24, 0x10, 0),
            (0, 0x25, 0x20, 0),
            (0, 0x92, 0, 4),
            (1, 0x26, 0x40, 0),
            (0, 0x28, 0x30, 4),
            (1, 0x28, 0x40, 0),
        ];
        assert_eq!(short(&[Chip::It5711, Chip::It5711]), two);
        // Without the second controller its zones are left out; older ones know
        // eight zones only.
        let one = short(&[Chip::It5702]);
        assert_eq!(one.len(), 5);
        assert_eq!(one[4], (0, 0x28, 0x30, 0));
        assert!(packets([Chip::It5711].into_iter(), &[]).is_empty());
    }
}
