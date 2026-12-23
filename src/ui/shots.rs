//! Draws the pages with sample data and without a window. This checks that every
//! page can be drawn in every state, and makes the pictures for the documentation:
//! `GCC_LITE_SHOTS=folder cargo test -- --ignored pictures`

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::gfx::Canvas;
use super::kit::{Input, Key};
use super::pages::profiles;
use super::*;
use crate::config::{NAME_MAX, PROFILES_MAX};
use crate::disk::{Amount, Bus, Disk, Health, Kind, Problem, Record, Volume};
use crate::hw::board::FANS;
use crate::hw::curve::{Curve, FanCfg, Preset, Role, STOP_MAX, STOP_MIN};
use crate::hw::fan::Hardware;
use crate::hw::rgb::{Chip, Effect};
use crate::hw::zones;
use crate::lang::{self, Lang};
use crate::memory::{Module, Program, Slot, Usage};
use crate::net::bios::{Finding, Verdict, Version, Why};
use crate::net::date::Date;
use crate::net::drivers::{Item, Status as News};
use crate::net::http::NetError;
use crate::net::updates::Report;
use crate::net::wlan::Link;
use crate::service::Service;
use crate::system::Load;
use crate::worker::{Change, HISTORY, Status};

fn item(name: &str, have: Option<&str>, latest: &str, status: News) -> Item {
    Item {
        name: name.into(),
        installed: have.map(String::from),
        running: have.is_none().then(|| "10.0.26100.1".into()),
        latest: latest.into(),
        url: Some("https://mb.download.gigabyte.com/".into()),
        status,
    }
}

fn finding(verdict: Verdict) -> Finding {
    let version = |name: &str, y, m, d| Version { name: name.into(), date: Date::new(y, m, d) };
    Finding {
        installed: version("F12", 2026, 5, 12),
        latest: Some(version("F13", 2026, 12, 10)),
        verdict,
        file: Some("/FileList/BIOS/mb_bios_x870-aorus-elite-wifi7-ice_8arpl327_f13.zip".into()),
        unlisted: true,
    }
}

/// Reads the hardware into the state the way the worker does.
fn connect(a: &mut App, hw: Hardware) {
    let s = &mut a.hw;
    s.status = Status::Ready;
    s.labels = Some(hw.labels);
    s.chips = hw.chip_names();
    s.channels = hw.channels();
    s.missing = hw.missing();
    for ch in hw.channels() {
        s.fans[ch] = hw.config(ch).ok();
        s.originals[ch] = hw.snapshot(ch).ok();
        s.sources[ch] = hw.sources(ch);
        a.cfg.fans[ch].original = hw.snapshot(ch).ok();
    }
    s.sample = hw.sample().ok();
    for i in 0..HISTORY {
        let mut t = s.sample.unwrap().temps;
        let x = i as f32;
        t[2] = Some((47.0 + 6.0 * (x / 9.0).sin() * (x / 41.0).cos() + 3.0 * (x / 3.7).sin()) as i16);
        s.history.push_back(t);
    }
}

