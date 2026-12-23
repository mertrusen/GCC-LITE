//! Updates page.

use super::super::gfx::{Font, Rect, rect};
use super::super::kit::{Look, Ui, icon, id};
use super::super::theme::Palette;
use super::super::{Action, App};
use super::header;
use crate::net::bios::{Finding, Verdict, Version, Why};
use crate::net::drivers::{Item, Status};
use crate::net::http::NetError;
use crate::net::updates::Report;
use crate::net::{app as own, updates};
use crate::t;

#[derive(Default)]
pub struct View {
    pub running: bool,
    /// Result of the last check.
    pub report: Option<Report>,
}

impl View {
    pub fn newer(&self) -> usize {
        self.report.as_ref().map_or(0, updates::Report::newer)
    }

    /// One line for the home page and the tray notification.
    pub fn summary(&self, p: &Palette) -> (String, u32) {
        let Some(r) = self.report.as_ref().filter(|_| !self.running) else {
            let text = if self.running {
                t!("Denetleniyor…", "Checking…")
            } else {
                t!("Henüz denetlenmedi.", "Not checked yet.")
            };
            return (text.into(), p.dim);
        };
        let drivers: Vec<&str> = r.new_drivers().map(|i| i.name.as_str()).collect();
        let what = match (r.new_bios(), &drivers[..], r.new_app()) {
            (Some(b), [], None) => Some(format!("BIOS {}", b.name)),
            (None, [one], None) => Some(one.to_string()),
            (None, [], Some(v)) => Some(format!("GCC LITE {v}")),
            _ => None,
        };
        if let Some(what) = what {
            return (format!("{} {what}", t!("Yeni:", "New:")), p.accent);
        }
        if r.newer() > 0 {
            let tail = if r.new_bios().is_some() {
                t!("yeni sürüm var, biri BIOS.", "new versions, BIOS included.")
            } else {
                t!("yeni sürüm var.", "new versions available.")
            };
            return (format!("{} {tail}", r.newer()), p.accent);
        }
        if r.all_current() {
            return (t!("Her şey güncel.", "Everything is up to date.").into(), p.dim);
        }
        if r.bios == Ok(None) {
            let text = t!("Denetim yalnızca GIGABYTE kartlar için.", "Updates are for GIGABYTE boards only.");
            return (text.into(), p.dim);
        }
        let text = if r.bios.is_err() || r.drivers.is_err() || r.app.is_err() {
            t!("Son denetim tamamlanamadı.", "The last check could not be completed.")
        } else {
            t!("BIOS doğrulanamadı, resmi sayfaya bak.", "BIOS not confirmed, see the official page.")
        };
        (text.into(), p.warn)
    }
}

fn net_error(e: NetError) -> String {
    match e {
        NetError::Offline(c) => format!(
            "{} ({} {c})",
            t!(
                "Sunucuya ulaşılamadı. İnternet bağlantını denetle.",
                "Could not reach the server. Check your internet connection."
            ),
            t!("kod", "code")
        ),
        NetError::Status(c) => {
            format!("{} {c}.", t!("Sunucu beklenmeyen bir yanıt verdi:", "The server gave an unexpected answer:"))
        }
        NetError::BadData => t!(
            "Sunucudaki liste okunamadı; bakım olabilir ya da biçimi değişmiş olabilir.",
            "The list on the server could not be read; it may be down for maintenance or have a new format."
        )
        .into(),
    }
}

/// GIGABYTE's own page for the board; the last word on BIOS versions.
fn official_page(model: &str) -> String {
    let words: Vec<String> = model
        .split_whitespace()
        .map(|w| w.chars().filter(|c| c.is_ascii_alphanumeric() || "-._".contains(*c)).collect())
        .collect();
    format!("https://www.gigabyte.com/Search?kw={}", words.join("%20"))
}

