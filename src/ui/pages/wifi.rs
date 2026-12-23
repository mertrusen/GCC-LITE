//! The WiFi page: live signal and antenna compass.

use std::collections::VecDeque;

use super::super::gfx::{Font, Rect, lerp, rect};
use super::super::kit::{Look, Ui, id};
use super::super::{Action, App};
use super::{header, latency};
use crate::lang::decimal;
use crate::net::compass::{Compass, NOTICEABLE_DB, Quality, Stage, fill, quality};
use crate::net::latency::Route;
use crate::net::wlan::{Link, Wlan};
use crate::t;
use crate::win;

/// Time between two values, ms.
pub const EVERY_MS: u32 = 250;
const KEEP: usize = 120;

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
    /// The second half of the page is shown
    pub testing: bool,
    pub latency: latency::View,
    ticks: u32,
}

impl View {
    pub fn route(&self) -> Option<Route> {
        Route::of(self.wlan.as_ref()?.guid())
    }

    /// Called regularly while the page is open.
    pub fn sample(&mut self) {
        self.latency.sample();
        if self.wlan.is_none() && self.ticks.is_multiple_of(8) {
            self.wlan = Wlan::open();
            self.looked = true;
            self.adapter = self.wlan.as_ref().map(|w| w.adapter.clone());
        }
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
        *self = View { compass: std::mem::take(&mut self.compass), testing: self.testing, ..View::default() };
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
    let sub = if app.wifi.testing {
        t!(
            "Gecikmenin WiFi'den mi internetten mi geldiğini gör.",
            "See whether the lag comes from the WiFi or the internet."
        )
    } else {
        t!(
            "Anteni çevirirken sinyali canlı izle ve en iyi yönü bul.",
            "Watch the signal live while you turn the antenna and find the best direction."
        )
    };
    let tabs = rect(r.right() - 236.0, r.y + 4.0, 236.0, 36.0);
    let names = [t!("Pusula", "Compass"), t!("Gecikme", "Latency")];
    if let Some(n) = ui.segment(tabs, "wifi tab", &names, Some(app.wifi.testing.into())) {
        app.wifi.testing = n == 1;
    }
    let title =
        if app.wifi.testing { t!("WiFi gecikmesi", "WiFi latency") } else { t!("WiFi pusulası", "WiFi compass") };
    let mut r = header(ui, r, title, sub);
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
    if app.wifi.testing {
        latency::draw(app, ui, r);
        return;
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
        Stage::Idle => t!(
            "Pusula anteni sırayla dört yöne çevirmeni ister, her yönde 10 saniye ölçer ve en iyisini gösterir.",
            "The compass asks you to turn the antenna to four sides, measures each for 10 seconds and shows the best one."
        )
        .to_string(),
        Stage::Turn(d) => {
            let side = [
                t!("öne (sana doğru)", "to the front (towards you)"),
                t!("sağa", "to the right"),
                t!("arkaya", "to the back"),
                t!("sola", "to the left"),
            ][d];
            format!(
                "{}/4  {} {side} {}",
                d + 1,
                t!("Antenin yüzünü", "Turn the front of the antenna"),
                t!("çevir, sonra düğmeye bas.", "and press the button.")
            )
        }
        Stage::Measure(d, _) => format!(
            "{}/4  {}: {}. {}",
            d + 1,
            t!("Ölçülüyor", "Measuring"),
            direction(d),
            t!("Antene dokunma.", "Do not touch the antenna.")
        ),
        Stage::Done => match best {
            Some((d, gain)) if clear => format!(
                "{}: {}. {} {} dB {}",
                t!("En iyi yön", "Best direction"),
                direction(d),
                t!("En kötü yönden", "The signal is"),
                decimal(gain, 0),
                t!("daha güçlü. Anteni bu yöne çevir.", "stronger than in the worst one. Turn the antenna there.")
            ),
            _ => t!(
                "Yönler arasında belirgin bir fark yok. Anteni istediğin yöne bakacak şekilde bırakabilirsin.",
                "There is no clear difference between the directions. Leave the antenna whichever way you like."
            )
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
