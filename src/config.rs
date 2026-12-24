//! The settings file: `%APPDATA%\GCC LITE\gcc-lite.ini`.
//!
//! A `gcc-lite.ini` next to the program is used instead (portable copy). The file
//! can be edited by hand or be damaged, so every value is limited when it is read
//! and lines that make no sense are skipped.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{env, fs, io};

use crate::hw::board::FANS;
use crate::hw::curve::{Curve, FanCfg, MAX_HYST, POINTS, Point, Role, STOP_MAX, STOP_MIN};
use crate::hw::rgb::{Effect, KEYS, LEVEL_MAX, Light};
use crate::lang::Lang;
use crate::net::devices::{Mac, mac_from, mac_text};
use crate::net::repair::Repair;
use crate::t;

const FILE: &str = "gcc-lite.ini";
pub const PROFILES_MAX: usize = 10;
pub const REPAIRS_MAX: usize = 20;
/// Length of a profile's name in characters
pub const NAME_MAX: usize = 24;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Theme {
    #[default]
    Auto,
    Dark,
    Light,
}

/// The icon next to the clock
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tray {
    #[default]
    Logo,
    /// The temperature of the processor as a number
    Heat,
    /// None. Starting the program again shows the window.
    Hidden,
}

/// Which light zones share one light.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Together {
    #[default]
    All,
    /// Those of [`Config::light_group`]
    Group,
    None,
}

/// How often the system page measures, ms
pub const REFRESH: [u32; 4] = [500, 1000, 2000, 5000];

/// What is saved for one fan header.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FanSetting {
    /// Is it a pump? The choice of the user, for headers that can have one
    pub pump: Option<bool>,
    pub cfg: Option<FanCfg>,
    /// Raw registers of the chip from before this program changed them
    pub original: Option<Vec<u8>>,
}

/// The settings of all fans under one name. A fan without settings runs the way
/// the BIOS set it up.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile {
    /// Empty for the first one: it is called "Default" in the current language
    name: String,
    pub fans: [Option<FanCfg>; FANS],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    path: PathBuf,
    pub lang: Lang,
    pub theme: Theme,
    /// Closing the window leaves the program running
    pub close_to_tray: bool,
    pub tray: Tray,
    /// Ask for administrator rights at every start, not only when they are needed
    pub ask_admin: bool,
    /// One of [`REFRESH`]
    pub refresh: u32,
    /// The fans get the recommended setting as soon as they can be reached
    pub stock: bool,
    /// Goes on measuring for the graphs while the window is closed
    pub history: bool,
    /// Look for updates once a day
    pub check_updates: bool,
    /// This program switched GCC's fan service off
    pub gcc_off: bool,
    /// This program keeps GCC from starting with Windows
    pub gcc_start_off: bool,
    /// Sudden ends of Windows up to this moment are not shown: they were read, or
    /// happened before the first start of this program
    pub crash_seen: u64,
    /// The same for the losses of the WiFi connection, after the list was cleared
    pub drops_seen: u64,
    /// Connect again when the WiFi is stuck, and when that was done
    pub wifi_repair: bool,
    pub repairs: Vec<Repair>,
    /// Tell about new devices in the home network, and those that are known: the
    /// router first
    pub device_alert: bool,
    pub devices: Vec<Mac>,
    /// Keep the WiFi in its low-latency mode
    pub wifi_game: bool,
    /// Look at the health of the drives once a day
    pub disk_watch: bool,
    /// Last successful check, Unix seconds
    pub last_check: u64,
    /// The update that was last reported
    pub notified: String,
    /// The drive problem that was last reported
    pub disk_alert: String,
    /// The hint about the tray was shown
    pub tray_hint: bool,
    /// The board these fan settings were made on
    pub board: String,
    /// The BIOS version the `original` registers belong to
    pub bios: String,
    pub fans: [FanSetting; FANS],
    /// Never empty; the first one always stays
    pub profiles: Vec<Profile>,
    /// The profile in use. The fans may have been changed since.
    pub profile: usize,
    /// Lights by [`crate::hw::rgb::Zone::key`]
    pub lights: BTreeMap<u8, Light>,
    pub light_sync: Together,
    /// Keys of the zones that share one light
    pub light_group: BTreeSet<u8>,
}