/// Verdict in two or three words, its colour and the reasoning behind it.
fn explain(f: &Finding, p: &Palette) -> (&'static str, u32, String) {
    let latest = f.latest.as_ref().map_or("", |v| v.name.as_str());
    let (label, color, text): (_, _, String) = match f.verdict {
        Verdict::Newer => {
            let mut s = String::new();
            if f.unlisted {
                s = t!(
                    "{} GIGABYTE'ın sunucusunda yayımlanmış ama GCC'nin listesine henüz eklenmemiş. ",
                    "{} is published on GIGABYTE's server but not in GCC's list yet. "
                )
                .replace("{}", latest);
            } else if f.file.is_none() {
                s = t!("Dosyayı resmi sayfadan indir. ", "Get the file from the official page. ").into();
            }
            s += t!(
                "BIOS'u USB belleğe kopyalayıp BIOS ekranındaki Q-Flash ile kurarsın. İşlem sırasında elektrik kesilirse kart açılmayabilir.",
                "Copy the BIOS to a USB drive and install it with Q-Flash in the BIOS screen. A power cut during the process can leave the board unable to start."
            );
            (t!("Yeni sürüm var", "Update available"), p.accent, s)
        }
        Verdict::Current => (
            t!("Güncel", "Up to date"),
            p.good,
            t!(
                "GCC'nin listesine ve GIGABYTE'ın sunucusuna bakıldı; daha yeni kararlı sürüm yok.",
                "Checked GCC's list and GIGABYTE's server; there is no later final version."
            )
            .into(),
        ),
        Verdict::ListCurrent => (
            t!("Listeye göre güncel", "Up to date by the list"),
            p.text,
            t!(
                "GCC'nin listesinde daha yenisi yok. Bu liste haftalarca geride kalabiliyor ve bu kartın dosyaları sunucuda aranamıyor; emin olmak için resmi sayfaya bak.",
                "GCC's list has nothing later. That list can trail by weeks and this board's files cannot be searched on the server; see the official page to be sure."
            )
            .into(),
        ),
        Verdict::Unknown(why) => {
            let s = match why {
                Why::NotListed => t!(
                    "GIGABYTE bu kartı güncelleme listesinde yayımlamıyor. Yeni sürüm olup olmadığını resmi sayfada gör.",
                    "GIGABYTE's update list does not cover this board. See the official page for new versions."
                )
                .into(),
                Why::Revision => t!(
                    "Bu modelin birden çok revizyonu var ve seninki ayırt edilemedi. Kartın üstündeki revizyonu resmi sayfada seç.",
                    "This model has several revisions and yours could not be told apart. Pick the revision printed on the board on the official page."
                )
                .into(),
                Why::Format => t!(
                    "Kurulu sürümle yayımlanan sürüm kesin olarak sıralanamıyor. Hangisinin yeni olduğunu resmi sayfada gör.",
                    "The installed and the published version cannot be put in order for certain. See the official page for which one is newer."
                )
                .into(),
                Why::Server(e) => format!(
                    "{} {}",
                    t!("Yeni sürüm olup olmadığı doğrulanamadı.", "Could not confirm whether there is a new version."),
                    net_error(e)
                ),
            };
            (t!("Doğrulanamadı", "Not confirmed"), p.warn, s)
        }
    };
    (label, color, text)
}