/// The program, filled with registers of a real board and sample values.
pub fn demo() -> App {
    let mut a = App::new(Config::new(PathBuf::from("x.ini")));
    a.board = Board {
        maker: "Gigabyte Technology Co., Ltd.".into(),
        model: "X870 AORUS ELITE WIFI7 ICE".into(),
        bios: "F12".into(),
        ..Board::default()
    };
    a.layout = zones::layout(&a.board.model, Some(0x0140_01DF), Some(Chip::It5711));
    a.cpu = "AMD Ryzen 7 9700X".into();
    a.elevated = true;
    connect(&mut a, Hardware::fake());
    a.updates.report = Some(Report {
        bios: Ok(Some(finding(Verdict::Newer))),
        drivers: Ok(vec![
            item("Realtek 8922 WIFI Driver", Some("6102.20.110.0"), "6102.24.143.0", News::Newer),
            item("AMD Chipset Driver", Some("8.11.26.148"), "8.09.10.2141", News::Current),
            item("Realtek LAN Driver for gigabit(Windows 11)", Some("11.29.50.0202"), "11.29.50.0202", News::Current),
            item("Realtek 8922 Bluetooth driver", Some("18.4032.2510.0901"), "18.4032.2510.0901", News::Current),
            item("Realtek ACX driver for LE Audio", None, "2.0.11.0", News::NotInstalled),
        ]),
        app: Ok(None),
    });
    a.disks.list = Some(drives());
    a.memory.slots = Some(modules());
    for i in 0..70 {
        let used = 9.1 + (i as f64 / 9.0).sin() * 0.5 + if i > 40 { 1.4 } else { 0.0 };
        let gb = |n: f64| (n * (1u64 << 30) as f64) as u64;
        let top = [("chrome", 24, 1.61), ("Game", 1, 1.35), ("Memory Compression", 1, 0.62), ("Discord", 6, 0.41)];
        let more = [("explorer", 1, 0.19), ("steamwebhelper", 7, 0.17), ("svchost", 84, 0.15), ("dwm", 1, 0.09)];
        let program = |(name, processes, n): (&str, u32, f64)| Program { name: name.into(), processes, bytes: gb(n) };
        a.memory.push(Usage { total: gb(31.1), used: gb(used) }, top.into_iter().chain(more).map(program).collect());
    }
    a.wifi.looked = true;
    a.wifi.adapter = Some("Realtek 8922AE WiFi 7 PCI-E NIC".into());
    a.wifi.link = Some(Link { ssid: t!("EvAgi", "HomeNet").into(), mbps: 2401, channel: 36, band: 5.0, generation: 6 });
    for i in 0..100 {
        let v = -52.0 + 6.0 * (i as f32 / 11.0).sin() + 2.0 * (i as f32 / 2.3).sin();
        a.wifi.push(Some(v as i32), 0);
    }
    a.now = 1300;
    a
}

fn drives() -> Vec<Disk> {
    let volume = |letter, total: u64, free: u64| Volume { letter, space: Some((total << 30, free << 30)) };
    let record = |id, name, level, amount| Record { id, name, level, amount, alert: false };
    use Amount::*;
    vec![
        Disk {
            number: 1,
            model: "Lexar SSD NM990 1TB".into(),
            firmware: "GTd2aeeb".into(),
            bus: Bus::Nvme,
            kind: Kind::Ssd,
            size: 1_024_209_543_168,
            volumes: vec![volume('C', 953, 477)],
            asleep: false,
            temp: Some(43),
            limit: Some(90),
            health: Some(Health {
                life: Some(100),
                written: Some(4_632_456_704_000),
                hours: Some(269),
                starts: Some(33),
                records: vec![
                    record(None, ("Kritik uyarı", "Critical warning"), None, Count(0)),
                    record(None, ("Sıcaklık", "Temperature"), None, Celsius(43)),
                    record(None, ("Yedek hücre", "Available spare"), None, Percent(100)),
                    record(None, ("Yedek hücre sınırı", "Spare limit"), None, Percent(10)),
                    record(None, ("Kullanılan ömür", "Life used"), None, Percent(0)),
                    record(None, ("Okunan veri", "Data read"), None, Bytes(10_343_917_056_000)),
                    record(None, ("Yazılan veri", "Data written"), None, Bytes(4_632_456_704_000)),
                    record(None, ("Okuma komutu", "Read commands"), None, Count(114_649_459)),
                    record(None, ("Yazma komutu", "Write commands"), None, Count(64_157_697)),
                    record(None, ("Meşgul süre", "Busy time"), None, Minutes(2171)),
                    record(None, ("Açılış sayısı", "Power cycles"), None, Count(33)),
                    record(None, ("Çalışma süresi", "Power-on time"), None, Hours(269)),
                    record(None, ("Beklenmedik kapanma", "Unsafe shutdowns"), None, Count(3)),
                ],
                ..Health::default()
            }),
        },
        Disk {
            number: 0,
            model: "ST2000DM008-2FR102".into(),
            firmware: "0001".into(),
            bus: Bus::Sata,
            kind: Kind::Hdd,
            size: 2_000_398_934_016,
            volumes: vec![volume('D', 1863, 74)],
            asleep: false,
            temp: Some(36),
            limit: Some(60),
            health: Some(Health {
                hours: Some(18_422),
                starts: Some(2277),
                records: vec![
                    record(Some(1), ("Okuma hata oranı", "Read error rate"), Some((82, 64)), Packed(0x0000_0A3F_21D4)),
                    record(Some(5), ("Yeri değiştirilen sektör", "Reallocated sectors"), Some((100, 100)), Count(0)),
                    record(Some(9), ("Çalışma süresi", "Power-on time"), Some((79, 79)), Hours(18_422)),
                    record(Some(12), ("Açılış sayısı", "Power cycles"), Some((98, 98)), Count(2277)),
                    record(Some(194), ("Sıcaklık", "Temperature"), Some((36, 49)), Celsius(36)),
                    record(Some(197), ("Bekleyen bozuk sektör", "Pending bad sectors"), Some((100, 100)), Count(0)),
                    record(Some(199), ("Kablo ve bağlantı hatası", "Cable (CRC) errors"), Some((200, 200)), Count(0)),
                ],
                ..Health::default()
            }),
        },
        Disk {
            number: 2,
            model: "WD Elements 2621".into(),
            firmware: "1026".into(),
            bus: Bus::Usb,
            kind: Kind::Unknown,
            size: 1_000_170_586_112,
            volumes: vec![volume('E', 931, 640)],
            asleep: false,
            temp: None,
            limit: None,
            health: None,
        },
    ]
}