impl Config {
    pub fn new(path: PathBuf) -> Config {
        Config {
            path,
            lang: Lang::Auto,
            theme: Theme::Auto,
            close_to_tray: true,
            tray: Tray::Logo,
            ask_admin: true,
            refresh: 1000,
            stock: false,
            history: false,
            check_updates: true,
            gcc_off: false,
            gcc_start_off: false,
            crash_seen: 0,
            drops_seen: 0,
            wifi_repair: false,
            repairs: Vec::new(),
            device_alert: false,
            devices: Vec::new(),
            wifi_game: false,
            disk_watch: true,
            last_check: 0,
            notified: String::new(),
            disk_alert: String::new(),
            tray_hint: false,
            board: String::new(),
            bios: String::new(),
            fans: Default::default(),
            profiles: vec![Profile::default()],
            profile: 0,
            lights: BTreeMap::new(),
            light_sync: Together::All,
            light_group: BTreeSet::new(),
        }
    }

    pub fn load() -> Config {
        let mut c = Config::new(given_path().unwrap_or_else(default_path));
        if let Ok(text) = fs::read(&c.path) {
            c.parse(&String::from_utf8_lossy(&text));
        }
        c
    }

    /// Arguments that open the program with the same settings file. The copy that
    /// starts with Windows is in another folder and would not find the file next
    /// to a portable one.
    pub fn arguments(&self, mode: &str) -> String {
        if self.path == roaming_path() { mode.into() } else { format!("{mode} --config \"{}\"", self.path.display()) }
    }

    /// Fan settings and original registers belong to one board. When the drive
    /// moves to another computer they must not be written there.
    pub fn use_on(&mut self, model: &str) {
        if !self.board.is_empty() && self.board != model {
            self.fans = Default::default();
            self.profiles = vec![Profile::default()];
            self.profile = 0;
            self.bios.clear();
        }
        self.board = model.to_string();
    }

    // ------------------------------------------------------------ profiles

    /// Settings of the fans right now, saved in a profile or not.
    pub fn fans_now(&self) -> [Option<FanCfg>; FANS] {
        std::array::from_fn(|ch| self.fans[ch].cfg)
    }

    /// The fans were changed since the profile was saved.
    pub fn profile_changed(&self) -> bool {
        self.profiles[self.profile].fans != self.fans_now()
    }

    pub fn profile_name(&self, n: usize) -> String {
        match self.profiles.get(n) {
            Some(p) if !p.name.is_empty() => p.name.clone(),
            _ if n == 0 => t!("Varsayılan", "Default").into(),
            _ => format!("{} {}", t!("Profil", "Profile"), n + 1),
        }
    }

    pub fn profile_names(&self) -> Vec<String> {
        (0..self.profiles.len()).map(|n| self.profile_name(n)).collect()
    }

    /// Saves the current settings as a new profile and makes it the active one.
    pub fn add_profile(&mut self, name: &str) {
        if self.profiles.len() < PROFILES_MAX {
            let name = self.free_name(name, usize::MAX);
            self.profiles.push(Profile { name, fans: self.fans_now() });
            self.profile = self.profiles.len() - 1;
        }
    }

    /// "New fan profile 1", with the first number that is free
    pub fn new_name(&self) -> String {
        let base = t!("Yeni fan profili", "New fan profile");
        let names = self.profile_names();
        (1..).map(|n| format!("{base} {n}")).find(|s| !names.contains(s)).unwrap_or_default()
    }

    /// The first profile keeps its name.
    pub fn rename_profile(&mut self, n: usize, name: &str) {
        if (1..self.profiles.len()).contains(&n) {
            self.profiles[n].name = self.free_name(name, n);
        }
    }

    /// A name no other profile has, whatever was typed.
    pub fn free_name(&self, wanted: &str, own: usize) -> String {
        let clean: String = wanted.chars().filter(|c| !c.is_control()).collect();
        let mut base: String = clean.trim().chars().take(NAME_MAX).collect();
        if base.trim().is_empty() {
            base = t!("Profil", "Profile").into();
        }
        let base = base.trim();
        let taken = |s: &str| (0..self.profiles.len()).any(|i| i != own && self.profile_name(i) == s);
        let numbered = (2..).map(|k| {
            let end = format!(" {k}");
            let room = NAME_MAX - end.chars().count();
            base.chars().take(room).collect::<String>().trim_end().to_string() + &end
        });
        std::iter::once(base.to_string()).chain(numbered).find(|s| !taken(s)).unwrap_or_default()
    }