pub fn draw(app: &mut App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    let sub = t!(
        "BIOS ve sürücüleri GIGABYTE'ın kendi listesi ve sunucusuyla karşılaştırır.",
        "Compares BIOS and drivers with GIGABYTE's own list and server."
    );
    let running = app.updates.running;
    let label = if running { t!("Denetleniyor…", "Checking…") } else { t!("Şimdi denetle", "Check now") };
    let w = ui.button_width(icon::SYNC, label);
    let head = rect(r.right() - w, r.y + 8.0, w, 36.0);
    let mut r = header(ui, r, t!("Güncellemeler", "Updates"), sub);
    ui.enabled = !running;
    if ui.button(head, id("check", 0), icon::SYNC, label, Look::Primary) {
        app.act(Action::CheckUpdates);
    }
    ui.enabled = true;

    let foot = t!(
        "İndirme bağlantıları GIGABYTE'ın sunucusuna gider ve tarayıcında açılır. GCC LITE hiçbir şeyi kendisi indirip kurmaz.",
        "Download links go to GIGABYTE's server and open in your browser. GCC LITE never downloads or installs anything itself."
    );
    let foot_h = ui.c.paragraph_height(r.w, foot, Font::Small);
    ui.c.paragraph(rect(r.x, r.bottom() - foot_h, r.w, foot_h), foot, Font::Small, p.dim);
    r.h -= foot_h + 12.0;

    let Some(report) = &app.updates.report else {
        let b = r.top(76.0);
        ui.card(b);
        let text = if running {
            t!("GIGABYTE'ın listesi okunuyor…", "Reading GIGABYTE's list…")
        } else {
            t!("Yeni sürümleri görmek için denetle.", "Check to see new versions.")
        };
        ui.center(b, text, Font::Body, p.dim);
        return;
    };

    let mut open = None;
    let heights = Heights::of(ui, report, r.w - 10.0);
    ui.scroll(id("update list", 0), r, heights.total(), |ui, mut b| {
        b.w -= 10.0;
        if let Some(v) = report.new_app() {
            let c = b.top(ROW);
            ui.card(c);
            let line = format!("{} {}   →   {v}", t!("Kurulu", "Installed"), env!("CARGO_PKG_VERSION"));
            if row(ui, c.pad(18.0, 0.0), ("own", 0), icon::SYNC, "GCC LITE", &line, p.accent, t!("Aç", "Open"), true) {
                open = Some(own::release_page());
            }
            b.gap(GAP);
        }
        let c = b.top(heights.bios);
        if let Some(url) = bios(ui, c, report, &app.board.model) {
            open = Some(url);
        }
        b.gap(GAP);
        let c = b.top(heights.drivers);
        if let Some(url) = drivers(ui, c, report) {
            open = Some(url);
        }
    });
    if let Some(url) = open {
        app.act(Action::OpenUrl(url));
    }
}

const ROW: f32 = 68.0;
const GAP: f32 = 14.0;

struct Heights {
    app: f32,
    bios: f32,
    drivers: f32,
}

impl Heights {
    fn of(ui: &Ui, r: &Report, w: f32) -> Heights {
        let text = |s: &str| ui.c.paragraph_height(w - 36.0, s, Font::Body);
        let bios = match &r.bios {
            Ok(Some(f)) => 138.0 + text(&explain(f, ui.p).2),
            Ok(None) => 24.0 + 28.0 + text(no_board()),
            Err(e) => 24.0 + 28.0 + text(&net_error(*e)),
        };
        let drivers = match &r.drivers {
            Ok(list) => 46.0 + ROW * list.len().max(1) as f32,
            Err(e) => 24.0 + 28.0 + text(&net_error(*e)),
        };
        Heights { app: if r.new_app().is_some() { ROW + GAP } else { 0.0 }, bios, drivers }
    }

    fn total(&self) -> f32 {
        self.app + self.bios + GAP + self.drivers
    }
}

fn no_board() -> &'static str {
    t!(
        "Bu bir GIGABYTE anakartı değil; BIOS ve sürücü listesi yalnızca GIGABYTE kartları için var.",
        "This is not a GIGABYTE motherboard; the BIOS and driver lists only cover GIGABYTE boards."
    )
}

/// Card with a title and a single paragraph.
fn message(ui: &mut Ui, r: Rect, title: &str, text: &str, color: u32) {
    ui.card(r);
    let mut b = r.pad(18.0, 12.0);
    ui.text(b.top(28.0), title, Font::Title, ui.p.text);
    ui.c.paragraph(b, text, Font::Body, color);
}

