//! The network page. This part: live WiFi signal and antenna compass.

use std::collections::VecDeque;

use super::super::gfx::{Font, Rect, lerp, rect};
use super::super::kit::{Look, Ui, id};
use super::super::{Action, App};
use super::{cable, channels, devices, drops, guest, header, latency, radar, speed};
use crate::lang::{self, decimal};
use crate::net::compass::{Compass, NOTICEABLE_DB, Quality, Stage, fill, quality};
use crate::net::drops::Past;
use crate::net::guest::Why;
use crate::net::latency::Route;
use crate::net::wlan::{Link, Wlan};
use crate::t;
use crate::win;

/// Time between two values, ms.
pub const EVERY_MS: u32 = 250;
const KEEP: usize = 120;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tab {
    #[default]
    Compass,
    Radar,
    Channels,
    Speed,
    Latency,
    Devices,
    Guest,
    Drops,
    Cable,
}

const TABS: [Tab; 9] = [
    Tab::Compass,
    Tab::Radar,
    Tab::Channels,
    Tab::Speed,
    Tab::Latency,
    Tab::Devices,
    Tab::Guest,
    Tab::Drops,
    Tab::Cable,
];

#[derive(Default)]
pub struct View {
    wlan: Option<Wlan>,
    /// It was looked for at least once
    pub looked: bool,
    pub adapter: Option<String>,
    pub link: Option<Link>,
    pub signal: Option<i32>,
    pub best: Option<i32>,
    pub history: VecDeque<i32>,
    pub compass: Compass,
    pub tab: Tab,
    pub latency: latency::View,
    pub channels: channels::View,
    /// The inner one is `None` if Windows has no log
    pub past: Option<Option<Past>>,
    pub cable: cable::View,
    pub devices: devices::View,
    pub speed: speed::View,
    pub guest: guest::View,
    /// Where the radar was drawn
    pub radar: Rect,
    ticks: u32,
}

pub use super::devices::title as device_title;

impl View {
    /// Windows prefers the cable where there is one.
    pub fn wired(&self) -> bool {
        self.cable.connected().is_some()
    }

    pub fn route(&self) -> Option<Route> {
        match self.cable.connected() {
            Some(port) => Route::of(&port.guid),
            None => Route::of(self.wlan.as_ref()?.guid()),
        }
    }

    pub fn show_guest(&mut self) {
        let guest = self.wlan.as_ref().map_or(Err(Why::NoNetwork), Wlan::guest);
        self.guest.show(guest);
    }

    /// Looks for networks around here.
    pub fn search(&mut self, now: u64) {
        if let Some(w) = &self.wlan {
            w.scan();
            self.channels.until = now + 4500;
        }
    }

    /// What the open tab needs besides the signal
    fn sample_tab(&mut self) {
        let second = self.ticks.is_multiple_of(4);
        if self.tab == Tab::Devices {
            self.devices.sample();
        }
        self.speed.sample();
        // The password is not left on the screen behind other pages.
        if self.tab != Tab::Guest {
            self.guest.code = None;
        }
        if second && matches!(self.tab, Tab::Cable | Tab::Latency | Tab::Speed) {
            self.cable.sample();
        }
        if self.tab == Tab::Drops && self.past.is_none() {
            self.past = Some(crate::net::drops::read());
        }
        if matches!(self.tab, Tab::Channels | Tab::Radar) && (second || self.channels.found.is_none()) {
            if self.channels.found.is_none() {
                self.search(win::tick());
            }
            self.channels.found = self.wlan.as_ref().map(Wlan::networks);
        }
    }

    /// Called regularly while the page is open.
    pub fn sample(&mut self) {
        self.latency.sample();
        if self.cable.ports.is_none() {
            self.cable.sample();
        }
        if self.wlan.is_none() && self.ticks.is_multiple_of(8) {
            self.wlan = Wlan::open();
            self.adapter = self.wlan.as_ref().map(|w| w.adapter.clone());
            // Somebody without WiFi came for the cable.
            if !self.looked
                && self.adapter.is_none()
                && self.tab == Tab::Compass
                && self.cable.ports.as_ref().is_some_and(|p| !p.is_empty())
            {
                self.tab = Tab::Cable;
            }
            self.looked = true;
        }
        self.sample_tab();
        let Some(w) = &self.wlan else {
            self.ticks += 1;
            return;
        };
        let link = self.ticks.is_multiple_of(8).then(|| w.link());
        let signal = w.rssi();
        self.ticks += 1;
        if let Some(link) = link {
            self.link = link;
        }
        self.push(signal, win::tick());
    }