fn modules() -> Vec<Slot> {
    let slot = |name: &str, channel, full: bool| Slot {
        name: name.into(),
        channel: Some(channel),
        module: full.then(|| Module {
            megabytes: 16384,
            kind: "DDR5",
            maker: "G.Skill".into(),
            part: "F5-6000J3038F16G".into(),
            speed: 6000,
            rated: 6000,
            volts: 1.35,
        }),
    };
    vec![slot("A1", 0, false), slot("A2", 0, true), slot("B1", 1, false), slot("B2", 1, true)]
}

/// The same chips on a GIGABYTE board the program does not know.
fn unknown_board(a: &mut App) {
    a.board = Board { maker: "Gigabyte".into(), model: "B650M DS3H".into(), bios: "F30".into(), ..Board::default() };
    a.layout = zones::layout(&a.board.model, None, Some(Chip::It5702));
    a.lights = lights::View::new(&a.cfg, a.layout.zones);
    a.hw = State::default();
    connect(a, Hardware::fake_unknown());
    a.fans.selected = usize::MAX;
}

/// A board with fans on all three chips; two headers do not answer.
fn big_board(a: &mut App) {
    a.board =
        Board { maker: "Gigabyte".into(), model: "X670E AORUS XTREME".into(), bios: "F30".into(), ..Board::default() };
    a.hw = State::default();
    connect(a, Hardware::fake_big());
    a.layout = zones::layout("X870E AORUS XTREME", Some(9 << 20), Some(Chip::It5711));
    a.hw.sample.as_mut().unwrap().rpm = [1105, 890, 912, 0, 2650, 1320, 884, 0, 1010, 1480, 0, 0, 0];
    a.fans.selected = usize::MAX;
}

/// Runs the compass to its end with these four signals.
fn finish_compass(a: &mut App, signals: [i32; 4]) {
    let c = &mut a.wifi.compass;
    c.start();
    let mut now = 0;
    for s in signals {
        c.ready(now);
        while !c.feed(now, Some(s)) {
            now += 250;
        }
    }
}

/// A minute of pings. Every `spike`th one of the WiFi is slow, 0 for none.
fn ping(a: &mut App, spike: usize) {
    a.wifi.testing = true;
    for i in 0..220 {
        let x = i as f32;
        let bad = spike > 0 && i % spike == 0;
        let near = 2.6 + (x / 5.0).sin() * 0.7 + (x * 1.7).sin().abs() + if bad { 55.0 + 20.0 * x.sin() } else { 0.0 };
        a.wifi.latency.router.push((spike == 0 || i % 53 != 0).then_some(near));
        a.wifi.latency.internet.push(Some(near + 13.0 + (x * 0.9).cos() * 1.5));
    }
}

pub fn render(a: &mut App, w: i32, h: i32, scale: f32) {
    a.canvas = Canvas::new(w, h, scale);
    a.frame(Input::default());
}