    pub fn dir(&self) -> &Path {
        self.path.parent().unwrap_or(Path::new("."))
    }

    /// What the header is for: the choice of the user or the default of the board.
    pub fn role(&self, ch: usize, default: Role) -> Role {
        match (default, self.fans[ch].pump) {
            // A fan on the second CPU header cools the processor, too.
            (Role::Pump, Some(false)) => {
                if ch == 4 {
                    Role::Cpu
                } else {
                    Role::Case
                }
            }
            _ => default,
        }
    }

    pub fn parse(&mut self, text: &str) {
        let mut section = String::new();
        self.profiles.clear();
        for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
            if line.starts_with([';', '#']) {
                continue;
            }
            if let Some(name) = line.strip_prefix('[') {
                section = name.trim_end_matches(']').trim().to_ascii_lowercase();
            } else if let Some((key, value)) = line.split_once('=') {
                self.set(&section, key.trim(), value.trim());
            }
        }
        for f in &mut self.fans {
            if let Some(cfg) = &mut f.cfg {
                cfg.curve.sanitize(0);
            }
        }
        for cfg in self.profiles.iter_mut().flat_map(|p| p.fans.iter_mut().flatten()) {
            cfg.curve.sanitize(0);
        }
        if self.profiles.is_empty() {
            // Settings from before there were profiles become the first one.
            self.profiles.push(Profile { name: String::new(), fans: self.fans_now() });
        }
        self.profile = self.profile.min(self.profiles.len() - 1);
    }

    fn set(&mut self, section: &str, key: &str, value: &str) {
        let on = value == "1";
        match (section, key) {
            ("app", "lang") => {
                self.lang = Lang::from_code(value);
            }
            ("app", "theme") => {
                self.theme = match value {
                    "dark" => Theme::Dark,
                    "light" => Theme::Light,
                    _ => Theme::Auto,
                }
            }
            ("app", "close_to_tray") => self.close_to_tray = on,
            ("app", "tray") => {
                self.tray = match value {
                    "heat" => Tray::Heat,
                    "hidden" => Tray::Hidden,
                    _ => Tray::Logo,
                }
            }
            ("app", "ask_admin") => self.ask_admin = on,
            ("app", "history") => self.history = on,
            ("app", "stock") => self.stock = on,
            ("app", "refresh") => {
                let ms = value.parse().unwrap_or(0);
                self.refresh = if REFRESH.contains(&ms) { ms } else { 1000 };
            }
            ("app", "light_sync") => {
                self.light_sync = match value {
                    "group" => Together::Group,
                    "none" => Together::None,
                    _ => Together::All,
                }
            }
            ("app", "light_group") => {
                let keys = value.split(',').filter_map(|k| k.trim().parse().ok());
                self.light_group = keys.filter(|&k| usize::from(k) < KEYS).collect();
            }
            ("app", "check_updates") => self.check_updates = on,
            ("app", "gcc_off") => self.gcc_off = on,
            ("app", "gcc_start_off") => self.gcc_start_off = on,
            ("app", "crash_seen") => self.crash_seen = value.parse().unwrap_or(0),
            ("app", "drops_seen") => self.drops_seen = value.parse().unwrap_or(0),
            ("app", "wifi_game") => self.wifi_game = on,
            ("app", "wifi_repair") => self.wifi_repair = on,
            ("app", "repairs") => self.repairs = value.split(',').filter_map(Repair::from).take(REPAIRS_MAX).collect(),
            ("app", "device_alert") => self.device_alert = on,
            ("app", "devices") => self.devices = value.split(',').filter_map(mac_from).take(200).collect(),
            ("app", "disk_watch") => self.disk_watch = on,
            ("app", "disk_alert") => self.disk_alert = value.chars().take(200).collect(),
            ("app", "last_check") => self.last_check = value.parse().unwrap_or(0),
            ("app", "notified") => self.notified = value.chars().take(400).collect(),
            ("app", "tray_hint") => self.tray_hint = on,
            ("app", "board") => self.board = value.chars().take(80).collect(),
            ("app", "profile") => self.profile = value.parse().unwrap_or(0),
            ("app", "bios") => self.bios = value.chars().take(40).collect(),
            _ => {
                let Some((kind, n)) = section.split_once('.') else { return };
                let Ok(n) = n.parse::<usize>() else { return };
                match kind {
                    "fan" if n < FANS => self.set_fan(n, key, value),
                    "profile" if n < PROFILES_MAX => self.set_profile(n, key, value),
                    "light" if n < KEYS => {
                        let light = self.lights.entry(n as u8).or_default();
                        set_light(light, key, value);
                    }
                    _ => {}
                }
            }
        }
    }

    fn set_fan(&mut self, n: usize, key: &str, value: &str) {
        let f = &mut self.fans[n];
        match key {
            "pump" => f.pump = Some(value == "1"),
            "original" => f.original = unhex(value).filter(|b| b.len() <= 64),
            // The three parts are one line; if one is missing or damaged, none is used.
            "curve" => f.cfg = parse_fan(value),
            _ => {}
        }
    }

    fn set_profile(&mut self, n: usize, key: &str, value: &str) {
        if self.profiles.len() <= n {
            self.profiles.resize_with(n + 1, Profile::default);
        }
        let p = &mut self.profiles[n];
        if key == "name" {
            p.name = value.chars().take(NAME_MAX).collect();
        } else if let Some(ch) = key.strip_prefix("fan.").and_then(|k| k.parse::<usize>().ok()).filter(|&k| k < FANS) {
            p.fans[ch] = parse_fan(value);
        }
    }

    pub fn save(&self) -> io::Result<()> {
        fs::create_dir_all(self.dir())?;
        // Written next to it first, then swapped: not even a power cut damages the file.
        let tmp = self.path.with_extension("tmp");
        fs::write(&tmp, self.text())?;
        fs::rename(&tmp, &self.path)
    }

    /// Deletes the settings file and what else the program wrote next to it.
    /// Anything unknown in the folder stays, and the folder with it.
    pub fn delete(&self) {
        for name in [self.path.clone(), self.path.with_extension("tmp"), self.dir().join("crash.log")] {
            let _ = fs::remove_file(name);
        }
        let _ = fs::remove_dir(self.dir());
    }

    pub fn text(&self) -> String {
        let mut s = String::from("; GCC LITE\r\n[app]\r\n");
        let theme = match self.theme {
            Theme::Auto => "auto",
            Theme::Dark => "dark",
            Theme::Light => "light",
        };
        let line = |s: &mut String, k: &str, v: &str| {
            let clean: String = v.chars().filter(|c| !c.is_control()).collect();
            let _ = write!(s, "{k}={clean}\r\n");
        };
        line(&mut s, "lang", self.lang.code());
        line(&mut s, "theme", theme);
        line(&mut s, "close_to_tray", flag(self.close_to_tray));
        let tray = match self.tray {
            Tray::Logo => "logo",
            Tray::Heat => "heat",
            Tray::Hidden => "hidden",
        };
        line(&mut s, "tray", tray);
        line(&mut s, "ask_admin", flag(self.ask_admin));
        line(&mut s, "refresh", &self.refresh.to_string());
        line(&mut s, "history", flag(self.history));
        if self.stock {
            line(&mut s, "stock", "1");
        }
        let sync = match self.light_sync {
            Together::All => "all",
            Together::Group => "group",
            Together::None => "none",
        };
        line(&mut s, "light_sync", sync);
        let group: Vec<String> = self.light_group.iter().map(u8::to_string).collect();
        line(&mut s, "light_group", &group.join(","));
        line(&mut s, "check_updates", flag(self.check_updates));
        line(&mut s, "gcc_off", flag(self.gcc_off));
        line(&mut s, "gcc_start_off", flag(self.gcc_start_off));
        line(&mut s, "crash_seen", &self.crash_seen.to_string());
        line(&mut s, "drops_seen", &self.drops_seen.to_string());
        line(&mut s, "wifi_game", flag(self.wifi_game));
        line(&mut s, "wifi_repair", flag(self.wifi_repair));
        if !self.repairs.is_empty() {
            line(&mut s, "repairs", &self.repairs.iter().map(Repair::text).collect::<Vec<_>>().join(","));
        }
        line(&mut s, "device_alert", flag(self.device_alert));
        if !self.devices.is_empty() {
            line(&mut s, "devices", &self.devices.iter().map(mac_text).collect::<Vec<_>>().join(","));
        }
        line(&mut s, "disk_watch", flag(self.disk_watch));
        line(&mut s, "last_check", &self.last_check.to_string());
        line(&mut s, "notified", &self.notified);
        line(&mut s, "disk_alert", &self.disk_alert);
        line(&mut s, "tray_hint", flag(self.tray_hint));
        line(&mut s, "board", &self.board);
        line(&mut s, "bios", &self.bios);
        line(&mut s, "profile", &self.profile.to_string());
        for (i, f) in self.fans.iter().enumerate().filter(|(_, f)| **f != FanSetting::default()) {
            let _ = write!(s, "\r\n[fan.{i}]\r\n");
            if let Some(p) = f.pump {
                line(&mut s, "pump", flag(p));
            }
            if let Some(c) = &f.cfg {
                line(&mut s, "curve", &fan_text(c));
            }
            if let Some(o) = &f.original {
                line(&mut s, "original", &o.iter().map(|b| format!("{b:02x}")).collect::<String>());
            }
        }
        for (i, p) in self.profiles.iter().enumerate() {
            let _ = write!(s, "\r\n[profile.{i}]\r\n");
            line(&mut s, "name", &p.name);
            for (ch, c) in p.fans.iter().enumerate().filter_map(|(ch, c)| Some((ch, c.as_ref()?))) {
                line(&mut s, &format!("fan.{ch}"), &fan_text(c));
            }
        }
        for (div, l) in &self.lights {
            let _ = write!(s, "\r\n[light.{div}]\r\n");
            line(&mut s, "effect", l.effect.key());
            line(&mut s, "color", &format!("{:06X}", l.color));
            line(&mut s, "brightness", &l.brightness.to_string());
            line(&mut s, "speed", &l.speed.to_string());
        }
        s
    }
}

