//! WiFi networks around here and the channels they use.

use super::super::gfx::{Font, Rect, lerp, rect};
use super::super::kit::{Look, Ui, icon, id};
use super::super::{Action, App};
use crate::color::hsv;
use crate::lang::fill;
use crate::net::channels::{Advice, Band, Network, advice};
use crate::t;

#[derive(Default)]
pub struct View {
    /// `Err` if Windows does not allow it
    pub found: Option<Result<Vec<Network>, ()>>,
    /// Chosen by the user, or else that of the own network
    pub band: Option<Band>,
    /// Ends of the search for new ones, ms
    pub until: u64,
}

impl View {
    fn shown(&self, all: &[Network]) -> Band {
        let own = all.iter().find(|n| n.own).map(Network::band);
        self.band.or(own).unwrap_or_default()
    }
}

/// dBm at the lower and upper edge of the picture
const FLOOR: f32 = -95.0;
const CEILING: f32 = -25.0;

pub fn draw(app: &mut App, ui: &mut Ui, mut r: Rect) {
    let p = ui.p;
    let all = match &app.wifi.channels.found {
        Some(Ok(all)) => all.clone(),
        Some(Err(())) => {
            let mut b = r.top(92.0);
            ui.card(b);
            b = b.pad(20.0, 16.0);
            let label = t!("İzni aç", "Allow");
            let w = ui.button_width("", label);
            let side = b.take_right(w);
            if ui.button(rect(side.x, side.y + 12.0, w, 36.0), id("location", 1), "", label, Look::Primary) {
                app.act(Action::Open("ms-settings:privacy-location".into()));
            }
            b.take_right(16.0);
            let why = t!(
                "Çevredeki ağları görmek için Windows konum izni gerekiyor.",
                "Windows needs the location permission to show the networks around you."
            );
            ui.c.paragraph(b, why, Font::Body, p.text);
            return;
        }
        None => Vec::new(),
    };
    let text = |channel: u32| {
        let text = t!(
            "Kanalın kalabalık. Şu an en sakini: {0}.",
            "Your channel is crowded. The quietest one right now is {0}."
        );
        fill(text, &[&channel])
    };
    let (mark, say, warn) = match advice(&all) {
        Advice::Nothing => (icon::INFO, t!("WiFi bağlı değil.", "WiFi is not connected.").to_owned(), false),
        Advice::Fine => (icon::CHECK, t!("Kanalın sakin.", "Your channel is quiet.").to_owned(), false),
        Advice::Faster(band) => (
            icon::INFO,
            fill(
                t!(
                    "Aynı ağ daha hızlı bir bantta da var: {0}. Ona bağlan.",
                    "The same network is here on a faster band: {0}. Connect to that one."
                ),
                &[&band.name()],
            ),
            true,
        ),
        Advice::Move(channel) => (icon::WARN, text(channel), true),
        Advice::Crowded => (
            icon::WARN,
            t!(
                "Bütün kanallar kalabalık. 5 ya da 6 GHz ağına geç.",
                "All channels are crowded. Use a 5 or 6 GHz network."
            )
            .to_owned(),
            true,
        ),
    };
    let h = ui.note_height(r.w, &say, 0.0);
    ui.note(r.top(h), mark, &say, warn, 0.0);
    r.gap(14.0);
    let list = Rect { y: r.y + r.h * 0.58 + 14.0, h: r.h * 0.42 - 14.0, ..r };
    spectrum(app, ui, rect(r.x, r.y, r.w, r.h * 0.58), &all);
    table(app, ui, list, &all);
}

/// A colour for each network that stays the same while it is shown
pub fn ink(ui: &Ui, n: &Network) -> u32 {
    if n.own {
        return ui.p.accent;
    }
    let hue = n.address.iter().fold(0u32, |h, &b| h.wrapping_mul(31).wrapping_add(b.into())) % 200;
    let (s, v) = if ui.p.dark { (0.50, 0.92) } else { (0.75, 0.62) };
    hsv(200.0 + hue as f32, s, v)
}

pub fn name(n: &Network) -> &str {
    if n.name.is_empty() { t!("Gizli ağ", "Hidden network") } else { &n.name }
}

