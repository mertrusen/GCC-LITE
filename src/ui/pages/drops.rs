//! When the WiFi connection was lost in the last weeks.

use super::super::gfx::{Font, Rect, lerp, rect};
use super::super::kit::{Look, Ui, icon, id};
use super::super::{Action, App};
use crate::lang::{self, Lang, fill};
use crate::net::drops::{Cause, DAY, Drop, date};
use crate::net::repair::Repair;
use crate::t;

const DAYS: usize = 30;

fn day(at: u64) -> String {
    let (d, m, _, _) = date(at);
    crate::lang::day(m, d)
}

fn length(s: u64) -> String {
    match s {
        0..=99 => format!("{s} {}", t!("sn", "s")),
        100..=5999 => format!("{} {}", s.div_ceil(60), t!("dk", "min")),
        _ => format!("{} {}", s / 3600, t!("sa", "h")),
    }
}

pub fn draw(app: &mut App, ui: &mut Ui, mut r: Rect) {
    let p = ui.p;
    repair(app, ui, r.top(84.0));
    r.gap(14.0);
    let Some(past) = &app.wifi.past else { return };
    let Some(past) = past else {
        let text = t!("Windows bu bilgisayarda WiFi kaydı tutmuyor.", "Windows keeps no WiFi log on this computer.");
        let h = ui.note_height(r.w, text, 0.0);
        return ui.note(r.top(h), icon::INFO, text, false, 0.0);
    };
    let cleared = app.cfg.drops_seen;
    let drops = past.after(cleared);
    let lost: Vec<&Drop> = drops.iter().filter(|d| d.cause == Cause::Lost).collect();
    let week = lost.iter().filter(|d| past.now.saturating_sub(d.at) < 7 * DAY).count();
    let (mark, text, warn) = if week >= 5 {
        (
            icon::WARN,
            t!(
                "WiFi sık kopuyor. WiFi sürücüsünü güncelle ve modemi yeniden başlat.",
                "The WiFi is lost often. Update the WiFi driver and restart the router."
            ),
            true,
        )
    } else if week > 0 {
        (icon::INFO, t!("Bu hafta birkaç kopma olmuş.", "There were a few losses this week."), false)
    } else {
        (icon::CHECK, t!("Bağlantı bu hafta sağlam.", "The connection was steady this week."), false)
    };
    let h = ui.note_height(r.w, text, 0.0);
    ui.note(r.top(h), mark, text, warn, 0.0);
    r.gap(14.0);
    days(ui, r.top(150.0), past.since.map(|s| s.max(cleared)), past.now, &lost);
    r.gap(14.0);

    ui.card(r);
    let mut b = r.pad(18.0, 12.0);
    let mut head = b.top(36.0);
    if !drops.is_empty() {
        let label = t!("Temizle", "Clear");
        let w = ui.button_width("", label);
        if ui.button(head.take_right(w), id("clear", 0), "", label, Look::Normal) {
            app.cfg.drops_seen = past.now;
            app.actions.push(Action::Save);
        }
    }
    ui.text(rect(head.x, head.y, head.w, 28.0), t!("Ne zaman koptu?", "When was it lost?"), Font::Title, p.text);
    if drops.is_empty() {
        return ui.center(b, t!("Kayıtta hiç kopma yok.", "There is no loss in the log."), Font::Body, p.dim);
    }
    const ROW: f32 = 46.0;
    b.gap(6.0);
    let shown = &drops[..drops.len().min(200)];
    ui.scroll(id("losses", 0), b, ROW * shown.len() as f32, |ui, mut r| {
        for d in shown {
            let mut row = r.top(ROW);
            ui.c.fill(rect(row.x, row.y, row.w, 1.0 / ui.c.scale), p.border);
            let real = d.cause == Cause::Lost;
            let (_, _, hour, minute) = date(d.at);
            ui.c.disc(row.x + 5.0, row.y + ROW / 2.0, 4.0, if real { p.bad } else { p.faint });
            row.left(18.0);
            ui.text(row.left(118.0), &format!("{}  {hour:02}:{minute:02}", day(d.at)), Font::Strong, p.text);
            let back =
                d.away.map_or(String::new(), |s| fill(t!("{0} sonra geri geldi", "back after {0}"), &[&length(s)]));
            let w = ui.c.measure(&back, Font::Body) + 4.0;
            ui.right(row.take_right(w), &back, Font::Body, p.dim);
            row.take_right(12.0);
            ui.text(row, &reason(d), Font::Body, if real { p.text } else { p.dim });
        }
    });
}

/// Why it was lost. Windows writes it in its own language, which need not be the one
/// chosen here.
fn reason(d: &Drop) -> String {
    match d.code {
        0 => t!("WiFi kartı bağlantıyı kaybetti", "The WiFi adapter lost the connection").to_owned(),
        11 => t!("WiFi kapatıldı ya da bilgisayar uyudu", "WiFi was turned off or the computer slept").to_owned(),
        _ if !d.reason.is_empty() && lang::now() == Lang::system() => d.reason.clone(),
        n if d.cause == Cause::Lost => {
            fill(t!("Bağlantı koptu (kod {0})", "The connection was lost (code {0})"), &[&n])
        }
        n => fill(t!("Windows bağlantıyı kapattı (kod {0})", "Windows ended the connection (code {0})"), &[&n]),
    }
}