fn bios(ui: &mut Ui, r: Rect, report: &Report, model: &str) -> Option<String> {
    let p = ui.p;
    let f = match &report.bios {
        Ok(Some(f)) => f,
        Ok(None) => {
            message(ui, r, "BIOS", no_board(), p.dim);
            return None;
        }
        Err(e) => {
            message(ui, r, "BIOS", &net_error(*e), p.warn);
            return None;
        }
    };
    let (label, color, text) = explain(f, p);
    ui.card(r);
    let mut b = r.pad(18.0, 14.0);
    let mut line = b.top(28.0);
    let w = ui.c.measure(label, Font::Strong) + 24.0;
    let pill = line.take_right(w);
    ui.c.round(rect(pill.x, pill.y + 1.0, w, 26.0), 13.0, p.raised);
    ui.center(rect(pill.x, pill.y + 1.0, w, 26.0), label, Font::Strong, color);
    line.take_right(12.0);
    let name = ui.c.measure("BIOS", Font::Title);
    ui.text(line.left(name + 10.0), "BIOS", Font::Title, p.text);
    ui.text(rect(line.x, line.y + 1.0, line.w, line.h), model, Font::Body, p.dim);
    b.gap(8.0);

    // Installed and published version side by side, buttons on the right.
    let mut line = b.top(50.0);
    let mut open = None;
    let site = t!("Resmi sayfa", "Official page");
    let w = ui.button_width("", site);
    let c = line.take_right(w);
    if ui.button(rect(c.x, c.y + 8.0, w, 34.0), id("bios page", 0), "", site, Look::Normal) {
        open = Some(official_page(model));
    }
    line.take_right(8.0);
    if let (Verdict::Newer, Some(path)) = (f.verdict, &f.file) {
        let get = t!("İndir", "Download");
        let w = ui.button_width(icon::DOWNLOAD, get);
        let c = line.take_right(w);
        if ui.button(rect(c.x, c.y + 8.0, w, 34.0), id("bios download", 0), icon::DOWNLOAD, get, Look::Primary) {
            open = Some(format!("https://{}{path}", crate::net::GIGABYTE));
        }
        line.take_right(8.0);
    }
    let mut column = |ui: &mut Ui, title: &str, v: &Version, ink: u32| {
        let mut c = line.left(150.0);
        ui.text(c.top(18.0), title, Font::Small, p.dim);
        let mut c = c.top(28.0);
        let w = ui.c.measure(&v.name, Font::Title);
        ui.text(c.left(w + 8.0), &v.name, Font::Title, ink);
        if let Some(d) = v.date {
            ui.text(rect(c.x, c.y + 2.0, c.w, c.h), &d.to_string(), Font::Small, p.dim);
        }
    };
    column(ui, t!("Kurulu", "Installed"), &f.installed, p.text);
    if let Some(v) = &f.latest {
        let ink = if f.verdict == Verdict::Newer { p.accent } else { p.text };
        column(ui, t!("Yayımlanan", "Published"), v, ink);
    }
    b.gap(10.0);
    ui.c.paragraph(b, &text, Font::Body, if matches!(f.verdict, Verdict::Unknown(_)) { p.warn } else { p.dim });
    open
}

fn drivers(ui: &mut Ui, r: Rect, report: &Report) -> Option<String> {
    let p = ui.p;
    let title = t!("Sürücüler", "Drivers");
    let list = match &report.drivers {
        Ok(l) => l,
        Err(e) => {
            message(ui, r, title, &net_error(*e), p.warn);
            return None;
        }
    };
    ui.card(r);
    let mut b = r;
    b.gap(12.0);
    ui.text(b.top(28.0).pad(18.0, 0.0), title, Font::Title, p.text);
    if list.is_empty() {
        let text = t!("Bu bilgisayar için listede sürücü yok.", "The list has no drivers for this computer.");
        ui.text(b.top(ROW).pad(18.0, 0.0), text, Font::Body, p.dim);
        return None;
    }
    let mut open = None;
    for (i, item) in list.iter().enumerate() {
        let c = b.top(ROW);
        if i > 0 {
            ui.c.fill(rect(c.x + 14.0, c.y - 0.5, c.w - 28.0, 1.0), p.border);
        }
        if driver(ui, c.pad(18.0, 0.0), i, item) {
            open = item.url.clone();
        }
    }
    open
}