pub fn save(c: &mut Canvas, dir: &Path, name: &str) {
    let (w, h) = (c.width, c.height);
    let mut b = Vec::new();
    b.extend_from_slice(b"BM");
    b.extend_from_slice(&(54 + w as u32 * h as u32 * 4).to_le_bytes());
    b.extend_from_slice(&[0; 4]);
    for v in [54u32, 40, w as u32, (-h) as u32, 1 | 32 << 16, 0, 0, 2835, 2835, 0, 0] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend(c.pixels().iter().flat_map(|p| p.to_le_bytes()));
    std::fs::write(dir.join(format!("{name}.bmp")), b).unwrap();
}

#[test]
#[ignore = "writes picture files"]
fn pictures() {
    let dir = PathBuf::from(std::env::var("GCC_LITE_SHOTS").expect("GCC_LITE_SHOTS"));
    std::fs::create_dir_all(&dir).unwrap();
    let (w, h) = (1060, 700);
    for (theme, tag) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
        for (lang, l) in [(Lang::Turkish, "tr"), (Lang::English, "en")] {
            lang::set(lang);
            let shot = |name: &str, prepare: &dyn Fn(&mut App)| {
                let mut a = demo();
                a.cfg.theme = theme;
                prepare(&mut a);
                render(&mut a, w, h, 1.0);
                save(a.canvas.as_mut().unwrap(), &dir, &format!("{name}-{tag}-{l}"));
            };
            shot("overview", &|_| {});
            shot("system", &|a| {
                a.cfg.system_tab = true;
                system::tests::fill(a);
            });
            shot("system-empty", &|a| {
                a.cfg.system_tab = true;
                a.elevated = false;
                a.hw = State { status: Status::Failed(HwError::AccessDenied), ..State::default() };
            });
            shot("system-limited", &|a| {
                a.cfg.system_tab = true;
                a.hw = State { status: Status::Failed(HwError::AccessDenied), ..State::default() };
                system::tests::fill(a);
                (a.elevated, a.hw.module_temp) = (false, None);
                let l = a.system.load.clone().unwrap();
                a.now += 1000;
                a.measured(l);
                a.now += 1000;
            });
            shot("fans", &|a| {
                a.page = Page::Fans;
                a.fans.selected = 1;
                let mut c = a.hw.fans[1].unwrap();
                c.curve = Curve::preset(Preset::Silent, Role::Case);
                a.fans.draft[1] = Some(c);
            });
            shot("lighting", &|a| {
                a.page = Page::Lights;
                a.lights.light.effect = Effect::Static;
            });
            shot("drives", &|a| a.page = Page::Disks);
            shot("drives-problem", &|a| {
                a.page = Page::Disks;
                a.disks.selected = Some(0);
                let h = a.disks.list.as_mut().unwrap()[1].health.as_mut().unwrap();
                h.problems.push(Problem::BadSectors(24));
                (h.records[1].alert, h.records[1].amount) = (true, Amount::Count(24));
            });
            shot("drives-usb", &|a| {
                a.page = Page::Disks;
                a.disks.selected = Some(2);
            });
            shot("memory", &|a| a.page = Page::Memory);
            shot("memory-single", &|a| {
                a.page = Page::Memory;
                let slots = a.memory.slots.as_mut().unwrap();
                slots[3].module = None;
                slots[1].module.as_mut().unwrap().speed = 4800;
            });
            shot("wifi", &|a| {
                a.page = Page::Wifi;
                finish_compass(a, [-49, -43, -52, -58]);
            });
            shot("updates", &|a| a.page = Page::Updates);
            shot("settings", &|a| {
                a.page = Page::Settings;
                a.start = Some(Installed { start: Start::Tray, stale: true });
            });
            shot("overview-limited", &|a| {
                a.elevated = false;
                a.hw = State { status: Status::Failed(HwError::AccessDenied), ..State::default() };
            });
            shot("fans-stop", &|a| {
                a.page = Page::Fans;
                a.fans.selected = 1;
                let mut c = a.hw.fans[1].unwrap();
                c.curve = Curve::preset(Preset::Silent, Role::Case);
                c.stop = Some(45);
                a.fans.draft[1] = Some(c);
            });
            // The fan has had no power for a while and still turns.
            shot("fans-always-on", &|a| {
                a.page = Page::Fans;
                a.fans.selected = 1;
                a.cfg.add_profile(t!("Gece", "Night"));
                let mut c = a.hw.fans[1].unwrap();
                (c.curve, c.stop) = (Curve::preset(Preset::Silent, Role::Case), Some(60));
                a.hw.fans[1] = Some(c);
                a.hw.sample.as_mut().unwrap().rpm[1] = 672;
                a.now = win::tick();
                a.fans.watch(&a.hw, a.now - 60_000);
                a.fans.watch(&a.hw, a.now);
            });
            shot("fans-name", &|a| {
                a.page = Page::Fans;
                a.fans.selected = 1;
                a.fans.begin_naming(t!("Oyun gecesi", "Game night"));
            });
            for (name, ask) in [("switch", profiles::Ask::Leave(0)), ("delete", profiles::Ask::Delete)] {
                shot(&format!("fans-{name}"), &|a| {
                    a.page = Page::Fans;
                    a.fans.selected = 1;
                    a.cfg.add_profile(t!("Gece", "Night"));
                    if name == "switch" {
                        a.cfg.fans[1].cfg = None;
                        a.cfg.fans[2].cfg = a.hw.fans[2];
                    }
                    a.fans.ask = Some(ask);
                });
            }
            shot("fans-pump", &|a| {
                a.page = Page::Fans;
                a.fans.selected = 4;
                a.gcc = Service::Running;
                a.say(t!("Fan ayarı uygulandı.", "Fan settings applied."), false);
            });
            shot("lighting-wave", &|a| {
                a.page = Page::Lights;
                a.lights.light.effect = Effect::Wave;
            });
            shot("wifi-latency", &|a| {
                a.page = Page::Wifi;
                ping(a, 0);
            });
            shot("wifi-latency-bad", &|a| {
                a.page = Page::Wifi;
                a.cfg.wifi_game = true;
                ping(a, 9);
            });
            shot("wifi-latency-empty", &|a| {
                a.page = Page::Wifi;
                a.wifi.testing = true;
            });
            shot("wifi-measuring", &|a| {
                a.page = Page::Wifi;
                a.wifi.compass.start();
                a.wifi.compass.ready(0);
                while !a.wifi.compass.feed(a.now, Some(-49)) {
                    a.now += 250;
                }
                a.wifi.compass.ready(a.now);
                a.now += 6000;
            });
            // Other sizes of the window and scales of the screen
            for (kind, w, h, scale) in [("small", 1000, 660, 1.0), ("large", 1900, 1000, 1.0), ("dpi", 2120, 1400, 2.0)]
            {
                let mut a = demo();
                (a.cfg.theme, a.cfg.system_tab) = (theme, true);
                big_board(&mut a);
                system::tests::fill(&mut a);
                render(&mut a, w, h, scale);
                save(a.canvas.as_mut().unwrap(), &dir, &format!("system-{kind}-{tag}-{l}"));
            }
            // A board it does not know, in the smallest window
            for (name, page) in [("overview", Page::Home), ("fans", Page::Fans), ("lighting", Page::Lights)] {
                for (kind, change) in [("unknown", unknown_board as fn(&mut App)), ("large", big_board)] {
                    let mut a = demo();
                    a.cfg.theme = theme;
                    change(&mut a);
                    a.page = page;
                    render(&mut a, 1000, 660, 1.0);
                    save(a.canvas.as_mut().unwrap(), &dir, &format!("{name}-{kind}-{tag}-{l}"));
                }
            }
        }
    }
}

