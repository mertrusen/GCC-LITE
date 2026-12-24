//! Speed test of the internet connection.

use super::super::gfx::{Font, Rect, lerp, rect};
use super::super::kit::{Look, Ui, icon, id};
use super::super::{Action, App};
use crate::lang::{decimal, fill};
use crate::net::http::NetError;
use crate::net::speed::{Limit, Progress, Stage, Test, limit};
use crate::t;

#[derive(Default)]
pub struct View {
    test: Option<Test>,
    pub shown: Option<Progress>,
    drawn: Drawn,
    /// The part of the window that moves during a test
    pub area: Rect,
}

/// What is on the screen. It follows the measured values a moment later, so that
/// everything moves evenly.
#[derive(Default)]
struct Drawn {
    /// Time of the last step, ms; 0 before the first one
    at: u64,
    stage: Stage,
    /// Up to here the curve is drawn, s
    clock: f32,
    /// Mbit/s on the ring
    value: f32,
    /// Mbit/s at the top of the graph
    most: f32,
    moving: bool,
}

/// How far behind the newest value the curve may be, s
const BEHIND: f32 = 0.25;

impl Drawn {
    fn step(&mut self, p: &Progress, now: u64) {
        let first = self.at == 0;
        let dt = (now.saturating_sub(self.at) as f32 / 1000.0).min(0.1);
        self.at = now.max(1);
        if self.stage != p.stage {
            (self.stage, self.clock) = (p.stage, 0.0);
        }
        let curve = &p.curves[usize::from(p.stage == Stage::Up)];
        let last = curve.last().map_or(0.0, |c| c.0);
        self.clock = if first { last } else { (self.clock + dt).clamp(last - BEHIND, last) };
        let value = if p.stage == Stage::Done { p.down.unwrap_or(0.0) } else { height(curve, self.clock) };
        let most = ceiling(p.curves.iter().flatten().fold(0.0, |m, c| c.1.max(m)));
        let k = if first { 1.0 } else { 1.0 - (-7.0 * dt).exp() };
        self.value += (value - self.value) * k;
        self.most += (most - self.most) * k;
        let near = |a: f32, b: f32| (a - b).abs() <= 0.002 * b.max(1.0);
        self.moving = p.stage != Stage::Done || !near(self.value, value) || !near(self.most, most);
        if !self.moving {
            (self.value, self.most) = (value, most);
        }
    }
}

/// The curve at a time, between two of its points too
fn height(curve: &[(f32, f32)], t: f32) -> f32 {
    let i = curve.partition_point(|c| c.0 < t);
    match (i.checked_sub(1).map(|i| curve[i]), curve.get(i)) {
        (Some(a), Some(b)) => a.1 + (b.1 - a.1) * ((t - a.0) / (b.0 - a.0).max(0.001)),
        (None, Some(b)) => b.1,
        (Some(a), None) => a.1,
        (None, None) => 0.0,
    }
}

/// A round number above the highest speed
fn ceiling(v: f32) -> f32 {
    let v = v.clamp(8.0, 1e6);
    let ten = 10f32.powf(v.log10().floor());
    [1.0, 1.2, 1.6, 2.0, 3.0, 4.0, 6.0, 8.0, 10.0]
        .map(|k| k * ten)
        .into_iter()
        .find(|&x| x >= v * 1.03)
        .unwrap_or(20.0 * ten)
}

impl View {
    pub fn sample(&mut self) {
        if let Some(t) = &self.test {
            let p = t.progress();
            if p.stage == Stage::Done {
                self.test = None;
            }
            self.shown = Some(p);
        }
    }

    pub fn start(&mut self) {
        self.test = Some(Test::start());
        self.drawn = Drawn::default();
        self.sample();
    }

    pub fn stage(&self) -> Stage {
        self.shown.as_ref().map_or(Stage::Done, |p| p.stage)
    }

    pub fn running(&self) -> bool {
        self.stage() != Stage::Done
    }

    /// The ring and the graph have not come to rest.
    pub fn moving(&self) -> bool {
        self.running() || self.shown.is_some() && self.drawn.moving
    }
}

fn number(v: f32) -> String {
    decimal(v, if v < 100.0 { 1 } else { 0 })
}

/// Place of a speed on the ring: small ones need room too.
fn along(v: f32) -> f32 {
    ((1.0 + v.max(0.0)).ln() / 2501f32.ln()).min(1.0)
}

