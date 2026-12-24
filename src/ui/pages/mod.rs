//! The pages.

pub mod cable;
pub mod channels;
pub mod check;
pub mod devices;
pub mod disks;
pub mod drops;
pub mod fans;
pub mod guest;
pub mod home;
pub mod latency;
pub mod lights;
pub mod memory;
pub mod past;
pub mod processor;
pub mod profiles;
pub mod radar;
pub mod settings;
pub mod speed;
pub mod system;
pub mod updates;
pub mod wifi;

use super::gfx::{Font, Rect, rect};
use super::kit::{Look, Ui, icon, id};
use super::{Action, App, Page, hw_error};
use crate::hw::HwError;
use crate::t;
use crate::worker::Status;

/// Title of a page and a line below it, if there is something to say. Returns the
/// space that is left.
fn header(ui: &mut Ui, mut r: Rect, title: &str, sub: &str) -> Rect {
    let p = ui.p;
    ui.text(r.top(34.0), title, Font::Heading, p.text);
    if !sub.is_empty() {
        ui.text(r.top(24.0), sub, Font::Body, p.dim);
    }
    r.gap(14.0);
    r
}

/// The same for a page inside of the System page, with a way back.
fn header_inside(app: &mut App, ui: &mut Ui, r: Rect, title: &str, sub: &str) -> Rect {
    if ui.icon_button(rect(r.x, r.y + 2.0, 32.0, 32.0), id("back", 0), icon::BACK) {
        app.go(Page::System);
    }
    let inner = header(ui, rect(r.x + 44.0, r.y, r.w - 44.0, r.h), title, sub);
    rect(r.x, inner.y, r.w, inner.h)
}

/// If the fan chip cannot be reached, shows why and what helps. If the hardware is
/// ready it returns `false` and draws nothing.
fn hardware_gate(app: &mut App, ui: &mut Ui, r: &mut Rect) -> bool {
    let p = ui.p;
    let error = match app.hw.status {
        Status::Ready => return false,
        Status::Opening => {
            let b = r.top(76.0);
            ui.card(b);
            ui.center(b, t!("Fan çipi okunuyor…", "Reading the fan chip…"), Font::Body, p.dim);
            return true;
        }
        Status::Failed(e) => e,
    };
    let mut b = r.top(96.0);
    ui.card(b);
    b = b.pad(20.0, 16.0);
    ui.center(
        b.left(28.0),
        if error == HwError::AccessDenied { icon::SHIELD } else { icon::WARN },
        Font::IconLarge,
        p.warn,
    );
    b.left(18.0);
    if error == HwError::AccessDenied {
        let label = t!("Yönetici olarak aç", "Restart as administrator");
        let w = ui.button_width(icon::SHIELD, label);
        let side = b.take_right(w);
        if ui.button(rect(side.x, side.y + 14.0, w, 36.0), id("administrator", 0), icon::SHIELD, label, Look::Primary) {
            app.act(Action::Elevate);
        }
        b.take_right(20.0);
        ui.text(
            b.top(24.0),
            t!("Fanlar için yönetici izni gerekiyor", "Fans need administrator rights"),
            Font::Title,
            p.text,
        );
        let why = t!("Öteki sayfalar bu izin olmadan da çalışır.", "The other pages work without them.");
        ui.c.paragraph(b, why, Font::Body, p.dim);
    } else {
        ui.text(b.top(24.0), t!("Fan çipine ulaşılamadı", "Could not reach the fan chip"), Font::Title, p.text);
        let why = if error == HwError::NoInterface {
            t!("Bu kartta desteklenen bir fan çipi bulunamadı.", "No supported fan chip was found on this board.")
                .to_string()
        } else {
            hw_error(error)
        };
        ui.c.paragraph(b, &why, Font::Body, p.dim);
    }
    true
}
