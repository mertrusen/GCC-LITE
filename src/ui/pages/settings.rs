//! The settings page.

use super::super::gfx::{Font, Rect, rect};
use super::super::kit::{Look, Ui, id};
use super::super::{Action, App};
use super::header;
use crate::config::Theme;
use crate::lang::{self, Lang};
use crate::service::Service;
use crate::startup::Start;
use crate::t;
use crate::{NAME, VERSION, install};

const ROW: f32 = 60.0;

pub fn draw(app: &mut App, ui: &mut Ui, r: Rect) {
    let sub = t!("Değişiklikler hemen uygulanır.", "Changes apply immediately.");
    let r = header(ui, r, t!("Ayarlar", "Settings"), sub);
    let label = t!("Ayar klasörünü aç", "Open settings folder");
    let w = ui.button_width("", label);
    // The text at the end sets the height; the scroll bar may take some width.
    let about = ui.c.paragraph_height(r.w - 12.0 - 36.0 - w - 24.0, about_text(), Font::Small) + 54.0;
    let rows = 6.0 + f32::from(app.gcc != Service::Missing) + f32::from(!install::is_this());
    let stale = if is_stale(app) { ROW + 26.0 } else { 0.0 };
    ui.scroll(id("settings", 0), r, rows * ROW + 24.0 + 28.0 + stale + about, |ui, r| content(app, ui, r, about, w));
}

fn is_stale(app: &App) -> bool {
    app.elevated && app.start.is_some_and(|s| s.stale)
}

fn about_text() -> &'static str {
    t!(
        "MIT lisanslı, açık kaynak. GIGABYTE ile bağlantısı yoktur; GIGABYTE ve AORUS, GIGA-BYTE Technology şirketinin markalarıdır. \
         Donanım ayarlarını değiştirmek kendi sorumluluğundadır.",
        "Open source under the MIT license. Not affiliated with GIGABYTE; GIGABYTE and AORUS are trademarks of GIGA-BYTE Technology. \
         You change hardware settings at your own risk."
    )
}