    pub fn push(&mut self, signal: Option<i32>, now: u64) {
        if signal.is_none() {
            // The card may have been removed or replaced; look for it again next time.
            self.link = None;
            if self.ticks.is_multiple_of(8) {
                self.wlan = None;
            }
        }
        self.signal = signal;
        if let Some(v) = signal {
            if self.history.len() >= KEEP {
                self.history.pop_front();
            }
            self.history.push_back(v);
            self.best = Some(self.best.map_or(v, |b| b.max(v)));
        }
        self.compass.feed(now, signal);
    }

    /// Lets go of the card when the page is closed.
    pub fn close(&mut self) {
        // A result stays; a test that is still running ends.
        let speed = if self.speed.running() { Default::default() } else { std::mem::take(&mut self.speed) };
        *self = View { compass: std::mem::take(&mut self.compass), tab: self.tab, speed, ..View::default() };
        if matches!(self.compass.stage, Stage::Turn(_) | Stage::Measure(..)) {
            self.compass.cancel();
        }
    }
}

fn quality_name(q: Quality) -> &'static str {
    match q {
        Quality::Excellent => t!("Mükemmel", "Excellent"),
        Quality::Good => t!("İyi", "Good"),
        Quality::Fair => t!("Orta", "Fair"),
        Quality::Weak => t!("Zayıf", "Weak"),
        Quality::Bad => t!("Kötü", "Bad"),
    }
}

fn direction(d: usize) -> &'static str {
    match d {
        0 => t!("Ön", "Front"),
        1 => t!("Sağ", "Right"),
        2 => t!("Arka", "Back"),
        _ => t!("Sol", "Left"),
    }
}

pub fn draw(app: &mut App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    let title = match app.wifi.tab {
        Tab::Compass => t!("WiFi pusulası", "WiFi compass"),
        Tab::Radar => t!("WiFi radarı", "WiFi radar"),
        Tab::Speed => t!("Hız testi", "Speed test"),
        Tab::Devices => t!("Ağdaki cihazlar", "Devices on the network"),
        Tab::Guest => t!("Misafir WiFi'si", "WiFi for guests"),
        Tab::Channels => t!("WiFi kanalları", "WiFi channels"),
        Tab::Latency => t!("Gecikme", "Latency"),
        Tab::Drops => t!("WiFi kopmaları", "WiFi losses"),
        Tab::Cable => t!("Kablolu ağ", "Ethernet"),
    };
    let mut r = header(ui, r, title, "");
    let tabs = r.top(34.0);
    r.gap(14.0);
    let names = [
        t!("Pusula", "Compass"),
        t!("Radar", "Radar"),
        t!("Kanallar", "Channels"),
        t!("Hız", "Speed"),
        t!("Gecikme", "Latency"),
        t!("Cihazlar", "Devices"),
        t!("Misafir", "Guest"),
        t!("Kopmalar", "Losses"),
        t!("Kablo", "Cable"),
    ];
    let at = TABS.iter().position(|&t| t == app.wifi.tab);
    if let Some(n) = ui.segment(tabs, "wifi tab", &names, at) {
        app.wifi.tab = TABS[n];
    }
    match app.wifi.tab {
        Tab::Cable => return cable::draw(app, ui, r),
        Tab::Speed => return speed::draw(app, ui, r),
        Tab::Devices => return devices::draw(app, ui, r),
        Tab::Latency if app.wifi.wired() => return latency::draw(app, ui, r),
        Tab::Drops => return drops::draw(app, ui, r),
        _ => {}
    }
    if app.wifi.adapter.is_none() {
        let b = r.top(76.0);
        ui.card(b);
        let text = if app.wifi.looked {
            t!("WiFi kartı bulunamadı ya da kapalı.", "No WiFi adapter was found, or it is turned off.")
        } else {
            t!("WiFi kartı aranıyor…", "Looking for the WiFi adapter…")
        };
        ui.center(b, text, Font::Body, p.dim);
        return;
    }
    match app.wifi.tab {
        Tab::Latency => return latency::draw(app, ui, r),
        // Without permission it shows how to give it.
        Tab::Radar if !matches!(app.wifi.channels.found, Some(Err(()))) => return radar::draw(app, ui, r),
        Tab::Channels | Tab::Radar => return channels::draw(app, ui, r),
        Tab::Guest => return guest::draw(app, ui, r),
        _ => {}
    }
    let dial = r.left((r.w - 14.0) * 0.54);
    r.left(14.0);
    compass(app, ui, dial);
    let link = r.top(118.0);
    link_card(app, ui, link);
    r.gap(14.0);
    history(app, ui, r);
}