/// Time of one frame for each page: `cargo test --release -- --ignored --nocapture frame_time`
#[test]
#[ignore = "measures"]
fn frame_time() {
    for (page, tab) in std::iter::once((Page::Home, true)).chain(Page::ALL.map(|p| (p, false))) {
        let mut a = demo();
        a.page = page;
        a.cfg.system_tab = tab;
        if tab {
            system::tests::fill(&mut a);
        }
        render(&mut a, 1060, 700, 1.0);
        let t = Instant::now();
        for _ in 0..100 {
            a.frame(Input::default());
        }
        let full = t.elapsed().as_secs_f32() * 10.0;
        // The preview of the lights draws only its strip, 25 times a second.
        if tab {
            let t = Instant::now();
            for i in 0..100 {
                a.now = 60_000 + 4 * i;
                assert_eq!(a.ease().len(), 8);
            }
            println!("gauges: {:.2} ms", t.elapsed().as_secs_f32() * 10.0);
        }
        let area = a.lights.strip;
        a.canvas.as_mut().unwrap().set_base(Some(area));
        let t = Instant::now();
        for _ in 0..100 {
            a.frame(Input::default());
        }
        println!("{page:?}: all {full:.2} ms, strip {:.2} ms", t.elapsed().as_secs_f32() * 10.0);
    }
}

