//! The pages.

pub mod disks;
pub mod fans;
pub mod home;
pub mod latency;
pub mod lights;
pub mod memory;
pub mod profiles;
pub mod settings;
pub mod system;
pub mod updates;
pub mod wifi;

use super::gfx::{Font, Rect, rect};
use super::kit::{Look, Ui, icon, id};
use super::{Action, App, hw_error};
use crate::hw::HwError;
use crate::t;
use crate::worker::Status;

/// Title of a page and the line below it. Returns the space that is left.
fn header(ui: &mut Ui, mut r: Rect, title: &str, sub: &str) -> Rect {
    let p = ui.p;
    ui.text(r.top(34.0), title, Font::Heading, p.text);
    ui.text(r.top(24.0), sub, Font::Body, p.dim);
    r.gap(14.0);
    r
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
        let why = t!(
            "Windows, fan çipine yalnızca yönetici olarak açılan programların ulaşmasına izin verir. \
             Öteki sayfalar bu izin olmadan da çalışır.",
            "Windows only lets programs running as administrator reach the fan chip. \
             The other pages work without it."
        );
        ui.c.paragraph(b, why, Font::Body, p.dim);
    } else {
        ui.text(b.top(24.0), t!("Fan çipine ulaşılamadı", "Could not reach the fan chip"), Font::Title, p.text);
        let why = if error == HwError::NoInterface {
            t!(
                "Bu kartta desteklenen bir fan çipi ya da BIOS arayüzü bulunamadı. Diğer sayfalar yine çalışır.",
                "No supported fan chip or BIOS interface was found on this board. The other pages still work."
            )
            .to_string()
        } else {
            hw_error(error)
        };
        ui.c.paragraph(b, &why, Font::Body, p.dim);
    }
    true
}
