//! The settings page.

use super::super::gfx::{Font, Rect, rect};
use super::super::kit::{Look, Ui, icon, id};
use super::super::{Action, App};
use super::header;
use crate::config::{REFRESH, Theme, Tray};
use crate::lang::{self, Lang};
use crate::net::app::PROJECT;
use crate::startup::Start;
use crate::t;
use crate::{NAME, VERSION, install};

const ROW: f32 = 60.0;
/// Title above a card
const TITLE: f32 = 30.0;
const GAP: f32 = 14.0;
/// Space above and below the rows of a card
const EDGE: f32 = 6.0;
const FOOT: f32 = 112.0;

pub fn draw(app: &mut App, ui: &mut Ui, r: Rect) {
    let r = header(ui, r, t!("Ayarlar", "Settings"), "");
    let rows = [3, 5 + usize::from(!install::is_this()) + usize::from(is_stale(app)), 3];
    let cards: f32 = rows.iter().map(|&n| TITLE + card_height(n) + GAP).sum();
    ui.scroll(id("settings", 0), r, cards + FOOT, |ui, mut r| {
        let card = section(ui, &mut r, t!("Genel", "General"), rows[0]);
        general(app, ui, card);
        let card = section(ui, &mut r, t!("Başlangıç ve arka plan", "Start and background"), rows[1]);
        background(app, ui, card);
        let card = section(ui, &mut r, t!("Kendiliğinden denetim", "Automatic checks"), rows[2]);
        checks(app, ui, card);
        about(app, ui, r.top(FOOT));
    });
}

fn card_height(rows: usize) -> f32 {
    rows as f32 * ROW + 2.0 * EDGE
}

/// A title and an empty card for this many rows. Returns the inside of the card.
fn section(ui: &mut Ui, r: &mut Rect, title: &str, rows: usize) -> Rect {
    let p = ui.p;
    let line = r.top(TITLE);
    ui.text(rect(line.x + 4.0, line.y, line.w - 4.0, TITLE - 6.0), title, Font::Strong, p.dim);
    let card = r.top(card_height(rows));
    ui.card(card);
    let line = 1.0 / ui.c.scale;
    for i in 1..rows {
        ui.c.fill(rect(card.x + 18.0, card.y + EDGE + ROW * i as f32, card.w - 36.0, line), p.border);
    }
    r.gap(GAP);
    card.pad(18.0, EDGE)
}

/// The copy that starts with Windows is another version than this one.
fn is_stale(app: &App) -> bool {
    app.elevated && app.start.is_some_and(|s| s.stale)
}

fn general(app: &mut App, ui: &mut Ui, mut b: Rect) {
    let c = row(ui, &mut b, t!("Dil", "Language"), "", 220.0);
    let mut names = vec![t!("Otomatik", "Automatic").to_string()];
    names.extend(Lang::ALL.iter().map(|l| l.name().to_string()));
    let at = Lang::ALL.iter().position(|&l| l == app.cfg.lang).map_or(0, |i| i + 1);
    if let Some(n) = ui.dropdown(c, id("language", 0), &names, at) {
        app.cfg.lang = if n == 0 { Lang::Auto } else { Lang::ALL[n - 1] };
        lang::set(app.cfg.lang);
        app.act(Action::Save);
        app.act(Action::Restyle);
    }

    let c = row(ui, &mut b, t!("Görünüm", "Theme"), "", 300.0);
    let all = [Theme::Auto, Theme::Dark, Theme::Light];
    let names = [t!("Otomatik", "Automatic"), t!("Koyu", "Dark"), t!("Açık", "Light")];
    if let Some(n) = ui.segment(c, "theme", &names, all.iter().position(|&x| x == app.cfg.theme)) {
        app.cfg.theme = all[n];
        app.act(Action::Save);
        app.act(Action::Restyle);
    }

    let c = row(ui, &mut b, t!("Yenileme sıklığı", "Refresh rate"), "", 300.0);
    let names = REFRESH.map(|ms| {
        let digits = usize::from(ms % 1000 != 0);
        format!("{} {}", lang::decimal(ms as f32 / 1000.0, digits), t!("sn", "s"))
    });
    let names = names.each_ref().map(|s| s.as_str());
    if let Some(n) = ui.segment(c, "refresh", &names, REFRESH.iter().position(|&ms| ms == app.cfg.refresh)) {
        app.cfg.refresh = REFRESH[n];
        app.act(Action::Save);
    }
}

