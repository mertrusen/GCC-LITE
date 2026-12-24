//! Ethernet: what the cable delivers.

use std::collections::VecDeque;

use super::super::App;
use super::super::gfx::{Font, Rect, lerp, rect};
use super::super::kit::{Look, Ui, icon, id};
use super::system::rate;
use super::wifi::Tab;
use crate::lang::decimal;
use crate::net::cable::{self, Port};
use crate::t;

/// Seconds in the graph
const KEEP: usize = 60;

#[derive(Default)]
pub struct View {
    pub ports: Option<Vec<Port>>,
    /// Bytes per second, received and sent
    pub traffic: VecDeque<(f32, f32)>,
}

impl View {
    pub fn sample(&mut self) {
        let now = cable::ports();
        let before = self.ports.as_ref().and_then(|p| p.first());
        match now.first().zip(before).and_then(|(b, a)| b.since(a)) {
            Some(t) if now[0].connected => {
                if self.traffic.len() > KEEP {
                    self.traffic.pop_front();
                }
                self.traffic.push_back(t);
            }
            _ => self.traffic.clear(),
        }
        self.ports = Some(now);
    }

    /// The adapter with a cable in it
    pub fn connected(&self) -> Option<&Port> {
        self.ports.as_ref()?.first().filter(|p| p.connected)
    }
}

/// `2,5 Gbit/s`, `100 Mbit/s`
fn speed(mbit: u32) -> String {
    match mbit {
        0..1000 => format!("{mbit} Mbit/s"),
        _ if mbit.is_multiple_of(1000) => format!("{} Gbit/s", mbit / 1000),
        _ => format!("{} Gbit/s", decimal(mbit as f32 / 1000.0, 1)),
    }
}

pub fn draw(app: &mut App, ui: &mut Ui, mut r: Rect) {
    let Some(ports) = &app.wifi.cable.ports else { return };
    let Some(port) = ports.first().cloned() else {
        let text = t!("Bu bilgisayarda kablolu ağ girişi bulunamadı.", "This computer has no Ethernet port.");
        let h = ui.note_height(r.w, text, 0.0);
        return ui.note(r.top(h), icon::INFO, text, false, 0.0);
    };
    let (mark, text, warn) = if !port.connected {
        (icon::INFO, t!("Kablo takılı değil.", "No cable is plugged in."), false)
    } else if port.is_slow() {
        (
            icon::WARN,
            t!(
                "Kablo gigabit hızına çıkamıyor. Başka bir kablo ya da port dene.",
                "The cable does not reach gigabit speed. Try another cable or port."
            ),
            true,
        )
    } else if port.damaged > 100 {
        (
            icon::WARN,
            t!(
                "Hasarlı paketler geldi. Kabloyu ve fişlerini kontrol et.",
                "Damaged packets have arrived. Check the cable and its plugs."
            ),
            true,
        )
    } else {
        (
            icon::CHECK,
            t!("Kablo tam hızda ve temiz çalışıyor.", "The cable runs at full speed and without errors."),
            false,
        )
    };
    let h = ui.note_height(r.w, text, 0.0);
    ui.note(r.top(h), mark, text, warn, 0.0);
    r.gap(14.0);
    facts(app, ui, r.top(128.0), &port);
    r.gap(14.0);
    traffic(app, ui, r);
}