/// Time of single drawing jobs.
#[test]
#[ignore = "measures"]
fn drawing_jobs() {
    let mut c = Canvas::new(1060, 700, 1.0).unwrap();
    let mut time = |name: &str, f: &mut dyn FnMut(&mut Canvas)| {
        let t = Instant::now();
        for _ in 0..500 {
            f(&mut c);
        }
        println!("{name}: {:.1} µs", t.elapsed().as_secs_f64() * 2000.0);
    };
    let r = rect(100.0, 100.0, 200.0, 24.0);
    time("yazı", &mut |c| c.text(r, "Kasa fanı 5 / pompa", Font::Body, 0xFFFFFF, gfx::Align::Left));
    time("yazı ölçme", &mut |c| assert!(c.measure("Kasa fanı 5 / pompa", Font::Body) > 0.0));
    time("paragraf ölçme", &mut |c| {
        assert!(
            c.paragraph_height(
                300.0,
                "Eğriler çipin kendisinde çalışır; program kapalıyken de geçerlidir.",
                Font::Body
            ) > 0.0
        )
    });
    time("temizleme", &mut |c| c.clear(0x101418));
    time("kart 700x500", &mut |c| c.card(rect(200.0, 100.0, 700.0, 500.0), 10.0, 0x181C22, 0x2A3038));
    time("simge", &mut |c| c.logo(36.0, 42.0, 18.0, 0xE9EEF3));
}