fn compass(app: &mut App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    ui.card(r);
    let now = app.now;
    let c = &app.wifi.compass;
    let foot = 132.0;
    let area = rect(r.x, r.y + 8.0, r.w, r.h - foot - 8.0);
    let (cx, cy) = area.center();
    let outer = (area.h / 2.0 - 16.0).min(area.w / 2.0 - 22.0);
    let inner = outer * 0.50;
    let best = c.best();
    let clear = best.is_some_and(|b| b.1 >= NOTICEABLE_DB);
    let active = match c.stage {
        Stage::Turn(d) | Stage::Measure(d, _) => Some(d),
        _ => None,
    };
    for d in 0..4 {
        let mid = 90.0 * d as f32;
        let avg = c.dirs[d].average();
        let is_best = c.stage == Stage::Done && clear && best.is_some_and(|b| b.0 == d);
        let color = match avg {
            _ if is_best => p.fill,
            Some(v) => lerp(p.raised, p.accent, 0.12 + 0.38 * fill(v)),
            None if active == Some(d) => lerp(p.raised, p.blue, 0.35),
            None => p.raised,
        };
        ui.c.wedge(cx, cy, inner, outer, mid, 43.5, color);
        if active == Some(d) {
            ui.c.arc(cx, cy, outer + 8.0, 4.0, mid - 42.0, mid + 42.0, lerp(p.card, p.blue, 0.30));
            let k = c.progress(now);
            if k > 0.0 {
                ui.c.arc(cx, cy, outer + 8.0, 4.0, mid - 42.0, mid - 42.0 + 84.0 * k, p.blue);
            }
        }
        let a = mid.to_radians();
        let m = (inner + outer) / 2.0;
        let (x, y) = (cx + m * a.sin(), cy - m * a.cos());
        let ink = if is_best { p.on_fill } else { p.text };
        let up = if avg.is_some() { 20.0 } else { 10.0 };
        ui.center(rect(x - 40.0, y - up, 80.0, 20.0), direction(d), Font::Strong, ink);
        if let Some(v) = avg {
            let ink = if is_best { p.on_fill } else { p.dim };
            ui.center(rect(x - 40.0, y, 80.0, 20.0), &format!("{} dBm", decimal(v, 0)), Font::Small, ink);
        }
    }
    // The live value in the middle
    ui.c.disc(cx, cy, inner - 8.0, p.bg);
    let (value, word, ink) = match app.wifi.signal {
        Some(v) => {
            let q = quality(v as f32);
            let ink = match q {
                Quality::Excellent | Quality::Good => p.accent,
                Quality::Fair => p.warn,
                _ => p.bad,
            };
            (v.to_string(), quality_name(q), ink)
        }
        None => ("–".into(), t!("Bağlı değil", "Not connected"), p.dim),
    };
    ui.center(rect(cx - 60.0, cy - 36.0, 120.0, 40.0), &value, Font::Huge, p.text);
    ui.center(rect(cx - 60.0, cy + 2.0, 120.0, 18.0), "dBm", Font::Small, p.dim);
    ui.center(rect(cx - 60.0, cy + 20.0, 120.0, 20.0), word, Font::Strong, ink);

    // What to do, and buttons
    let mut b = rect(r.x + 20.0, r.bottom() - foot, r.w - 40.0, foot - 16.0);
    let text = match c.stage {
        Stage::Idle => t!("Dört yönü 10'ar saniye ölçer.", "Measures four directions, 10 seconds each.").to_string(),
        Stage::Turn(d) => {
            let side = [
                t!("öne (sana doğru)", "to the front (towards you)"),
                t!("sağa", "to the right"),
                t!("arkaya", "to the back"),
                t!("sola", "to the left"),
            ][d];
            let text = t!(
                "Antenin yüzünü {0} çevir, sonra düğmeye bas.",
                "Turn the front of the antenna {0} and press the button."
            );
            format!("{}/4  {}", d + 1, lang::fill(text, &[&side]))
        }
        Stage::Measure(d, _) => format!(
            "{}/4  {}",
            d + 1,
            lang::fill(
                t!("Ölçülüyor: {0}. Antene dokunma.", "Measuring: {0}. Do not touch the antenna."),
                &[&direction(d)]
            )
        ),
        Stage::Done => match best {
            Some((d, gain)) if clear => lang::fill(
                t!(
                    "En iyi yön: {0} (+{1} dB). Anteni bu yöne çevir.",
                    "Best direction: {0} (+{1} dB). Turn the antenna there."
                ),
                &[&direction(d), &decimal(gain, 0)],
            ),
            _ => t!("Yönler arasında belirgin fark yok.", "There is no clear difference between the directions.")
                .to_string(),
        },
    };
    let stage = c.stage;
    ui.c.paragraph(b.top(60.0), &text, Font::Body, p.text);
    let mut line = b.top(36.0);
    ui.enabled = app.wifi.signal.is_some();
    match stage {
        Stage::Idle | Stage::Done => {
            let label =
                if stage == Stage::Idle { t!("Başlat", "Start") } else { t!("Yeniden ölç", "Measure again") };
            let w = ui.button_width("", label);
            if ui.button(line.left(w), id("compass", 0), "", label, Look::Primary) {
                app.wifi.compass.start();
            }
        }
        Stage::Turn(_) | Stage::Measure(..) => {
            let label = t!("Çevirdim, ölç", "Turned, measure");
            let w = ui.button_width("", label);
            ui.enabled &= matches!(stage, Stage::Turn(_));
            if ui.button(line.left(w), id("compass", 1), "", label, Look::Primary) {
                app.wifi.compass.ready(win::tick());
            }
            ui.enabled = true;
            line.left(8.0);
            let label = t!("Vazgeç", "Cancel");
            let w = ui.button_width("", label);
            if ui.button(line.left(w), id("compass", 2), "", label, Look::Quiet) {
                app.wifi.compass.cancel();
            }
        }
    }
    ui.enabled = true;
}

