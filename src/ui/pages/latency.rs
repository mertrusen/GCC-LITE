//! Second half of the WiFi page: live latency and the gaming mode.

use super::super::gfx::{Font, Rect, rect};
use super::super::kit::{Look, Ui, icon, id};
use super::super::{Action, App};
use crate::lang::decimal;
use crate::net::latency::{KEEP, Monitor, Route, Series, Verdict, verdict};
use crate::t;

#[derive(Default)]
pub struct View {
    pub monitor: Option<Monitor>,
    pub router: Series,
    pub internet: Series,
}

impl View {
    pub fn sample(&mut self) {
        if let Some(m) = &self.monitor {
            m.take(&mut self.router, &mut self.internet);
        }
    }

    fn start(&mut self, route: Route) {
        *self = View { monitor: Some(Monitor::start(route)), ..View::default() };
    }
}

pub fn draw(app: &mut App, ui: &mut Ui, mut r: Rect) {
    let game = Rect { y: r.bottom() - 86.0, h: 86.0, ..r };
    r.h -= 86.0 + 14.0;
    let state = verdict(&app.wifi.latency.router, &app.wifi.latency.internet);
    let running = app.wifi.latency.monitor.is_some();
    let (mark, text, warn) = match state {
        Verdict::Wait if running => (icon::INFO, t!("Ölçülüyor…", "Measuring…"), false),
        Verdict::Wait => (
            icon::INFO,
            t!(
                "Takılmanın nereden geldiğini bul: modeme ve internete aynı anda ping atılır, ikisi yan yana gösterilir.",
                "Find out where the lag comes from: your router and the internet are pinged at once and shown side by side."
            ),
            false,
        ),
        Verdict::Good => (
            icon::CHECK,
            t!(
                "Bağlantın iyi: WiFi de internet de düzgün yanıt veriyor.",
                "Your connection is fine: both WiFi and internet answer steadily."
            ),
            false,
        ),
        Verdict::Wifi => (
            icon::WARN,
            t!(
                "Gecikme WiFi'den geliyor. Pusulayla anteni çevir, modeme yaklaş ya da 5 veya 6 GHz ağına geç.",
                "The lag comes from the WiFi. Turn the antenna with the compass, move closer to the router, or use its 5 or 6 GHz network."
            ),
            true,
        ),
        Verdict::Provider => (
            icon::WARN,
            t!(
                "WiFi'n iyi; gecikme modemden sonra, internet hattında oluşuyor. Anteni çevirmek bunu değiştirmez.",
                "Your WiFi is fine; the lag starts behind the router, on the internet line. Turning the antenna will not change it."
            ),
            true,
        ),
        Verdict::NoInternet => (
            icon::WARN,
            t!(
                "Modeme ulaşılıyor ama internetten yanıt gelmiyor.",
                "The router can be reached, but the internet does not answer."
            ),
            true,
        ),
        Verdict::RouterSilent => (
            icon::INFO,
            t!(
                "Modemin ping'e yanıt vermiyor, bu yüzden WiFi ayrıca ölçülemiyor. İnternet gecikmesi aşağıda.",
                "Your router does not answer pings, so the WiFi cannot be measured on its own. The internet latency is below."
            ),
            false,
        ),
    };
    let h = ui.note_height(r.w, text, 0.0);
    ui.note(r.top(h), mark, text, warn, 0.0);
    r.gap(14.0);
    chart(app, ui, r);
    game_card(app, ui, game);
}

fn milliseconds(v: f32) -> String {
    format!("{} ms", decimal(v, if v < 9.95 { 1 } else { 0 }))
}