/// Every page has to be drawable in every state and at every size of the window.
fn draws_in_every_state(page: Page) {
    let states: [&dyn Fn(&mut App); 19] = [
        // The second tab of the home page: measured, not yet, and with odd values
        &|a| {
            a.cfg.system_tab = true;
            system::tests::fill(a);
        },
        &|a| {
            a.cfg.system_tab = true;
            (a.disks, a.memory) = Default::default();
            a.hw = State { status: Status::Failed(HwError::AccessDenied), ..State::default() };
        },
        &|a| {
            a.cfg.system_tab = true;
            big_board(a);
            a.disks.list =
                Some((0..9).flat_map(|i| drives().into_iter().map(move |d| Disk { number: i, ..d })).collect());
            system::tests::fill(a);
            let mut load = a.system.load.clone().unwrap();
            (load.cores, load.cards) = (vec![100.0; 64], 9);
            (load.clock, load.net) = (None, Some((f32::MAX, 0.0)));
            (load.memory, load.disk) = Default::default();
            let g = load.gpu.as_mut().unwrap();
            (g.memory, g.shared, g.busy, g.temp) = ((0, 0), u64::MAX, Some(100.0), Some(149.0));
            a.measured(load);
        },
        &|a| ping(a, 0),
        &|a| ping(a, 7),
        &|a| {
            a.wifi.testing = true;
            (0..300).for_each(|_| a.wifi.latency.router.push(None));
            a.wifi.latency.internet.push(Some(f32::MAX));
        },
        // Drives and memory were not read yet, or there are none.
        &|a| {
            (a.disks, a.memory) = Default::default();
            a.start = Some(Installed { start: Start::Tray, stale: true });
        },
        &|a| {
            let mut many: Vec<Disk> = (0..5).flat_map(|_| drives()).collect();
            for (i, d) in many.iter_mut().enumerate() {
                d.number = i as u32;
                d.asleep = i % 3 == 2;
                d.volumes.iter_mut().for_each(|v| v.space = v.space.filter(|_| i % 2 == 0));
                d.health.iter_mut().for_each(|h| {
                    h.life = h.life.map(|_| (25 * i % 101) as u8);
                    let all = [Problem::Failing, Problem::SpareLow, Problem::ReadOnly, Problem::Degraded];
                    h.problems.extend(all);
                    h.problems.extend([Problem::WornOut, Problem::Hot, Problem::LostData(u64::MAX)]);
                });
            }
            a.disks.selected = many.get(7).map(|d| d.number);
            a.disks.list = Some(many);
            let slots = a.memory.slots.as_mut().unwrap();
            slots.extend(slots.clone());
            slots[0].channel = None;
        },
        &|_| {},
        &big_board,
        &|a| {
            a.layout = zones::layout("H610M S2H", Some(2 << 27 | 1 << 20), None);
            a.fans.selected = 1;
            a.fans.draft[1] = a.hw.fans[1].map(|c| FanCfg { stop: Some(60), ..c });
            a.hw.sample.as_mut().unwrap().rpm[1] = 0;
        },
        &|a| a.hw = State::default(),
        &|a| {
            a.elevated = false;
            a.hw = State { status: Status::Failed(HwError::AccessDenied), ..State::default() };
        },
        &|a| a.hw.status = Status::Failed(HwError::NoInterface),
        &|a| {
            a.hw.sample = None;
            a.hw.fans = [None; FANS];
        },
        &|a| {
            a.wifi = wifi::View::default();
            let e = NetError::Offline(12007);
            a.updates.report = Some(Report { bios: Err(e), drivers: Err(e), app: Err(e) });
        },
        &|a| {
            a.wifi.looked = true;
            a.wifi.push(None, 0);
            a.updates = updates::View { running: true, report: None };
        },
        &|a| {
            unknown_board(a);
            a.hw.boost = Some((1, Instant::now() + Duration::from_secs(3)));
            a.say("x ".repeat(200), true);
        },
        &|a| {
            a.gcc = Service::Running;
            a.start = Some(Installed { start: Start::Apply, stale: true });
            let r = a.updates.report.as_mut().unwrap();
            r.drivers = Ok((0..40).map(|i| item(&format!("Driver {i}"), None, "1.0", News::NotInstalled)).collect());
            r.app = Ok(Some("9.9.9".into()));
        },
    ];
    for prepare in states {
        let mut a = demo();
        prepare(&mut a);
        a.page = page;
        for (w, h, scale) in [(1000, 660, 1.0), (1590, 1050, 1.5), (300, 200, 2.0), (2560, 1400, 1.0)] {
            render(&mut a, w, h, scale);
        }
    }
}

/// Every verdict about the BIOS can be drawn.
#[test]
fn every_bios_verdict_is_drawn() {
    let offline = NetError::Offline(12007);
    let whys = [Why::NotListed, Why::Revision, Why::Format, Why::Server(offline), Why::Server(NetError::BadData)];
    let mut all = vec![Verdict::Newer, Verdict::Current, Verdict::ListCurrent];
    all.extend(whys.map(Verdict::Unknown));
    for verdict in all {
        let mut a = demo();
        a.page = Page::Updates;
        let mut f = finding(verdict);
        if verdict == Verdict::Unknown(Why::NotListed) {
            (f.latest, f.file) = (None, None);
        }
        a.updates.report.as_mut().unwrap().bios = Ok(Some(f));
        render(&mut a, 1000, 660, 1.0);
    }
}

/// Random numbers that are the same in every run.
pub struct Dice(u32);

impl Dice {
    pub fn new(seed: u32) -> Dice {
        Dice(seed)
    }

    pub fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }
}

