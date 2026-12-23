//! Overview: temperatures, fans, profiles, news in short.

use super::super::gfx::{Font, Rect, rect};
use super::super::kit::{Look, Ui, icon, id};
use super::super::{Action, App, Page};
use super::{hardware_gate, header, system};
use crate::disk::Verdict;
use crate::hw::board::TEMPS;
use crate::hw::curve::{Preset, to_percent};
use crate::lang::{decimal, pick};
use crate::t;
use crate::worker::HISTORY;

/// Index of the CPU temperature.
pub const CPU: usize = 2;

pub fn preset_name(p: Preset) -> &'static str {
    match p {
        Preset::Silent => t!("Sessiz", "Silent"),
        Preset::Normal => t!("Normal", "Normal"),
        Preset::Performance => t!("Performans", "Performance"),
        Preset::Full => t!("Tam hız", "Full speed"),
    }
}

/// Place of the two tabs next to the title
const TABS: f32 = 212.0;

pub fn draw(app: &mut App, ui: &mut Ui, r: Rect) {
    let tabs = rect(r.right() - TABS, r.y + 4.0, TABS, 36.0);
    let names = [t!("Genel", "Overview"), t!("Sistem", "System")];
    if let Some(n) = ui.segment(tabs, "home tab", &names, Some(app.cfg.system_tab.into())) {
        app.cfg.system_tab = n == 1;
        app.act(Action::Save);
    }
    let head = rect(r.x, r.y, (r.w - TABS - 16.0).max(0.0), r.h);
    let below = |b: Rect| rect(r.x, b.y, r.w, b.h);
    if app.cfg.system_tab {
        let b = header(ui, head, t!("Sistem", "System"), &app.summary());
        system::draw(app, ui, below(b));
        return;
    }
    let title =
        if app.board.model.is_empty() { t!("Anakart", "Motherboard").to_string() } else { app.board.model.clone() };
    let bios = format!("BIOS {}", app.board.bios);
    let parts = [app.cpu.as_str(), app.hw.chips.as_str(), bios.as_str()];
    let sub = parts.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  ·  ");
    let mut r = below(header(ui, head, &title, &sub));

    if hardware_gate(app, ui, &mut r) {
        r.gap(14.0);
        let mut row = r.top(STATUS);
        let left = row.left((row.w - 14.0) / 2.0);
        row.left(14.0);
        status_card(app, ui, left);
        light_card(app, ui, row.top(104.0));
        r.gap(14.0);
        super::disks::strip(app, ui, r);
        return;
    }

    let mut top = r.top(136.0);
    let cpu = top.left(330.0);
    top.left(14.0);
    cpu_card(app, ui, cpu);
    small_temps(app, ui, top);
    r.gap(14.0);

    let fans = r.left(r.w - 14.0 - 300.0);
    r.left(14.0);
    fan_card(app, ui, fans);
    let profile = r.top(146.0);
    profile_card(app, ui, profile);
    r.gap(12.0);
    let status = r.top(STATUS);
    status_card(app, ui, status);
    r.gap(12.0);
    if r.h >= 84.0 {
        volt_card(app, ui, r);
    }
}

