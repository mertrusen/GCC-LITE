//! A QR code that lets a guest's phone into the WiFi.

use super::super::gfx::{Font, Rect, rect};
use super::super::kit::{Look, Ui, icon, id};
use super::super::{Action, App};
use crate::net::guest::{Guest, Why};
use crate::qr::Code;
use crate::t;

#[derive(Default)]
pub struct View {
    /// Only while it is shown: the code holds the password.
    pub code: Option<Result<(Guest, Code), Why>>,
}

impl View {
    pub fn show(&mut self, guest: Result<Guest, Why>) {
        // The longest name and password still fit.
        self.code = Some(guest.and_then(|g| Code::new(&g.text).map(|c| (g, c)).ok_or(Why::Personal)));
    }
}

pub fn draw(app: &mut App, ui: &mut Ui, mut r: Rect) {
    let p = ui.p;
    r.h = r.h.min(400.0);
    ui.card(r);
    let mut b = r.pad(24.0, 24.0);
    let side = b.h.min(b.w * 0.5);
    let place = b.left(side);
    b.left(28.0);
    let square = rect(place.x, place.y, side, side);
    let code = app.wifi.guest.code.as_ref();
    match code {
        Some(Ok((_, code))) => {
            // Phones want dark on light, with an empty edge.
            ui.c.round(square, 12.0, 0xFF_FFFF);
            let s = ui.c.scale;
            let cells = code.size as f32 + 8.0;
            let cell = (side * s / cells).floor().max(1.0) / s;
            let at = |v: f32| (v * s).round() / s;
            let edge = (side - cell * code.size as f32) / 2.0;
            let (x0, y0) = (at(square.x + edge), at(square.y + edge));
            for y in 0..code.size {
                let mut x = 0;
                while x < code.size {
                    let run = (x..code.size).take_while(|&x| code.dark(x, y)).count();
                    if run > 0 {
                        let r = rect(x0 + cell * x as f32, y0 + cell * y as f32, cell * run as f32, cell);
                        ui.c.fill(r, 0x10_1418);
                    }
                    x += run + 1;
                }
            }
        }
        _ => {
            ui.c.card(square, 12.0, p.bg, p.border);
            ui.center(square, icon::QR, Font::IconLarge, p.faint);
        }
    }
    let shown = matches!(code, Some(Ok(_)));
    let name = app.wifi.link.as_ref().map(|l| l.ssid.clone()).filter(|s| !s.is_empty());
    let title = name.unwrap_or_else(|| t!("Misafir kodu", "Guest code").to_owned());
    ui.text(b.top(34.0), &title, Font::Heading, p.text);
    b.gap(6.0);
    let care = t!(
        "Kodda şifren var, ekran görüntüsünü paylaşma.",
        "The code contains your password. Do not share a screenshot of it."
    );
    let h = ui.c.paragraph_height(b.w, care, Font::Small);
    ui.c.paragraph(b.top(h), care, Font::Small, p.dim);
    b.gap(18.0);
    let label = if shown { t!("Kodu gizle", "Hide the code") } else { t!("Kodu göster", "Show the code") };
    let w = ui.button_width(icon::QR, label);
    let look = if shown { Look::Normal } else { Look::Primary };
    let button = b.top(38.0);
    if ui.button(rect(button.x, button.y, w, 38.0), id("guest", 0), icon::QR, label, look) {
        if shown {
            app.wifi.guest.code = None;
        } else {
            app.wifi.show_guest();
        }
    }
    b.gap(16.0);
    if let Some(Err(why)) = app.wifi.guest.code.as_ref().map(|c| c.as_ref().map(|_| ())) {
        let text = match why {
            Why::NoNetwork => t!(
                "Bağlı bir WiFi ağı yok ya da Windows adını göstermiyor. Konum izni kapalıysa Windows ayarlarından aç.",
                "There is no WiFi connection, or Windows does not show its name. If location access is off, turn it on in Windows settings."
            ),
            Why::Personal => t!(
                "Bu ağda herkesin kendi kullanıcı adı var, o yüzden kodla paylaşılamaz.",
                "Everybody has an own user name on this network, so a code cannot share it."
            ),
            Why::Locked => t!(
                "Windows bu ağın şifresini yalnızca yöneticiye gösteriyor.",
                "Windows shows the password of this network only to administrators."
            ),
        };
        let h = ui.note_height(b.w, text, 0.0);
        ui.note(b.top(h), icon::WARN, text, true, 0.0);
        b.gap(10.0);
        if *why == Why::Locked && !app.elevated {
            let label = t!("Yönetici olarak aç", "Restart as administrator");
            let w = ui.button_width(icon::SHIELD, label);
            let line = b.top(36.0);
            if ui.button(rect(line.x, line.y, w, 36.0), id("guest", 1), icon::SHIELD, label, Look::Normal) {
                app.act(Action::Elevate);
            }
        }
    }
}