fn background(app: &mut App, ui: &mut Ui, mut b: Rect) {
    let start = app.start.unwrap_or_default();
    let portable = !install::is_this();
    if portable {
        let label = t!("Kur…", "Install…");
        let w = ui.button_width("", label);
        let c = row(ui, &mut b, t!("Bu kopya kurulu değil", "This copy is not installed"), "", w);
        if ui.button(c, id("install", 0), "", label, Look::Normal) {
            app.act(Action::Setup);
        }
    }
    if is_stale(app) {
        let label = t!("Güncelle", "Update");
        let w = ui.button_width("", label);
        let c = row(ui, &mut b, t!("Başlangıçtaki kopya eski", "The startup copy is out of date"), "", w);
        if ui.button(c, id("copy", 0), "", label, Look::Primary) {
            app.act(Action::SetStart(start.start));
        }
    }

    let about = match start.start {
        _ if !app.elevated => {
            t!("Değiştirmek için programı yönetici olarak aç.", "Restart as administrator to change this.")
        }
        Start::Off if portable => {
            t!("Açarsan program önce Program Files'a kurulur.", "This installs the program to Program Files first.")
        }
        _ => "",
    };
    let c = row(ui, &mut b, t!("Windows ile başlat", "Start with Windows"), about, 366.0);
    let names = [t!("Kapalı", "Off"), t!("Uygula ve kapan", "Apply and close"), t!("Arkada", "In background")];
    let all = [Start::Off, Start::Apply, Start::Tray];
    ui.enabled = app.elevated && app.start.is_some();
    if let Some(n) = ui.segment(c, "startup", &names, all.iter().position(|&s| s == start.start)) {
        app.act(Action::SetStart(all[n]));
    }
    ui.enabled = true;

    let name = t!("Açılışta yönetici izni iste", "Ask for administrator rights at start");
    toggle(app, ui, &mut b, name, |c| &mut c.ask_admin);
    let name = t!("Kapatınca arkada çalış", "Keep running when closed");
    toggle(app, ui, &mut b, name, |c| &mut c.close_to_tray);

    let all = [Tray::Logo, Tray::Heat, Tray::Hidden];
    let about = match app.cfg.tray {
        Tray::Heat if !app.elevated => {
            t!("Sıcaklık için yönetici izni gerekir.", "The temperature needs administrator rights.")
        }
        Tray::Hidden => {
            t!(
                "Pencere için programı yeniden aç. Uyarılar da çıkmaz.",
                "Open the program again for the window. No alerts either."
            )
        }
        _ => "",
    };
    let c = row(ui, &mut b, t!("Saatin yanındaki simge", "Icon next to the clock"), about, 366.0);
    let names = [t!("Logo", "Logo"), t!("Sıcaklık", "Temperature"), t!("Tamamen gizli", "Hidden")];
    if let Some(n) = ui.segment(c, "tray icon", &names, all.iter().position(|&x| x == app.cfg.tray)) {
        app.cfg.tray = all[n];
        app.act(Action::Save);
        app.act(Action::Tray);
    }

    let name = t!("Geçmişi arkada da kaydet", "Record the history in the background");
    toggle(app, ui, &mut b, name, |c| &mut c.history);
}

fn checks(app: &mut App, ui: &mut Ui, mut b: Rect) {
    toggle(app, ui, &mut b, t!("Yeni sürümler", "New versions"), |c| &mut c.check_updates);
    toggle(app, ui, &mut b, t!("Disk sağlığı", "Health of the drives"), |c| &mut c.disk_watch);
    toggle(app, ui, &mut b, t!("Ağdaki yeni cihazlar", "New devices on the network"), |c| &mut c.device_alert);
}

/// Version, project page and license
fn about(app: &mut App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    ui.card(r);
    let mut b = r.pad(18.0, 14.0);
    let mut head = b.top(36.0);
    let label = t!("GitHub sayfası", "GitHub page");
    let w = ui.button_width(icon::NEXT, label);
    if ui.button(head.take_right(w), id("project", 0), icon::NEXT, label, Look::Primary) {
        app.act(Action::OpenUrl(PROJECT.into()));
    }
    head.take_right(8.0);
    let label = t!("Ayar klasörünü aç", "Open settings folder");
    let w = ui.button_width("", label);
    if ui.button(head.take_right(w), id("folder", 0), "", label, Look::Normal) {
        app.act(Action::OpenFolder);
    }
    head.take_right(8.0);
    let label = t!("Açık kaynak", "License");
    let w = ui.button_width("", label);
    if ui.button(head.take_right(w), id("license", 0), "", label, Look::Normal) {
        app.act(Action::License);
    }
    ui.text(head, &format!("{NAME} {VERSION}"), Font::Title, p.text);
    b.gap(10.0);
    let text = t!(
        "Ücretsiz ve açık kaynak. GIGABYTE ile bağlantısı yoktur. Donanım ayarlarını değiştirmek kendi sorumluluğundadır.",
        "Free and open source. Not affiliated with GIGABYTE. You change hardware settings at your own risk."
    );
    ui.c.paragraph(b, text, Font::Small, p.dim);
}

type Field = fn(&mut crate::config::Config) -> &mut bool;

/// A row with a switch for one of the settings.
fn toggle(app: &mut App, ui: &mut Ui, b: &mut Rect, name: &str, field: Field) {
    let c = row(ui, b, name, "", 60.0);
    let on = field(&mut app.cfg);
    if ui.toggle(c, id(name, 0), *on) {
        *on ^= true;
        app.act(Action::Save);
    }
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