fn flag(v: bool) -> &'static str {
    if v { "1" } else { "0" }
}

/// `source delay temperature:power … [stop:temperature]`
fn fan_text(c: &FanCfg) -> String {
    let mut s = format!("{} {}", c.source, c.hyst);
    for p in c.curve.0 {
        let _ = write!(s, " {}:{}", p.t, p.pwm);
    }
    if let Some(t) = c.stop {
        let _ = write!(s, " stop:{t}");
    }
    s
}

fn parse_fan(value: &str) -> Option<FanCfg> {
    let (value, stop) = match value.split_once("stop:") {
        Some((curve, t)) => (curve, Some(t.trim().parse::<u8>().ok()?.clamp(STOP_MIN, STOP_MAX))),
        None => (value, None),
    };
    let mut parts = value.split_whitespace();
    let source = parts.next()?.parse().ok().filter(|&s| s < 16)?;
    let hyst = parts.next()?.parse::<u8>().ok()?.min(MAX_HYST);
    let points: Vec<Point> = parts
        .map(|p| {
            let (t, pwm) = p.split_once(':')?;
            Some(Point { t: t.parse().ok()?, pwm: pwm.parse().ok()? })
        })
        .collect::<Option<_>>()?;
    let points: [Point; POINTS] = points.try_into().ok()?;
    Some(FanCfg { source, hyst, curve: Curve(points), stop })
}