fn cpu_card(app: &App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    ui.card(r);
    let now = app.hw.sample.and_then(|s| s.temps[CPU]);
    let values: Vec<f32> = app.hw.history.iter().filter_map(|h| h[CPU]).map(f32::from).collect();
    let color = now.map_or(p.faint, |t| p.heat(t));
    if values.len() > 1 {
        let (lo, hi) = values.iter().fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
        // Small changes should not look like big waves: the scale covers 24 degrees at least.
        let mid = (lo + hi) / 2.0;
        let span = (hi - lo + 8.0).max(24.0);
        let g = rect(r.x + 1.0, r.y + 50.0, r.w - 2.0, r.h - 51.0);
        let step = g.w / (HISTORY - 1) as f32;
        let x0 = g.right() - step * (values.len() - 1) as f32;
        let pts: Vec<(f32, f32)> = values
            .iter()
            .enumerate()
            .map(|(i, v)| (x0 + step * i as f32, g.y + g.h * (0.5 - (v - mid) / span)))
            .collect();
        ui.c.area(&pts, g.bottom(), color, 0.30);
        ui.corners(r);
        ui.c.polyline(&pts, 2.0, color);
    }
    let name = app.hw.labels.and_then(|l| l.temps[CPU]).map_or("CPU", pick);
    ui.text(rect(r.x + 18.0, r.y + 10.0, 160.0, 24.0), name, Font::Strong, p.dim);
    let value = now.map_or("–".into(), |t| t.to_string());
    let w = ui.c.measure(&value, Font::Huge);
    ui.right(rect(r.right() - w - 48.0, r.y + 6.0, w + 2.0, 42.0), &value, Font::Huge, p.text);
    ui.text(rect(r.right() - 42.0, r.y + 8.0, 30.0, 24.0), "°C", Font::Title, p.dim);
}

fn small_temps(app: &App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    let (Some(labels), Some(sample)) = (app.hw.labels, app.hw.sample) else { return };
    // By importance: VRM, graphics card slot, chipset, case, the others
    const ORDER: [usize; TEMPS - 1] = [4, 3, 1, 0, 6, 8, 5, 7];
    let list: Vec<(&str, i16)> =
        ORDER.iter().filter_map(|&i| Some((pick(labels.temps[i]?), sample.temps[i]?))).take(6).collect();
    let cols = if list.len() > 4 { 3 } else { 2 };
    let rows = list.len().div_ceil(cols).max(1);
    let (w, h) = ((r.w - 12.0 * (cols - 1) as f32) / cols as f32, (r.h - 12.0 * (rows - 1) as f32) / rows as f32);
    for (i, (name, t)) in list.into_iter().enumerate() {
        let c = rect(r.x + (w + 12.0) * (i % cols) as f32, r.y + (h + 12.0) * (i / cols) as f32, w, h);
        ui.card(c);
        let mid = c.y + c.h / 2.0;
        ui.text(rect(c.x + 14.0, mid - 24.0, c.w - 22.0, 20.0), name, Font::Small, p.dim);
        let value = t.to_string();
        let vw = ui.c.measure(&value, Font::Heading);
        ui.text(rect(c.x + 14.0, mid - 5.0, vw + 4.0, 28.0), &value, Font::Heading, p.text);
        ui.text(rect(c.x + 18.0 + vw, mid - 1.0, 30.0, 24.0), "°C", Font::Body, p.dim);
        ui.c.disc(c.right() - 16.0, mid + 10.0, 4.0, p.heat(t));
    }
}