fn facts(app: &mut App, ui: &mut Ui, r: Rect, port: &Port) {
    let p = ui.p;
    ui.card(r);
    let mut b = r.pad(20.0, 14.0);
    let mut head = b.top(34.0);
    if port.connected {
        let label = t!("Gecikmeyi ölç", "Measure latency");
        let w = ui.button_width(icon::PULSE, label);
        if ui.button(head.take_right(w), id("cable latency", 0), icon::PULSE, label, Look::Normal) {
            app.wifi.tab = Tab::Latency;
        }
        head.take_right(12.0);
    }
    ui.text(rect(head.x, head.y, head.w, 28.0), &port.name, Font::Title, p.text);
    b.gap(10.0);
    let now = app.wifi.cable.traffic.back().copied();
    let some = |v: Option<String>| v.unwrap_or("–".into());
    let on = |s: String| some(port.connected.then_some(s));
    let cells = [
        (t!("Bağlantı hızı", "Link speed"), on(speed(port.speed)), if port.is_slow() { p.warn } else { p.text }),
        (
            t!("Hasarlı paket", "Damaged packets"),
            on(port.damaged.to_string()),
            if port.damaged > 100 { p.warn } else { p.text },
        ),
        (t!("İndirme", "Download"), some(now.map(|n| rate(n.0))), p.text),
        (t!("Yükleme", "Upload"), some(now.map(|n| rate(n.1))), p.text),
    ];
    let w = b.w / cells.len() as f32;
    for (name, value, ink) in cells {
        let c = b.left(w);
        ui.text(rect(c.x, c.y, w - 10.0, 20.0), name, Font::Small, p.dim);
        ui.text(rect(c.x, c.y + 20.0, w - 10.0, 28.0), &value, Font::Title, ink);
    }
}

fn traffic(app: &App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    ui.card(r);
    let mut b = r.pad(20.0, 14.0);
    let mut head = b.top(28.0);
    let lines = [(t!("İndirme", "Download"), p.accent), (t!("Yükleme", "Upload"), p.blue)];
    for (name, ink) in lines.into_iter().rev() {
        let w = ui.c.measure(name, Font::Small);
        let c = head.take_right(w + 34.0);
        ui.c.round(rect(c.x, c.y + 12.0, 12.0, 4.0), 2.0, ink);
        ui.text(rect(c.x + 18.0, c.y, w + 6.0, 28.0), name, Font::Small, p.dim);
    }
    ui.text(head, t!("Son bir dakikanın trafiği", "Traffic of the last minute"), Font::Title, p.text);
    b.gap(12.0);
    let all = &app.wifi.cable.traffic;
    let most = all.iter().fold(0.0f32, |m, t| m.max(t.0).max(t.1));
    // 128 KB, doubled until it fits
    let top = std::iter::successors(Some(131_072.0f32), |t| Some(t * 2.0)).find(|t| *t >= most).unwrap_or(most);
    let left = b.left(76.0);
    for i in 0..=2 {
        let y = b.bottom() - 6.0 - (b.h - 14.0) * i as f32 / 2.0;
        ui.c.fill(rect(b.x, y, b.w, 1.0 / ui.c.scale), lerp(p.card, p.border, 0.8));
        ui.text(rect(left.x, y - 9.0, 72.0, 18.0), &rate(top * i as f32 / 2.0), Font::Small, p.dim);
    }
    let step = b.w / KEEP as f32;
    let x0 = b.right() - step * all.len().saturating_sub(1) as f32;
    let y = |v: f32| b.bottom() - 6.0 - (b.h - 14.0) * (v / top).min(1.0);
    for (n, ink) in [(1, p.blue), (0, p.accent)] {
        let pts: Vec<(f32, f32)> =
            all.iter().enumerate().map(|(i, t)| (x0 + step * i as f32, y(if n == 0 { t.0 } else { t.1 }))).collect();
        if pts.len() > 1 {
            ui.c.area(&pts, b.bottom() - 6.0, ink, 0.16);
            ui.c.polyline(&pts, 2.0, ink);
        }
    }
    if all.is_empty() && app.wifi.cable.connected().is_none() {
        ui.center(b, t!("Kablo bekleniyor", "Waiting for a cable"), Font::Body, p.dim);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speeds() {
        assert_eq!([100, 1000, 10_000].map(speed), ["100 Mbit/s", "1 Gbit/s", "10 Gbit/s"]);
        assert!(speed(2500).ends_with("5 Gbit/s"));
    }
}