fn content(app: &mut App, ui: &mut Ui, mut r: Rect, about_height: f32, folder_width: f32) {
    let card = r.top(2.0 * ROW + 12.0);
    ui.card(card);
    let mut b = card.pad(18.0, 6.0);
    let c = row(ui, &mut b, t!("Dil", "Language"), "", 300.0);
    let at = match app.cfg.lang {
        Lang::Auto => 0,
        Lang::Turkish => 1,
        Lang::English => 2,
    };
    if let Some(n) = ui.segment(c, "language", &[t!("Otomatik", "Automatic"), "Türkçe", "English"], Some(at)) {
        app.cfg.lang = [Lang::Auto, Lang::Turkish, Lang::English][n];
        lang::set(app.cfg.lang);
        app.act(Action::Save);
        app.act(Action::Restyle);
    }
    let c = row(ui, &mut b, t!("Görünüm", "Theme"), "", 300.0);
    let at = match app.cfg.theme {
        Theme::Auto => 0,
        Theme::Dark => 1,
        Theme::Light => 2,
    };
    let names = [t!("Otomatik", "Automatic"), t!("Koyu", "Dark"), t!("Açık", "Light")];
    if let Some(n) = ui.segment(c, "theme", &names, Some(at)) {
        app.cfg.theme = [Theme::Auto, Theme::Dark, Theme::Light][n];
        app.act(Action::Save);
        app.act(Action::Restyle);
    }
    r.gap(14.0);

    let gcc = app.gcc != Service::Missing;
    let portable = !install::is_this();
    let card = r.top((4.0 + f32::from(gcc) + f32::from(portable)) * ROW + 12.0);
    ui.card(card);
    let mut b = card.pad(18.0, 6.0);
    let start = app.start.unwrap_or_default();
    if portable {
        let label = t!("Kur…", "Install…");
        let w = ui.button_width("", label);
        let about = t!(
            "Başlat menüsüne ekler ve Windows ile başlayabilmesini sağlar.",
            "Adds it to the Start menu and lets it start with Windows."
        );
        let name = t!("Bu kopya kurulu değil", "This copy is not installed");
        let c = row(ui, &mut b, name, about, w);
        if ui.button(c, id("install", 0), "", label, Look::Normal) {
            app.act(Action::Setup);
        }
    }
    let about = if !app.elevated {
        t!("Değiştirmek için programı yönetici olarak aç.", "Restart as administrator to change this.")
    } else {
        match start.start {
            Start::Off if portable => t!(
                "Açarsan program önce Program Files'a kurulur.",
                "Switching this on installs the program to Program Files."
            ),
            Start::Off => {
                t!("Fan ve ışık ayarların açılışta uygulanmaz.", "Fan and light settings are not applied at startup.")
            }
            Start::Apply => t!(
                "Ayarları uygular ve kapanır; arkada program kalmaz.",
                "Applies the settings and closes; nothing stays running."
            ),
            Start::Tray => t!(
                "Tepside bekler ve yeni sürümleri haber verir.",
                "Waits in the tray and tells you about new versions."
            ),
        }
    };
    let c = row(ui, &mut b, t!("Windows ile başlat", "Start with Windows"), about, 366.0);
    let names = [t!("Kapalı", "Off"), t!("Uygula ve kapan", "Apply and close"), t!("Tepside", "In tray")];
    let all = [Start::Off, Start::Apply, Start::Tray];
    let at = all.iter().position(|&s| s == start.start);
    ui.enabled = app.elevated && app.start.is_some();
    if let Some(n) = ui.segment(c, "startup", &names, at) {
        app.act(Action::SetStart(all[n]));
    }
    ui.enabled = true;
    let about = t!(
        "Çarpıya basınca pencere gizlenir, program tepside kalır.",
        "The close button hides the window and keeps the program in the tray."
    );
    let c = row(ui, &mut b, t!("Kapatınca tepside kal", "Stay in the tray when closed"), about, 60.0);
    if ui.toggle(c, id("tray", 0), app.cfg.close_to_tray) {
        app.cfg.close_to_tray ^= true;
        app.act(Action::Save);
    }
    let about = t!("Günde bir kez GIGABYTE'ın listesine bakar.", "Looks at GIGABYTE's list once a day.");
    let c = row(ui, &mut b, t!("Güncellemeleri kendiliğinden denetle", "Check for updates automatically"), about, 60.0);
    if ui.toggle(c, id("automatic", 0), app.cfg.check_updates) {
        app.cfg.check_updates ^= true;
        app.act(Action::Save);
    }
    let about = t!(
        "Günde bir kez SMART kayıtlarına bakar, sorun görürse haber verir.",
        "Looks at the SMART records once a day and tells you about problems."
    );
    let c = row(ui, &mut b, t!("Disk sağlığını izle", "Watch the health of the drives"), about, 60.0);
    if ui.toggle(c, id("watch drives", 0), app.cfg.disk_watch) {
        app.cfg.disk_watch ^= true;
        app.act(Action::Save);
    }
    if gcc {
        let about = match (app.elevated, app.gcc) {
            (false, _) => {
                t!("Değiştirmek için programı yönetici olarak aç.", "Restart as administrator to change this.")
            }
            (_, Service::Running) => {
                t!("Açıkken fan ayarlarını geri yazabilir.", "While it runs it may write its own fan settings back.")
            }
            _ => t!("Kapalı; fanları yalnızca bu program yönetiyor.", "Off; only this program controls the fans."),
        };
        let c = row(ui, &mut b, t!("GCC'nin fan hizmeti", "GCC's fan service"), about, 60.0);
        ui.enabled = app.elevated && !app.gcc_busy;
        let on = app.gcc == Service::Running;
        if ui.toggle(c, id("gcc", 0), on) {
            app.act(Action::GccService(!on));
        }
        ui.enabled = true;
    }
    r.gap(14.0);

    if is_stale(app) {
        let card = r.top(ROW + 12.0);
        ui.card(card);
        let mut b = card.pad(18.0, 6.0);
        let label = t!("Güncelle", "Update");
        let w = ui.button_width("", label);
        let about = t!(
            "Windows ile başlayan kopya bu programdan farklı.",
            "The copy that starts with Windows differs from this program."
        );
        let c = row(ui, &mut b, t!("Başlangıçtaki kopya eski", "The startup copy is out of date"), about, w);
        if ui.button(c, id("copy", 0), "", label, Look::Primary) {
            app.act(Action::SetStart(start.start));
        }
        r.gap(14.0);
    }

    let p = ui.p;
    let label = t!("Ayar klasörünü aç", "Open settings folder");
    let w = folder_width;
    let text_w = r.w - 36.0 - w - 24.0;
    let card = r.top(about_height);
    ui.card(card);
    let mut b = card.pad(18.0, 14.0);
    let side = b.take_right(w);
    if ui.button(rect(side.x, side.y + (side.h - 34.0) / 2.0, w, 34.0), id("folder", 0), "", label, Look::Normal) {
        app.act(Action::OpenFolder);
    }
    ui.text(b.top(26.0), &format!("{NAME} {VERSION}"), Font::Title, p.text);
    ui.c.paragraph(rect(b.x, b.y, text_w, b.h), about_text(), Font::Small, p.dim);
}

/// Name and explanation on the left, place for the control on the right.
fn row(ui: &mut Ui, b: &mut Rect, name: &str, about: &str, w: f32) -> Rect {
    let p = ui.p;
    let mut r = b.top(ROW);
    let c = r.take_right(w);
    r.take_right(16.0);
    let mid = r.y + r.h / 2.0;
    if about.is_empty() {
        ui.text(r, name, Font::Strong, p.text);
    } else {
        ui.text(rect(r.x, mid - 21.0, r.w, 21.0), name, Font::Strong, p.text);
        ui.text(rect(r.x, mid, r.w, 20.0), about, Font::Small, p.dim);
    }
    rect(c.x, c.y + (c.h - 36.0) / 2.0, c.w, 36.0)
}