fn link_card(app: &mut App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    ui.card(r);
    let mut b = r.pad(18.0, 14.0);
    match (&app.wifi.link, app.wifi.signal) {
        (Some(l), _) => {
            let mut parts = Vec::new();
            if l.band > 0.0 {
                parts.push(format!("{} GHz", decimal(l.band, if l.band < 3.0 { 1 } else { 0 })));
            }
            if l.channel > 0 {
                parts.push(format!("{} {}", t!("kanal", "channel"), l.channel));
            }
            if l.generation > 0 {
                parts.push(format!("WiFi {}", l.generation));
            }
            ui.text(b.top(28.0), &l.ssid, Font::Title, p.text);
            ui.text(b.top(24.0), &parts.join("  ·  "), Font::Body, p.dim);
            if l.mbps > 0 {
                let speed = format!("{} {} Mbit/s", t!("Bağlantı hızı", "Link speed"), l.mbps);
                ui.text(b.top(24.0), &speed, Font::Body, p.dim);
            }
        }
        (None, Some(_)) => {
            ui.text(b.top(28.0), t!("WiFi bağlı", "WiFi connected"), Font::Title, p.text);
            let label = t!("İzni aç", "Allow");
            let w = ui.button_width("", label);
            let side = b.take_right(w);
            if ui.button(rect(side.x, side.y + 10.0, w, 32.0), id("location", 0), "", label, Look::Normal) {
                app.act(Action::Open("ms-settings:privacy-location".into()));
            }
            b.take_right(12.0);
            let why = t!(
                "Ağ adı için Windows'un konum izni gerekiyor. Pusula onsuz da çalışır.",
                "Windows needs the location permission to show the network name. The compass works without it."
            );
            ui.c.paragraph(b, why, Font::Small, p.dim);
        }
        (None, None) => {
            ui.text(b.top(28.0), t!("WiFi bağlı değil", "WiFi is not connected"), Font::Title, p.text);
            let why = t!("Ölçüm için bir ağa bağlan.", "Connect to a network to measure.");
            ui.text(b.top(24.0), why, Font::Body, p.dim);
        }
    }
}

fn history(app: &App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    ui.card(r);
    let mut b = r.pad(18.0, 14.0);
    let head = b.top(26.0);
    ui.text(head, t!("Son 30 saniye", "Last 30 seconds"), Font::Title, p.text);
    if let Some(v) = app.wifi.best {
        ui.right(head, &format!("{} {v} dBm", t!("en iyi", "best")), Font::Body, p.accent);
    }
    b.gap(12.0);
    let g = rect(b.x + 34.0, b.y, b.w - 34.0, b.h - 6.0);
    let y_of = |v: f32| g.y + g.h * (1.0 - ((v + 90.0) / 70.0).clamp(0.0, 1.0));
    for v in [-30, -50, -70, -90] {
        let y = y_of(v as f32);
        ui.c.fill(rect(g.x, y - 0.5, g.w, 1.0), p.border);
        ui.text(rect(b.x, y - 9.0, 30.0, 18.0), &v.to_string(), Font::Small, p.dim);
    }
    let h = &app.wifi.history;
    let step = g.w / (KEEP - 1) as f32;
    let x0 = g.right() - step * h.len().saturating_sub(1) as f32;
    let pts: Vec<(f32, f32)> = h.iter().enumerate().map(|(i, &v)| (x0 + step * i as f32, y_of(v as f32))).collect();
    if pts.len() > 1 {
        ui.c.area(&pts, g.bottom(), p.accent, 0.25);
        ui.c.polyline(&pts, 2.0, p.accent);
    }
    if let Some(v) = app.wifi.best {
        let y = y_of(v as f32);
        let mut x = g.x;
        while x < g.right() {
            ui.c.fill(rect(x, y - 0.5, 4.0f32.min(g.right() - x), 1.0), p.accent);
            x += 8.0;
        }
    }
}