fn driver(ui: &mut Ui, mut c: Rect, i: usize, item: &Item) -> bool {
    let p = ui.p;
    let newer = item.status == Status::Newer;
    let line = match (&item.installed, item.status) {
        (Some(v), Status::Newer) => format!("{} {v}   →   {}", t!("Kurulu", "Installed"), item.latest),
        (Some(v), _) => format!("{} {v}", t!("Kurulu", "Installed")),
        (None, _) => {
            let mut s =
                format!("{}  ·  {}", t!("GIGABYTE paketi kurulu değil", "GIGABYTE package not installed"), item.latest);
            if let Some(v) = &item.running {
                s += &format!("  ·  {} {v}", t!("çalışan sürücü", "driver in use"));
            }
            s
        }
    };
    if item.status == Status::Current {
        ui.right(c.take_right(90.0), t!("Güncel", "Up to date"), Font::Body, p.dim);
    } else if item.url.is_none() {
        let text = t!("Dosya sunucuda yok", "Not on the server");
        ui.right(c.take_right(150.0), text, Font::Body, p.dim);
    } else {
        let ink = if newer { p.accent } else { p.dim };
        return row(ui, c, ("indir", i), icon::DOWNLOAD, &item.name, &line, ink, t!("İndir", "Download"), newer);
    }
    describe(ui, c, icon::DOWNLOAD, &item.name, &line, if newer { p.accent } else { p.dim });
    false
}

/// Icon, name, second line and a button.
fn row(
    ui: &mut Ui,
    mut c: Rect,
    key: (&str, usize),
    mark: &str,
    name: &str,
    line: &str,
    ink: u32,
    label: &str,
    primary: bool,
) -> bool {
    let w = ui.button_width("", label);
    let side = c.take_right(w);
    let b = rect(side.x, side.y + (side.h - 34.0) / 2.0, w, 34.0);
    let clicked = ui.button(b, id(key.0, key.1), "", label, if primary { Look::Primary } else { Look::Normal });
    c.take_right(16.0);
    describe(ui, c, mark, name, line, ink);
    clicked
}

fn describe(ui: &mut Ui, mut c: Rect, mark: &str, name: &str, line: &str, ink: u32) {
    ui.center(c.left(26.0), mark, Font::Icon, ink);
    c.left(14.0);
    let mid = c.y + c.h / 2.0;
    ui.text(rect(c.x, mid - 22.0, c.w, 22.0), name, Font::Strong, ui.p.text);
    ui.text(rect(c.x, mid, c.w, 20.0), line, Font::Body, ink);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_board_that_was_not_checked_is_not_up_to_date() {
        let summary = |bios| {
            let report = Report { bios, drivers: Ok(vec![]), app: Ok(None) };
            View { running: false, report: Some(report) }.summary(&super::super::super::theme::DARK).0
        };
        let current = t!("Her şey güncel.", "Everything is up to date.");
        assert!(summary(Ok(None)).contains("GIGABYTE"));
        assert_ne!(summary(Err(NetError::BadData)), current);
        let v = |n: &str| Version { name: n.into(), date: None };
        let f = Finding {
            installed: v("F13"),
            latest: Some(v("F13")),
            verdict: Verdict::Current,
            file: None,
            unlisted: false,
        };
        assert_eq!(summary(Ok(Some(f))), current);
    }

    #[test]
    fn the_official_page_only_carries_the_model() {
        assert_eq!(
            official_page("X870 AORUS ELITE WIFI7 ICE"),
            "https://www.gigabyte.com/Search?kw=X870%20AORUS%20ELITE%20WIFI7%20ICE"
        );
        assert_eq!(official_page("B650 \"&x=1\" İ"), "https://www.gigabyte.com/Search?kw=B650%20x1%20");
    }
}