pub fn draw(app: &mut App, ui: &mut Ui, mut r: Rect) {
    let p = ui.p;
    let v = &mut app.wifi.speed;
    v.sample();
    let running = v.running();
    let shown = v.shown.clone().unwrap_or_default();
    v.drawn.step(&shown, app.now);
    let (clock, value, most) = (v.drawn.clock, v.drawn.value, v.drawn.most);
    let wired = app.wifi.wired();
    let link = match app.wifi.cable.connected() {
        Some(port) => port.speed,
        None => app.wifi.link.as_ref().map_or(0, |l| l.mbps),
    };
    let (mark, say, warn) = match (&shown.error, shown.down.filter(|_| !running)) {
        (Some(NetError::Status(_)), _) => (
            icon::WARN,
            t!("Test sunucusu şu an yanıt vermiyor.", "The test server is refusing right now.").to_owned(),
            true,
        ),
        (Some(_), _) => (
            icon::WARN,
            t!(
                "Test tamamlanamadı. İnternetini kontrol et.",
                "The test could not be completed. Check your connection."
            )
            .to_owned(),
            true,
        ),
        (None, Some(down)) => match limit(down, link, wired) {
            Some(Limit::Wifi) => (
                icon::INFO,
                fill(
                    t!(
                        "WiFi'nin sınırına yakın ({0} Mbit/sn). Modeme yaklaş ya da 5 GHz ağına geç.",
                        "Close to the limit of your WiFi ({0} Mbit/s). Move closer to the router or use its 5 GHz network."
                    ),
                    &[&link],
                ),
                false,
            ),
            Some(Limit::Cable) => (
                icon::INFO,
                fill(
                    t!("Kablonun sınırındasın ({0} Mbit/sn).", "This is the limit of the cable ({0} Mbit/s)."),
                    &[&link],
                ),
                false,
            ),
            Some(Limit::Line) => (
                icon::CHECK,
                fill(
                    t!(
                        "Hızı internet paketin belirliyor, evdeki bağlantın {0} Mbit/sn.",
                        "The speed is set by your internet plan. Your connection at home has {0} Mbit/s."
                    ),
                    &[&link],
                ),
                false,
            ),
            None => (icon::CHECK, t!("Test bitti.", "The test is done.").to_owned(), false),
        },
        _ => (
            icon::INFO,
            t!(
                "Yaklaşık 20 saniye sürer. Hızlı hatlarda 2 GB'a kadar veri harcar.",
                "Takes about 20 seconds and uses up to 2 GB on a fast line."
            )
            .to_owned(),
            false,
        ),
    };
    let h = ui.note_height(r.w, &say, 0.0);
    ui.note(r.top(h), mark, &say, warn, 0.0);
    r.gap(14.0);
    app.wifi.speed.area = r;

    let mut left = r.left((r.w - 14.0) * 0.46);
    r.left(14.0);
    ui.card(left);
    let down = shown.stage != Stage::Up;
    let ink = if down { (p.accent, p.blue) } else { (p.blue, 0xB4_5CFF) };
    let mut foot = left.take_bottom(68.0);
    let radius = (left.h / 2.0 - 20.0).min(left.w / 2.0 - 26.0).max(40.0);
    let (cx, cy) = (left.x + left.w / 2.0, left.y + (left.h / 2.0 + 8.0).max(24.0 + radius));
    const LINES: usize = 60;
    let lit = along(value) * LINES as f32;
    ui.c.ticks((cx, cy), (radius * 0.84, radius), radius * 0.030, (-130.0, 260.0), LINES, |i| {
        let color = lerp(ink.0, ink.1, i as f32 / (LINES - 1) as f32);
        lerp(p.hover, color, (lit - i as f32).clamp(0.0, 1.0))
    });
    if running {
        ui.c.arc(cx, cy, radius * 0.74, 2.5, -130.0, 130.0, p.hover);
        ui.c.arc(cx, cy, radius * 0.74, 2.5, -130.0, -130.0 + 260.0 * shown.part, ink.0);
    }
    let text = if shown.down.is_some() || running { number(value) } else { "–".into() };
    ui.center(rect(cx - 90.0, cy - 34.0, 180.0, 44.0), &text, Font::Huge, p.text);
    ui.center(rect(cx - 90.0, cy + 10.0, 180.0, 20.0), t!("Mbit/sn", "Mbit/s"), Font::Body, p.dim);
    let what = match (running, down) {
        (true, true) => t!("İndiriliyor", "Downloading"),
        (true, false) => t!("Yükleniyor", "Uploading"),
        _ => t!("İndirme", "Download"),
    };
    ui.center(rect(cx - 90.0, cy + 34.0, 180.0, 20.0), what, Font::Strong, ink.0);
    let label = if running {
        t!("Ölçülüyor…", "Measuring…")
    } else if shown.down.is_some() {
        t!("Yeniden ölç", "Test again")
    } else {
        t!("Testi başlat", "Start the test")
    };
    let w = ui.button_width(icon::PULSE, label);
    foot = rect(foot.x + (foot.w - w) / 2.0, foot.y + 14.0, w, 38.0);
    ui.enabled = !running;
    if ui.button(foot, id("speed", 0), icon::PULSE, label, Look::Primary) {
        app.act(Action::SpeedTest);
    }
    ui.enabled = true;

    let mut tiles = r.top(96.0);
    r.gap(14.0);
    let half = tiles.left((tiles.w - 14.0) / 2.0);
    tiles.left(14.0);
    let both = [
        (half, t!("İndirme", "Download"), shown.down, p.accent),
        (tiles, t!("Yükleme", "Upload"), shown.up, 0xB4_5CFF),
    ];
    for (c, name, v, ink) in both {
        ui.card(c);
        let mut b = c.pad(18.0, 14.0);
        ui.text(b.top(20.0), name, Font::Body, p.dim);
        b.gap(6.0);
        let text = v.map_or("–".into(), number);
        let w = ui.c.measure(&text, Font::Huge) + 8.0;
        let line = b.top(40.0);
        ui.text(rect(line.x, line.y, w, line.h), &text, Font::Huge, if v.is_some() { ink } else { p.dim });
        ui.text(rect(line.x + w, line.y + 14.0, 80.0, 20.0), t!("Mbit/sn", "Mbit/s"), Font::Small, p.dim);
    }
    ui.card(r);
    let mut b = r.pad(18.0, 14.0);
    let mut head = b.top(28.0);
    if shown.used > 0 {
        let used = crate::lang::size(shown.used, 1000);
        let text = fill(t!("harcanan: {0}", "used: {0}"), &[&used]);
        let w = ui.c.measure(&text, Font::Small) + 4.0;
        ui.right(head.take_right(w), &text, Font::Small, p.dim);
    }
    ui.text(head, t!("Hızın seyri", "Speed over time"), Font::Title, p.text);
    b.gap(10.0);
    if shown.curves[0].len() < 2 {
        return ui.center(b, t!("Test sırasında burada çizilir.", "Drawn here during the test."), Font::Body, p.dim);
    }
    let scale = b.left(48.0);
    let top = ceiling(most / 1.04);
    for v in [0.0, top / 2.0, top] {
        let y = b.bottom() - b.h * v / most;
        if y > b.y - 6.0 {
            ui.c.fill(rect(b.x, y, b.w, 1.0 / ui.c.scale), lerp(p.card, p.border, 0.8));
            ui.right(rect(scale.x, y - 9.0, 40.0, 18.0), &decimal(v, 0), Font::Small, p.dim);
        }
    }
    for (stage, curve, ink) in [(Stage::Down, &shown.curves[0], p.accent), (Stage::Up, &shown.curves[1], 0xB4_5CFF)] {
        let end = if shown.stage == stage { clock } else { f32::INFINITY };
        let mut line: Vec<(f32, f32)> = curve.iter().copied().take_while(|c| c.0 <= end).collect();
        if end.is_finite() {
            line.push((end, height(curve, end)));
        }
        for c in &mut line {
            let x = b.x + b.w * (c.0 / stage.seconds()).min(1.0);
            *c = (x, b.bottom() - b.h * (c.1 / most).min(1.0));
        }
        if line.len() > 1 {
            ui.c.area(&line, b.bottom(), ink, 0.14);
            ui.c.polyline(&line, 2.0, ink);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_moves_evenly() {
        // The speed is measured twenty times a second and drawn thirty times.
        let mut p = Progress::default();
        let mut d = Drawn::default();
        d.step(&p, 1000);
        let (mut before, mut step) = (0.0f32, 0.0f32);
        for i in 1..=300u64 {
            let t = i as f32 / 30.0;
            while p.curves[0].last().map_or(0.0, |c| c.0) + 0.05 <= t {
                let t = p.curves[0].last().map_or(0.0, |c| c.0) + 0.05;
                p.curves[0].push((t, 940.0 * (1.0 - (-t).exp())));
            }
            d.step(&p, 1000 + i * 1000 / 30);
            step = step.max((d.value - before).abs());
            before = d.value;
            assert!(d.moving && d.clock <= t);
        }
        assert!((d.value - 940.0).abs() < 2.0 && step < 40.0, "{} {step}", d.value);
        (p.stage, p.down) = (Stage::Done, Some(931.0));
        let steps = (1..200).take_while(|i| {
            d.step(&p, 11_000 + i * 33);
            d.moving
        });
        assert!(steps.count() < 60);
        assert_eq!((d.value, d.most), (931.0, 1000.0));
    }

    #[test]
    fn the_curve_and_its_scale() {
        let c = [(1.0, 10.0), (2.0, 20.0)];
        assert_eq!([0.5, 1.5, 9.0].map(|t| height(&c, t)), [10.0, 15.0, 20.0]);
        assert_eq!(height(&[], 1.0), 0.0);
        assert_eq!([0.0, 95.0, 100.0, 940.0, 2300.0].map(|v| ceiling(v).round()), [10.0, 100.0, 120.0, 1000.0, 3000.0]);
    }
}