fn chart(app: &mut App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    ui.card(r);
    let mut b = r.pad(20.0, 14.0);
    let mut head = b.top(34.0);
    let running = app.wifi.latency.monitor.is_some();
    let label = if running { t!("Durdur", "Stop") } else { t!("Başlat", "Start") };
    let w = ui.button_width("", label);
    let look = if running { Look::Normal } else { Look::Primary };
    ui.enabled = running || app.wifi.signal.is_some();
    if ui.button(head.take_right(w), id("latency", 0), "", label, look) {
        if running {
            app.wifi.latency.monitor = None;
        } else if let Some(route) = app.wifi.route() {
            app.wifi.latency.start(route);
        } else {
            app.say(t!("WiFi üzerinden bir modem bulunamadı.", "No router was found over the WiFi."), true);
        }
    }
    ui.enabled = true;
    ui.text(head, t!("Gecikme", "Latency"), Font::Title, p.text);
    b.gap(8.0);

    let v = &app.wifi.latency;
    let lines = [(t!("Modem", "Router"), &v.router, p.accent), (t!("İnternet", "Internet"), &v.internet, p.blue)];
    let mut facts = b.top(50.0);
    let half = facts.w / 2.0;
    for (name, series, color) in &lines {
        let mut c = facts.left(half);
        ui.c.disc(c.x + 5.0, c.y + 11.0, 4.5, *color);
        c.left(18.0);
        ui.text(rect(c.x, c.y, 90.0, 22.0), name, Font::Strong, p.text);
        let Some(s) = series.stats() else {
            ui.text(rect(c.x, c.y + 24.0, c.w, 20.0), "–", Font::Body, p.dim);
            continue;
        };
        ui.text(rect(c.x + 84.0, c.y, c.w - 84.0, 22.0), &milliseconds(s.typical), Font::Title, p.text);
        let lost = format!("{} {}", t!("kayıp", "lost"), super::home::percent(s.lost.ceil() as u8));
        let text = format!("{} {}  ·  {lost}", t!("en kötü", "worst"), milliseconds(s.worst));
        ui.text(rect(c.x, c.y + 24.0, c.w, 20.0), &text, Font::Small, p.dim);
    }
    b.gap(8.0);
    if b.h < 40.0 {
        return;
    }

    // The scale fits the slowest answer, in steps the eye knows.
    let most = lines.iter().flat_map(|l| l.1.times.iter().copied().flatten()).fold(0.0, f32::max);
    let top = [20.0, 50.0, 100.0, 200.0, 500.0].into_iter().find(|&t| most <= t).unwrap_or(1000.0);
    let g = rect(b.x + 38.0, b.y + 8.0, b.w - 38.0, b.h - 16.0);
    for i in 0..=2 {
        let y = g.y + g.h * i as f32 / 2.0;
        ui.c.fill(rect(g.x, y - 0.5, g.w, 1.0), p.border);
        let value = format!("{:.0}", top * (2 - i) as f32 / 2.0);
        ui.text(rect(b.x, y - 9.0, 34.0, 18.0), &value, Font::Small, p.dim);
    }
    let step = g.w / (KEEP - 1) as f32;
    for (_, series, color) in lines.iter().rev() {
        let x0 = g.right() - step * series.times.len().saturating_sub(1) as f32;
        let mut run: Vec<(f32, f32)> = Vec::new();
        for (i, ms) in series.times.iter().enumerate() {
            let x = x0 + step * i as f32;
            match ms {
                Some(ms) => run.push((x, g.bottom() - g.h * (ms / top).min(1.0))),
                // A lost ping leaves a gap in the line and a mark below it.
                None => {
                    ui.c.polyline(&run, 2.0, *color);
                    run.clear();
                    ui.c.fill(rect(x - 1.0, g.bottom() - 7.0, 2.0, 7.0), p.bad);
                }
            }
        }
        if run.len() > 1 {
            ui.c.polyline(&run, 2.0, *color);
        }
    }
}

fn game_card(app: &mut App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    ui.card(r);
    let mut b = r.pad(20.0, 12.0);
    let c = b.take_right(60.0);
    b.take_right(16.0);
    ui.text(b.top(24.0), t!("Oyun modu", "Gaming mode"), Font::Title, p.text);
    let text = t!(
        "Bağlıyken başka ağ aramayı ve kartın güç tasarrufunu durdurur; ani gecikme sıçramalarını azaltabilir. \
         Program tepside açık kaldığı sürece geçerlidir, kapanınca Windows eski haline döndürür.",
        "Stops the adapter from looking for other networks and from saving power while connected, which can reduce lag spikes. \
         It works as long as the program runs in the tray; Windows takes it back afterwards."
    );
    ui.c.paragraph(b, text, Font::Small, p.dim);
    if ui.toggle(c, id("gaming mode", 0), app.cfg.wifi_game) {
        app.cfg.wifi_game ^= true;
        app.act(Action::GameMode);
        app.act(Action::Save);
    }
}