/// Random clicks, drags and keys must not crash the program or get a setting past
/// its safe limits. Half of the clicks go to real blocks. Most frames have an empty
/// drawing area: layout and logic run just the same, only the slow drawing of text
/// is skipped.
fn survives_random_input(page: Page, seed: u32) {
    let mut dice = Dice::new(seed);
    let mut next = |n: u32| dice.next() % n;
    let keys = [Key::Tab, Key::BackTab, Key::Enter, Key::Space, Key::Left, Key::Right, Key::Up, Key::Down, Key::Escape];
    let more = [Key::Home, Key::End, Key::Back, Key::Delete];
    let mut a = demo();
    system::tests::fill(&mut a);
    a.start = Some(Installed::default());
    a.canvas = Canvas::new(530, 350, 0.5);
    let mut applied = 0;
    let fresh = a.hw.fans;
    for step in 0..1500 {
        a.canvas.as_mut().unwrap().set_base((step % 20 != 0).then(Rect::default));
        // A click may have opened another page; go back to the one that is tested.
        if step % 25 == 0 {
            a.go(page);
        }
        if step % 40 == 0 {
            let load = Load { choice: a.system.choice(&a.disks), ..a.system.load.clone().unwrap() };
            a.measured(load);
        }
        let anywhere = (next(1060) as f32, next(700) as f32);
        let (x, y) = Some(next(64)).filter(|n| n % 2 == 0).and_then(|n| a.mem.spot(n / 2)).unwrap_or(anywhere);
        let i = Input { x, y, ..Input::default() };
        match next(4) {
            0 => match next(4) {
                0 => a.frame(Input { key: Some(more[next(4) as usize]), ..i }),
                1 => a.frame(Input { typed: char::from_u32(0x20 + next(0x180)), ..i }),
                _ => a.frame(Input { key: Some(keys[next(9) as usize]), ..i }),
            },
            1 => a.frame(Input { wheel: next(5) as f32 - 2.0, ..i }),
            _ => {
                a.frame(Input { down: true, pressed: true, ..i });
                let (dx, dy) = (next(200) as f32 - 100.0, next(200) as f32 - 100.0);
                let far = next(3) == 0;
                let to = if far { Input { x: x + dx, y: y + dy, ..i } } else { i };
                a.frame(Input { down: true, ..to });
                a.frame(Input { released: true, ..to });
            }
        }
        a.now += 100;
        for action in std::mem::take(&mut a.actions) {
            let jobs = match action {
                Action::Hw(Cmd::Fan(ch, cfg)) => vec![(ch, Change::Set(cfg))],
                Action::Hw(Cmd::Restore(ch, raw)) => vec![(ch, Change::Restore(raw))],
                Action::Hw(Cmd::Fans(jobs)) => jobs,
                _ => continue,
            };
            for (ch, change) in jobs {
                let Change::Set(cfg) = change else {
                    a.hw.fans[ch] = fresh[ch];
                    continue;
                };
                applied += 1;
                let role = a.role(ch).unwrap();
                assert!(cfg.curve.is_sane(role.floor()), "header {ch}: {:?}", cfg.curve);
                let stop_ok = |t| role == Role::Case && (STOP_MIN..=STOP_MAX).contains(&t);
                assert!(cfg.stop.is_none_or(stop_ok), "{ch}: {cfg:?}");
                assert!(a.hw.sources[ch].iter().any(|s| s.0 == cfg.source));
                a.hw.fans[ch] = Some(cfg);
            }
        }
        let (n, names) = (a.cfg.profile, a.cfg.profile_names());
        assert!(n < names.len() && names.len() <= PROFILES_MAX);
        assert!(names.iter().all(|s| !s.trim().is_empty() && s.chars().count() <= NAME_MAX), "{names:?}");
        for (ch, d) in a.fans.draft.iter().enumerate() {
            let Some(FanCfg { curve, .. }) = d else { continue };
            assert!(curve.is_sane(0), "kanal {ch}: {curve:?}");
        }
    }
    if matches!(page, Page::Home | Page::Fans) {
        assert!(applied > 0, "hiç fan ayarı uygulanmadı; sınama bir şey denemiyor");
    }
}

/// One test for each page: they run at the same time and show where an error is.
macro_rules! per_page {
    ($($name:ident $page:ident)*) => {
        mod draws {
            $(#[test] fn $name() { super::draws_in_every_state(super::Page::$page) })*
        }
        mod random_input {
            $(#[test] fn $name() { super::survives_random_input(super::Page::$page, 0x1234_5678) })*
        }
        mod random_input_2 {
            $(#[test] fn $name() { super::survives_random_input(super::Page::$page, 0x0BAD_CAFE) })*
        }
    };
}
per_page!(home Home fans Fans lights Lights disks Disks memory Memory wifi Wifi updates Updates settings Settings);