/// Connects again by itself when nothing gets through.
fn repair(app: &mut App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    ui.card(r);
    let mut b = r.pad(18.0, 0.0);
    let c = b.take_right(52.0);
    if ui.toggle(rect(c.x, r.y + 24.0, c.w, 36.0), id("repair", 0), app.cfg.wifi_repair) {
        app.cfg.wifi_repair ^= true;
        app.act(Action::Save);
    }
    b.take_right(14.0);
    let label =
        if app.reconnecting { t!("Yenileniyor…", "Reconnecting…") } else { t!("Şimdi yenile", "Reconnect now") };
    let w = ui.button_width(icon::SYNC, label);
    let c = b.take_right(w);
    ui.enabled = !app.reconnecting && app.wifi.link.is_some();
    if ui.button(rect(c.x, r.y + 24.0, w, 36.0), id("repair", 1), icon::SYNC, label, Look::Normal) {
        app.act(Action::Reconnect);
    }
    ui.enabled = true;
    b.take_right(16.0);
    b.gap(11.0);
    ui.text(b.top(24.0), t!("Takılınca kendini onar", "Repair a stuck connection"), Font::Title, p.text);
    let when = |at: u64| {
        let (_, _, hour, minute) = date(at);
        format!("{} {hour:02}:{minute:02}", day(at))
    };
    let text = match app.cfg.repairs.last() {
        Some(Repair { at, back: Some(s) }) => fill(
            t!("Son onarım: {0}, {1} sn sonra internet geldi.", "Last repair: {0}, the internet was back after {1} s."),
            &[&when(*at), s],
        ),
        Some(Repair { at, back: None }) => fill(
            t!(
                "Son deneme: {0}, işe yaramadı. Modemi yeniden başlat.",
                "Last try: {0}, it did not help. Restart the router."
            ),
            &[&when(*at)],
        ),
        None => t!("İnternet 20 saniye gelmezse yeniden bağlanır.", "Reconnects when nothing arrives for 20 seconds.")
            .to_owned(),
    };
    ui.c.paragraph(rect(b.x, b.y + 1.0, b.w, 36.0), &text, Font::Small, p.dim);
}

/// One bar for each day.
fn days(ui: &mut Ui, r: Rect, since: Option<u64>, now: u64, lost: &[&Drop]) {
    let p = ui.p;
    ui.card(r);
    let mut b = r.pad(18.0, 14.0);
    let mut side = b.left(170.0);
    ui.text(side.top(26.0), t!("Son 30 gün", "Last 30 days"), Font::Title, p.text);
    side.gap(14.0);
    ui.text(side.top(44.0), &lost.len().to_string(), Font::Huge, if lost.len() > 9 { p.warn } else { p.text });
    ui.text(side.top(22.0), t!("kopma", "losses"), Font::Body, p.dim);
    if let Some(since) = since.filter(|s| now.saturating_sub(*s) < (DAYS as u64 - 1) * DAY) {
        let text = fill(t!("Kaydın başı: {0}", "Log starts: {0}"), &[&day(since)]);
        ui.text(side.top(22.0), &text, Font::Small, p.dim);
    }
    b.left(14.0);
    let today = now / DAY;
    let mut count = [0u32; DAYS];
    for d in lost {
        if let Some(n) = usize::try_from(today.saturating_sub(d.at / DAY)).ok().filter(|&n| n < DAYS) {
            count[DAYS - 1 - n] += 1;
        }
    }
    let most = count.iter().copied().max().unwrap_or(0).max(4);
    let foot = b.take_bottom(20.0);
    let left = b.left(24.0);
    for v in [0, most.div_ceil(2), most] {
        let y = b.bottom() - (b.h - 8.0) * v as f32 / most as f32;
        ui.c.fill(rect(b.x, y, b.w, 1.0 / ui.c.scale), lerp(p.card, p.border, 0.8));
        ui.text(rect(left.x, y - 9.0, 22.0, 18.0), &v.to_string(), Font::Small, p.dim);
    }
    let w = b.w / DAYS as f32;
    let known = since.map(|s| today.saturating_sub(s / DAY) as usize);
    for (i, &n) in count.iter().enumerate() {
        let x = b.x + w * i as f32;
        let ago = DAYS - 1 - i;
        if n > 0 {
            let h = (b.h - 8.0) * n as f32 / most as f32;
            ui.c.round(rect(x + w * 0.18, b.bottom() - h, w * 0.64, h), 2.5, p.bad);
        } else if known.is_some_and(|k| ago <= k) {
            // A day in the log on which nothing happened
            ui.c.round(rect(x + w * 0.18, b.bottom() - 3.0, w * 0.64, 3.0), 1.5, p.good);
        }
        if ago.is_multiple_of(7) {
            let at = now - ago as u64 * DAY;
            ui.center(rect(x + w / 2.0 - 30.0, foot.y, 60.0, 20.0), &day(at), Font::Small, p.dim);
        }
    }
}