fn fan_card(app: &mut App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    ui.card(r);
    let mut b = r.pad(18.0, 14.0);
    let head = b.top(26.0);
    ui.text(head, t!("Fanlar", "Fans"), Font::Title, p.text);
    let (Some(labels), Some(sample)) = (app.hw.labels, app.hw.sample) else { return };
    let named = |ch: usize| labels.fans[ch].map_or("Fan", |f| pick(f.0));
    let (on, off): (Vec<usize>, Vec<usize>) = app.hw.channels.iter().partition(|&&c| sample.rpm[c] > 0);
    let foot = b.h.min(40.0);
    let mut note = rect(b.x, b.bottom() - foot, b.w, foot);
    b.h -= foot + 4.0;
    if on.is_empty() {
        ui.text(b.top(40.0), t!("Dönen fan yok.", "No fan is spinning."), Font::Body, p.dim);
    }
    let h = (b.h / on.len().max(1) as f32).min(60.0);
    for ch in on {
        let mut row = b.top(h);
        let s = ui.sense(id("summary fan", ch), row.pad(-8.0, 2.0));
        if s.over {
            ui.c.round(row.pad(-8.0, 2.0), 7.0, p.raised);
        }
        ui.ring(row.pad(-8.0, 2.0), 7.0, s);
        if s.clicked {
            app.fans.selected = ch;
            app.go(Page::Fans);
        }
        let duty = super::fans::duty(&app.hw, ch);
        ui.c.propeller(row.x + 13.0, row.y + h / 2.0, 12.0, p.accent);
        row.left(38.0);
        let rpm = row.take_right(104.0);
        ui.right(rect(rpm.x, rpm.y, 60.0, h), &sample.rpm[ch].to_string(), Font::Title, p.text);
        ui.text(rect(rpm.x + 64.0, rpm.y, 40.0, h), t!("d/dk", "RPM"), Font::Small, p.dim);
        let mid = row.y + h / 2.0;
        // With many fans there is only room for one line each.
        if h < 38.0 {
            ui.text(row, named(ch), Font::Body, p.text);
            continue;
        }
        ui.text(rect(row.x, mid - 19.0, row.w - 60.0, 20.0), named(ch), Font::Body, p.text);
        if let Some(d) = duty {
            let pct = to_percent(d);
            ui.right(rect(row.right() - 62.0, mid - 19.0, 50.0, 20.0), &percent(pct), Font::Small, p.dim);
            let track = rect(row.x, mid + 7.0, row.w - 12.0, 4.0);
            ui.c.round(track, 2.0, p.hover);
            let fill = rect(track.x, track.y, (track.w * pct as f32 / 100.0).max(4.0), 4.0);
            ui.c.round_gradient(fill, 2.0, p.fill, p.blue);
        }
    }
    if !off.is_empty() {
        let names: Vec<&str> = off.iter().map(|&c| named(c)).collect();
        let text = format!("{} {}", t!("Boş ya da duran:", "Empty or stopped:"), names.join(", "));
        note.gap(4.0);
        ui.c.paragraph(note, &text, Font::Small, p.dim);
    }
}

/// The saved profiles in a list and the ready-made ones as buttons.
fn profile_card(app: &mut App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    ui.card(r);
    let mut b = r.pad(18.0, 14.0);
    let mut head = b.top(34.0);
    let open = app.profile_open();
    let mut name = app.cfg.profile_name(app.cfg.profile);
    if open {
        name.push('*');
    }
    let active = (!open).then_some(app.cfg.profile);
    let list = head.take_right(156.0);
    if let Some(n) = ui.dropdown_as(list, id("profile choose", 0), &name, &app.cfg.profile_names(), active) {
        app.switch_profile(n);
    }
    ui.text(head, t!("Fan profili", "Fan profile"), Font::Title, p.text);
    let now = app.preset_now();
    ui.enabled = app.hw.boost.is_none();
    b.gap(8.0);
    let mut pick_one = None;
    for row in 0..2 {
        let mut line = b.top(34.0);
        b.gap(8.0);
        let w = (line.w - 8.0) / 2.0;
        for i in [2 * row, 2 * row + 1] {
            let cell = line.left(w);
            line.left(8.0);
            if ui.chip(cell, id("preset profile", i), preset_name(Preset::ALL[i]), now == Some(i)) {
                pick_one = Some(Preset::ALL[i]);
            }
        }
    }
    ui.enabled = true;
    if let Some(preset) = pick_one {
        app.apply_preset(preset);
    }
}

/// Height of the card below: three lines
const STATUS: f32 = 3.0 * 38.0 + 24.0;