fn spectrum(app: &mut App, ui: &mut Ui, r: Rect, all: &[Network]) {
    let p = ui.p;
    ui.card(r);
    let mut b = r.pad(18.0, 14.0);
    let mut head = b.top(34.0);
    let searching = app.wifi.channels.until > app.now;
    let label = if searching { t!("Aranıyor…", "Searching…") } else { t!("Yeniden ara", "Search again") };
    let w = ui.button_width(icon::SYNC, label);
    ui.enabled = !searching;
    if ui.button(head.take_right(w), id("scan", 0), icon::SYNC, label, Look::Normal) {
        app.wifi.search(app.now);
    }
    ui.enabled = true;
    head.take_right(12.0);
    let band = app.wifi.channels.shown(all);
    let count = |b: Band| all.iter().filter(|n| n.band() == b).count();
    let labels = Band::ALL.map(|b| format!("{} ({})", b.name(), count(b)));
    let at = Band::ALL.iter().position(|&b| b == band);
    if let Some(n) = ui.segment(head.take_right(330.0), "band", &labels.each_ref().map(String::as_str), at) {
        app.wifi.channels.band = Some(Band::ALL[n]);
    }
    ui.text(rect(head.x, head.y, head.w - 10.0, 30.0), t!("Kanallar", "Channels"), Font::Title, p.text);
    b.gap(12.0);

    let foot = b.take_bottom(20.0);
    let mut g = b;
    let left = g.left(40.0);
    let (from, to) = band.edges();
    let x = |mhz: u32| g.x + g.w * (mhz as f32 - from as f32) / (to - from) as f32;
    let y = |dbm: f32| g.bottom() - g.h * ((dbm - FLOOR) / (CEILING - FLOOR)).clamp(0.02, 1.0);
    for dbm in [-90, -70, -50, -30] {
        let at = y(dbm as f32);
        ui.c.fill(rect(g.x, at, g.w, 1.0 / ui.c.scale), lerp(p.card, p.border, 0.7));
        ui.text(rect(left.x, at - 9.0, 36.0, 18.0), &dbm.to_string(), Font::Small, p.dim);
    }
    ui.c.fill(rect(g.x, g.bottom(), g.w, 1.0 / ui.c.scale), p.border);
    for &c in band.marks() {
        ui.center(rect(x(band.center(c)) - 24.0, foot.y, 48.0, 20.0), &c.to_string(), Font::Small, p.dim);
    }
    // The weakest first, the own one on top
    let mut here: Vec<&Network> = all.iter().filter(|n| n.band() == band).collect();
    here.sort_by_key(|n| (n.own, n.signal));
    ui.c.set_clip(Some(rect(g.x, g.y - 20.0, g.w, g.h + 21.0)));
    for n in &here {
        let color = ink(ui, n);
        let (x0, x1, top) = (x(n.from), x(n.to), y(n.signal as f32));
        let dome: Vec<(f32, f32)> = (0..=40)
            .map(|i| {
                let t = i as f32 / 20.0 - 1.0;
                (x0 + (x1 - x0) * i as f32 / 40.0, g.bottom() - (g.bottom() - top) * (1.0 - t.powi(4)).sqrt())
            })
            .collect();
        ui.c.area(&dome, g.bottom(), color, if n.own { 0.30 } else { 0.13 });
        ui.c.polyline(&dome, if n.own { 2.4 } else { 1.5 }, color);
    }
    ui.c.set_clip(None);
    // Names where there is room, the strongest first
    let mut used: Vec<Rect> = Vec::new();
    for n in here.iter().rev() {
        let w = ui.c.measure(name(n), Font::Small) + 6.0;
        let middle = (x(n.from) + x(n.to)) / 2.0;
        let spot = rect((middle - w / 2.0).min(g.right() - w).max(g.x), y(n.signal as f32) - 19.0, w, 17.0);
        if used.iter().all(|u| spot.overlap(*u).w <= 0.0 || spot.overlap(*u).h <= 0.0) {
            ui.center(spot, name(n), Font::Small, if n.own { p.accent } else { p.text });
            used.push(spot);
        }
    }
    if here.is_empty() {
        let text = if app.wifi.channels.found.is_none() || searching {
            t!("Çevredeki ağlar aranıyor…", "Looking for networks around here…")
        } else {
            t!("Bu bantta bir ağ görünmüyor.", "There is no network on this band.")
        };
        ui.center(g, text, Font::Body, p.dim);
    }
}

fn table(app: &mut App, ui: &mut Ui, r: Rect, all: &[Network]) {
    const ROW: f32 = 28.0;
    let p = ui.p;
    ui.card(r);
    let mut b = r.pad(18.0, 10.0);
    let columns = |r: Rect| {
        let w = r.w;
        let cell = |from: f32, to: f32| rect(r.x + w * from, r.y, w * (to - from) - 8.0, r.h);
        [cell(0.0, 0.42), cell(0.42, 0.58), cell(0.58, 0.76), cell(0.76, 1.0)]
    };
    let names = [t!("Ağ", "Network"), t!("Kanal", "Channel"), t!("Genişlik", "Width"), t!("Sinyal", "Signal")];
    for (c, name) in columns(b.top(24.0)).into_iter().zip(names) {
        ui.text(c, name, Font::Small, p.dim);
    }
    let band = app.wifi.channels.shown(all);
    let mut here: Vec<&Network> = all.iter().filter(|n| n.band() == band).collect();
    here.sort_by_key(|n| (!n.own, -n.signal));
    ui.scroll(id("networks", 0), b, ROW * here.len() as f32, |ui, mut r| {
        for n in here {
            let row = r.top(ROW);
            let [who, channel, width, signal] = columns(row);
            let color = ink(ui, n);
            ui.c.round(rect(who.x, who.y + 10.0, 8.0, 8.0), 4.0, color);
            let who = rect(who.x + 16.0, who.y, who.w - 16.0, who.h);
            let (font, text) = if n.own { (Font::Strong, p.accent) } else { (Font::Body, p.text) };
            ui.text(who, name(n), font, text);
            ui.text(channel, &n.channel.to_string(), Font::Body, p.text);
            ui.text(width, &format!("{} MHz", n.to - n.from), Font::Body, p.dim);
            let bar = rect(signal.x + 62.0, signal.y + 11.0, (signal.w - 62.0).max(0.0), 6.0);
            ui.text(signal, &format!("{} dBm", n.signal), Font::Body, p.dim);
            let k = ((n.signal as f32 - FLOOR) / (CEILING - FLOOR)).clamp(0.03, 1.0);
            ui.c.round(bar, 3.0, p.raised);
            ui.c.round(rect(bar.x, bar.y, bar.w * k, bar.h), 3.0, color);
        }
    });
}
