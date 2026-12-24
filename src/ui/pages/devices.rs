//! What is connected to the router right now.

use super::super::App;
use super::super::gfx::{Font, Rect, rect};
use super::super::kit::{Look, Ui, icon, id};
use crate::lang::fill;
use crate::net::devices::{Device, Found, Kind, Search};
use crate::t;

#[derive(Default)]
pub struct View {
    search: Option<Search>,
    pub found: Found,
}

impl View {
    pub fn sample(&mut self) {
        let search = self.search.get_or_insert_with(|| Search::start(|| ()));
        if !self.found.done {
            let new = search.found();
            // The old list stays until the new one is there.
            if new.list.is_some() || new.done {
                self.found = Found { list: new.list.or(self.found.list.take()), ..new };
            }
        }
    }

    fn again(&mut self) {
        // The next sample starts it.
        (self.search, self.found.done, self.found.progress) = (None, false, 0.0);
    }
}

pub fn title(d: &Device) -> String {
    let own = match d.kind {
        Kind::Router => t!("Modem", "Router").to_owned(),
        Kind::This => t!("Bu bilgisayar", "This computer").to_owned(),
        Kind::Other if d.is_private() => t!("Telefon ya da tablet olabilir", "Perhaps a phone or tablet").to_owned(),
        Kind::Other => match d.maker() {
            Some(maker) => fill(t!("{0} cihazı", "{0} device"), &[&maker]),
            None => t!("Bilinmeyen cihaz", "Unknown device").to_owned(),
        },
    };
    match (&d.name, d.kind) {
        (Some(n), Kind::Other) => n.clone(),
        (Some(n), _) => format!("{own}  ·  {n}"),
        (None, _) => own,
    }
}

pub fn draw(app: &mut App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    let Found { list, progress, done } = &app.wifi.devices.found;
    let (done, progress, list) = (*done, *progress, list.clone().unwrap_or_default());
    ui.card(r);
    let mut b = r.pad(18.0, 14.0);
    let mut head = b.top(34.0);
    let label = if done { t!("Yeniden ara", "Search again") } else { t!("Aranıyor…", "Searching…") };
    let w = ui.button_width(icon::SYNC, label);
    ui.enabled = done;
    if ui.button(head.take_right(w), id("devices", 0), icon::SYNC, label, Look::Normal) {
        app.wifi.devices.again();
    }
    ui.enabled = true;
    let text = if list.is_empty() {
        t!("Ağdaki cihazlar", "Devices on the network").to_owned()
    } else {
        fill(t!("Ağda {0} cihaz var", "{0} devices on the network"), &[&list.len()])
    };
    ui.text(rect(head.x, head.y, head.w - 10.0, 30.0), &text, Font::Title, p.text);
    b.gap(6.0);
    let bar = b.top(3.0);
    if !done {
        ui.c.round(bar, 1.5, p.raised);
        ui.c.round(rect(bar.x, bar.y, bar.w * progress.clamp(0.02, 1.0), bar.h), 1.5, p.accent);
    }
    b.gap(6.0);
    if list.is_empty() {
        let text = if done {
            t!("Bağlı bir ağ bulunamadı.", "No connected network was found.")
        } else {
            t!("Cihazlar aranıyor…", "Looking for devices…")
        };
        return ui.center(b, text, Font::Body, p.dim);
    }
    const ROW: f32 = 46.0;
    ui.scroll(id("device list", 0), b, ROW * list.len() as f32, |ui, mut r| {
        for d in &list {
            let mut row = r.top(ROW);
            ui.c.fill(rect(row.x, row.y, row.w, 1.0 / ui.c.scale), p.border);
            let mark = match d.kind {
                Kind::Router => icon::WIFI,
                Kind::This => icon::SCREEN,
                Kind::Other if d.is_private() => icon::PHONE,
                Kind::Other => icon::DEVICE,
            };
            let ink = if d.kind == Kind::Other { p.dim } else { p.accent };
            ui.center(row.left(26.0), mark, Font::Icon, ink);
            row.left(12.0);
            ui.right(row.take_right(150.0), &d.address(), Font::Small, p.dim);
            let ip = d.ip.map(|n| n.to_string()).join(".");
            ui.right(row.take_right(130.0), &ip, Font::Body, p.text);
            row.take_right(12.0);
            let known = d.name.is_some() || d.kind != Kind::Other || d.maker().is_some();
            let font = if known { Font::Strong } else { Font::Body };
            let name = title(d);
            let w = (ui.c.measure(&name, font) + 14.0).min(row.w);
            ui.text(row.left(w), &name, font, if known { p.text } else { p.dim });
            // Once is enough.
            let more = d.about().filter(|m| d.kind != Kind::This && !name.to_lowercase().contains(&m.to_lowercase()));
            if let Some(more) = more {
                ui.text(row, more, Font::Small, p.dim);
            }
        }
    });
}