/// Updates, drives and memory in one line each. A line leads to its page.
fn status_card(app: &mut App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    ui.card(r);
    let mut b = r.pad(10.0, 12.0);
    let (news, color) = app.updates.summary(p);
    let (drives, drives_ink, hot) = match (&app.disks.list, app.disks.worst()) {
        (None, _) => (t!("Diskler okunuyor…", "Reading the drives…").to_string(), p.dim, None),
        (_, Some((_, v))) => {
            let text = t!("Bir disk dikkat istiyor", "A drive needs attention");
            (text.to_string(), if v == Verdict::Bad { p.bad } else { p.warn }, None)
        }
        (Some(list), None) => {
            let known = list.iter().any(|d| d.health.is_some());
            let text = if known { t!("Diskler iyi durumda", "Drives in good health") } else { t!("Diskler", "Drives") };
            (text.to_string(), p.text, list.iter().filter_map(|d| d.temp).max())
        }
    };
    let used = app.memory.usage;
    let used = used.used as f32 * 100.0 / used.total.max(1) as f32;
    let memory = format!("{} {}", t!("Bellek", "Memory"), app.memory.short());
    let lines = [
        (Page::Updates, icon::SYNC, news, color, None),
        (Page::Disks, icon::DRIVE, drives, drives_ink, hot.map(|t| format!("{t} °C"))),
        (Page::Memory, icon::CHIP, memory, p.text, Some(percent(used.round() as u8))),
    ];
    for (i, (page, mark, text, ink, value)) in lines.into_iter().enumerate() {
        let mut line = b.top(38.0);
        let s = ui.sense(id("status", i), line);
        if s.over {
            ui.c.round(line, 7.0, p.raised);
        }
        ui.ring(line, 7.0, s);
        if s.clicked {
            app.go(page);
        }
        line.left(8.0);
        ui.center(line.left(20.0), mark, Font::Icon, p.accent);
        line.left(10.0);
        ui.center(line.take_right(22.0), icon::NEXT, Font::Icon, p.faint);
        if let Some(value) = value {
            let w = ui.c.measure(&value, Font::Strong) + 6.0;
            ui.right(line.take_right(w), &value, Font::Strong, p.text);
            line.take_right(6.0);
        }
        ui.text(line, &text, Font::Body, ink);
    }
}

/// Without administrator rights there is room for a way to the lights.
fn light_card(app: &mut App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    ui.card(r);
    let mut b = r.pad(18.0, 14.0);
    ui.text(b.top(26.0), t!("Işıklar", "Lighting"), Font::Title, p.text);
    let label = t!("Aç", "Open");
    let w = ui.button_width(icon::LIGHT, label);
    let mut line = b.top(36.0);
    line.y += 6.0;
    let side = line.take_right(w);
    if ui.button(side, id("light summary", 0), icon::LIGHT, label, Look::Normal) {
        app.go(Page::Lights);
    }
    ui.text(line, t!("Yönetici izni gerekmez.", "No administrator rights needed."), Font::Body, p.dim);
}

fn volt_card(app: &App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    ui.card(r);
    let (Some(labels), Some(sample)) = (app.hw.labels, app.hw.sample) else { return };
    let mut b = r.pad(18.0, 12.0);
    if b.h >= 100.0 {
        ui.text(b.top(24.0), t!("Voltajlar", "Voltages"), Font::Title, p.text);
        b.gap(4.0);
    }
    let h = (b.h / 3.0).min(26.0);
    let named = labels.volts.iter().zip(sample.volts).filter_map(|(name, v)| Some(((*name)?, v)));
    for (i, (name, v)) in named.enumerate() {
        let w = (b.w - 20.0) / 2.0;
        let c = rect(b.x + (w + 20.0) * (i % 2) as f32, b.y + h * (i / 2) as f32, w, h);
        ui.text(rect(c.x, c.y, c.w - 44.0, h), pick(name), Font::Small, p.dim);
        ui.right(c, &decimal(v, if v < 10.0 { 2 } else { 1 }), Font::Strong, p.text);
    }
}

/// Turkish puts the percent sign in front.
pub fn percent(v: u8) -> String {
    if crate::lang::is_turkish() { format!("%{v}") } else { format!("{v}%") }
}