fn set_light(l: &mut Light, key: &str, value: &str) {
    let level = || value.parse::<u8>().unwrap_or(5).min(LEVEL_MAX);
    match key {
        "effect" => l.effect = Effect::from_key(value).unwrap_or_default(),
        "color" => l.color = u32::from_str_radix(value, 16).unwrap_or(0xFF_FFFF) & 0xFF_FFFF,
        "brightness" => l.brightness = level(),
        "speed" => l.speed = level(),
        _ => {}
    }
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.is_empty() || !s.len().is_multiple_of(2) || !s.is_ascii() {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

fn default_path() -> PathBuf {
    let portable = crate::win::exe_path().with_file_name(FILE);
    if portable.is_file() {
        return portable;
    }
    roaming_path()
}

fn roaming_path() -> PathBuf {
    let base = env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(env::temp_dir);
    base.join(crate::NAME).join(FILE)
}

/// The settings file given with `--config "path"`.
fn given_path() -> Option<PathBuf> {
    let mut args = env::args_os().skip(1);
    args.find(|a| a == "--config")?;
    std::path::absolute(args.next()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hw::curve::Preset;

    #[test]
    fn settings_of_another_board_are_not_used() {
        let mut c = Config::new(PathBuf::from("x.ini"));
        c.fans[1].original = Some(vec![1]);
        c.fans[1].cfg = Some(FanCfg { source: 2, hyst: 3, curve: Curve::full(), stop: None });
        c.use_on("X870 AORUS ELITE WIFI7 ICE");
        assert!(c.fans[1].cfg.is_some(), "settings from before the name was stored");
        c.use_on("X870 AORUS ELITE WIFI7 ICE");
        assert!(c.fans[1].cfg.is_some());
        c.use_on("B650M DS3H");
        assert_eq!(c.fans, <[FanSetting; FANS]>::default());
        assert_eq!((c.profiles.len(), c.profile, c.profile_changed()), (1, 0, false));
        assert_eq!((c.board.as_str(), c.bios.as_str()), ("B650M DS3H", ""));
    }

    #[test]
    fn only_a_portable_file_is_passed_on() {
        assert_eq!(Config::new(roaming_path()).arguments("--tray"), "--tray");
        let c = Config::new(PathBuf::from(r"D:\Tools & Games\gcc-lite.ini"));
        assert_eq!(c.arguments("--apply"), r#"--apply --config "D:\Tools & Games\gcc-lite.ini""#);
    }

    fn sample() -> Config {
        let mut c = Config::new(PathBuf::from("x.ini"));
        c.lang = Lang::English;
        c.theme = Theme::Light;
        c.close_to_tray = false;
        (c.tray, c.ask_admin, c.refresh, c.history, c.stock) = (Tray::Heat, false, 5000, true, true);
        (c.light_sync, c.light_group) = (Together::Group, BTreeSet::from([5, 6]));
        c.last_check = 1_798_000_000;
        c.notified = "BIOS F13".into();
        c.tray_hint = true;
        c.bios = "F13e".into();
        (c.wifi_repair, c.device_alert, c.gcc_start_off, c.crash_seen) = (true, true, true, 134_000_000);
        c.drops_seen = 135_000_000;
        c.repairs = vec![Repair { at: 134_000_000, back: Some(6) }, Repair { at: 135_000_000, back: None }];
        c.devices = vec![[4, 0, 0, 0, 0, 1], [0xDE, 1, 2, 3, 4, 5]];
        let curve = Curve::preset(Preset::Silent, Role::Case);
        c.fans[1].cfg = Some(FanCfg { source: 2, hyst: 4, curve, stop: Some(45) });
        c.fans[2].cfg = Some(FanCfg { source: 0, hyst: 3, curve, stop: None });
        c.fans[1].original = Some(vec![0, 0x7F, 0xFF]);
        c.fans[4].pump = Some(false);
        c.lights.insert(2, Light { effect: Effect::Cycle, color: 0xFF5A00, brightness: 8, speed: 3 });
        c.add_profile("Oyun = [hızlı]; #1");
        c.fans[2].cfg = None;
        c
    }

    #[test]
    fn round_trip() {
        let c = sample();
        let mut d = Config::new(PathBuf::from("x.ini"));
        d.parse(&c.text());
        assert_eq!(c, d);
    }

    #[test]
    fn the_settings_so_far_become_the_first_profile() {
        let mut c = Config::new(PathBuf::from("x.ini"));
        let old = "[fan.1]\ncurve=0 1 19:48 30:51 40:51 46:77 60:102 65:153 70:255\n[fan.4]\npump=1\n";
        c.parse(old);
        assert_eq!((c.profiles.len(), c.profile), (1, 0));
        assert!(c.profiles[0].fans[1].is_some() && c.profiles[0].fans[0].is_none());
        assert!(!c.profile_changed());
        // A change is not in the profile until it is saved there.
        c.fans[1].cfg = None;
        assert!(c.profile_changed());
        let mut d = Config::new(PathBuf::from("x.ini"));
        d.parse(&c.text());
        assert!(d.profile_changed() && d == c);
    }

    #[test]
    fn profiles_have_different_names() {
        let mut c = Config::new(PathBuf::from("x.ini"));
        let first = c.profile_name(0);
        for name in ["Gece", "Gece", " Gece\r\n", "", "   ", &first, &"ş".repeat(60), &"ş".repeat(60)] {
            c.add_profile(name);
        }
        let mut names = c.profile_names();
        assert_eq!(names[1..4], ["Gece", "Gece 2", "Gece 3"]);
        assert!(names.iter().all(|n| (1..=NAME_MAX).contains(&n.chars().count()) && n.trim() == n), "{names:?}");
        c.rename_profile(2, "Gece 2");
        assert_eq!(c.profile_name(2), "Gece 2", "its own name is free");
        c.rename_profile(2, "Gece");
        assert_eq!(c.profile_name(2), "Gece 2");
        c.rename_profile(0, "x");
        assert_eq!(c.profile_name(0), first);
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 9);
        c.add_profile("on");
        c.add_profile("on bir");
        assert_eq!((c.profiles.len(), c.profile), (PROFILES_MAX, PROFILES_MAX - 1));
    }

    #[test]
    fn broken_files_never_produce_unsafe_values() {
        let mut c = Config::new(PathBuf::from("x.ini"));
        c.parse(
            "\u{feff}[fan.1]\ncurve=2 99 90:10 20:200 5:0 6:0 7:0 8:0 9:1\n\
             [fan.2]\ncurve=2 3 20:50\n[fan.3]\ncurve=2 3 a:b\n[fan.99]\ncurve=1\n[fan.x]\npump=1\n\
             [fan.4]\noriginal=0g\n[light.2]\neffect=uçan\ncolor=zzzzzz\nbrightness=250\nspeed=-4\n\
             [light.77]\neffect=off\nsaçma satır\n[app\nlang=??\n=\nrefresh=1\ntray=\nlight_group=5,x,300,77,\n",
        );
        let f = c.fans[1].cfg.unwrap();
        assert_eq!(f.hyst, MAX_HYST);
        assert!(f.curve.is_sane(0));
        assert_eq!(f.curve.0[POINTS - 1].pwm, 255);
        assert!(c.fans[2].cfg.is_none() && c.fans[3].cfg.is_none());
        assert!(c.fans[4].original.is_none());
        assert_eq!(c.lights.len(), 1);
        let l = c.lights[&2];
        assert_eq!((l.effect, l.brightness, l.speed), (Effect::Static, LEVEL_MAX, 5));
        assert_eq!((c.lang, c.refresh, c.tray), (Lang::Auto, 1000, Tray::Logo));
        assert_eq!(c.light_group, BTreeSet::from([5]));
        c.parse("[app]\nprofile=9\n[profile.2]\nfan.1=2 99 90:10 20:200 5:0 6:0 7:0 8:0 9:1\nfan.77=1\n[profile.99]\nname=x");
        assert_eq!((c.profiles.len(), c.profile), (3, 2));
        assert!(c.profiles[2].fans[1].unwrap().curve.is_sane(0));
        assert_ne!(c.profile_name(1), c.profile_name(2));
    }

    #[test]
    fn values_cannot_break_out_of_their_line() {
        let mut c = sample();
        c.notified = "a\r\n[fan.0]\r\npump=0".into();
        let mut d = Config::new(PathBuf::from("x.ini"));
        d.parse(&c.text());
        assert_eq!(d.fans[0].pump, None);
    }

    #[test]
    fn pump_headers_need_an_explicit_choice() {
        let mut c = Config::new(PathBuf::from("x.ini"));
        assert_eq!(c.role(4, Role::Pump), Role::Pump);
        c.fans[4].pump = Some(false);
        c.fans[6].pump = Some(false);
        c.fans[0].pump = Some(false);
        assert_eq!(c.role(4, Role::Pump), Role::Cpu);
        assert_eq!(c.role(6, Role::Pump), Role::Case);
        assert_eq!(c.role(0, Role::Cpu), Role::Cpu, "the CPU fan always has a lowest speed");
    }

    #[test]
    fn saving_replaces_the_file() {
        let dir = env::temp_dir().join(format!("gcc-lite-test-{}", std::process::id()));
        let mut c = sample();
        c.path = dir.join("gcc-lite.ini");
        c.save().unwrap();
        c.theme = Theme::Dark;
        c.save().unwrap();
        let mut d = Config::new(c.path.clone());
        d.parse(&fs::read_to_string(&c.path).unwrap());
        assert_eq!(c, d);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "no temporary file may stay behind");
        let own = dir.join("notes.txt");
        fs::write(&own, "x").unwrap();
        c.delete();
        assert!(!c.path.exists() && own.exists(), "only our own files are deleted");
        fs::remove_file(own).unwrap();
        c.delete();
        assert!(!dir.exists());
    }
}
