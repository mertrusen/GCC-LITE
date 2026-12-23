//! The computer at a glance: processor, graphics card, memory and a drive, live.

use std::collections::VecDeque;

use super::super::gfx::{Font, Rect, lerp, new_icons, rect};
use super::super::kit::{Input, Look, Memory, Ui, icon, id};
use super::super::theme::Palette;
use super::super::{Action, App};
use super::disks;
use super::home::percent;
use crate::disk::{Bus, Disk, Kind};
use crate::hw::HwError;
use crate::lang::{decimal, pick, size};
use crate::system::{Choice, Load};
use crate::t;
use crate::win;
use crate::worker::Status;

/// Seconds in the graphs
const KEEP: usize = 60;
/// How long the gauges take to reach a new value, ms
const EASE: u64 = 450;
/// The scale of the gauges, degrees. It is open at the bottom.
const FIRST: f32 = -135.0;
const SWEEP: f32 = 270.0;

const CPU: usize = 0;
const GPU: usize = 1;
const RAM: usize = 2;
const SSD: usize = 3;

/// Percent in use and °C
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Level {
    busy: Option<f32>,
    temp: Option<f32>,
}

#[derive(Default)]
pub struct View {
    pub load: Option<Load>,
    /// What the gauges show: on their way from one to the other since `at`
    from: [Level; 4],
    to: [Level; 4],
    at: u64,
    history: [VecDeque<f32>; 4],
    /// The drive and the graphics card to show
    drive: Option<u32>,
    card: usize,
    /// Where the page was drawn
    body: Rect,
}

impl View {
    fn drive<'a>(&self, disks: &'a disks::View) -> Option<&'a Disk> {
        let list = disks.list.as_deref()?;
        list.iter().find(|d| Some(d.number) == self.drive).or(list.first())
    }

    pub fn choice(&self, disks: &disks::View) -> Choice {
        let drive = self.drive(disks);
        // USB enclosures do not pass the question on.
        let warm = drive.is_some_and(|d| d.temp.is_some() && d.bus != Bus::Usb);
        Choice { card: self.card, drive: drive.map(|d| d.number), warm }
    }

    fn push(&mut self, load: Load, temps: [Option<f32>; 4], now: u64) {
        let used = load.memory.used as f32 * 100.0 / load.memory.total.max(1) as f32;
        let busy = [
            load.cpu,
            load.gpu.as_ref().and_then(|g| g.busy),
            (load.memory.total > 0).then_some(used),
            load.disk.map(|d| d.busy),
        ];
        self.from = self.levels(now);
        self.at = now;
        for i in 0..4 {
            self.to[i] = Level { busy: busy[i], temp: temps[i] };
            let h = &mut self.history[i];
            match busy[i] {
                Some(v) => {
                    if h.len() > KEEP {
                        h.pop_front();
                    }
                    h.push_back(v);
                }
                None => h.clear(),
            }
        }
        self.load = Some(load);
    }

    /// 0 when a measurement arrives, 1 when everything has reached it
    fn progress(&self, now: u64) -> f32 {
        let t = (now.saturating_sub(self.at) as f32 / EASE as f32).min(1.0);
        1.0 - (1.0 - t).powi(3)
    }

    pub fn moving(&self, now: u64) -> bool {
        self.load.is_some() && now.saturating_sub(self.at) < EASE
    }

    fn levels(&self, now: u64) -> [Level; 4] {
        let k = self.progress(now);
        // A value that was not there before does not start at zero.
        let ease = |a: Option<f32>, b: Option<f32>| b.map(|b| a.map_or(b, |a| a + (b - a) * k));
        std::array::from_fn(|i| Level {
            busy: ease(self.from[i].busy, self.to[i].busy),
            temp: ease(self.from[i].temp, self.to[i].temp),
        })
    }

    fn forget(&mut self, part: usize) {
        self.history[part].clear();
        (self.from[part], self.to[part]) = Default::default();
    }

    pub fn close(&mut self) {
        *self = View { drive: self.drive, card: self.card, body: self.body, ..View::default() };
    }
}

impl App {
    pub fn measured(&mut self, load: Load) {
        // From before another drive or card was chosen; the next one comes soon.
        if load.choice != self.system.choice(&self.disks) {
            return;
        }
        let listed = self.system.drive(&self.disks).and_then(|d| d.temp);
        let temps = [
            self.hw.sample.and_then(|s| s.temps[super::home::CPU]).map(f32::from),
            load.gpu.as_ref().and_then(|g| g.temp),
            self.hw.module_temp,
            load.disk_temp.or(listed).map(f32::from),
        ];
        self.system.push(load, temps, self.now);
    }

    /// Draws only what moves between two measurements, and says where that is.
    pub fn ease(&mut self) -> Vec<Rect> {
        let Some(mut canvas) = self.canvas.take() else { return Vec::new() };
        let mut mem = Memory::default();
        let mut ui = Ui::begin(&mut canvas, self.palette(), &mut mem, Input::default());
        let mut areas = Vec::with_capacity(8);
        for (part, r) in cards(self.system.body).into_iter().enumerate() {
            let at = place(r);
            for area in [at.ring(), at.graph] {
                ui.c.set_base(Some(area));
                // The round corners of the card let it shine through.
                ui.c.fill(area, ui.p.bg);
                moving(self, &mut ui, r, part);
                areas.push(area);
            }
        }
        ui.c.set_base(None);
        self.canvas = Some(canvas);
        areas
    }

    /// `AMD Ryzen 7 9700X · NVIDIA GeForce RTX 5070 · 16 GB DDR5-6000`
    pub fn summary(&self) -> String {
        let card = self.system.load.as_ref().and_then(|l| l.gpu.as_ref()).map_or("", |g| g.name.as_str());
        let memory = if self.memory.usage.total > 0 { self.memory.short() } else { String::new() };
        let parts = [self.cpu.as_str(), card, &memory];
        parts.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  ·  ")
    }
}

/// Colours of a part, for both ends of its scale: the ring of the logo.
fn inks(part: usize, dark: bool) -> (u32, u32) {
    match (part, dark) {
        (CPU, true) => (0x2D_E2C8, 0x38_B6FF),
        (GPU, true) => (0x8B_5CFF, 0xE0_5CFF),
        (RAM, true) => (0x38_80FF, 0x5C_D1FF),
        (_, true) => (0xFF_5CA8, 0xFF_9A5C),
        (CPU, _) => (0x0A_8F80, 0x0B_7FC4),
        (GPU, _) => (0x6B_3FE0, 0xA6_3BD1),
        (RAM, _) => (0x1F_5FD6, 0x14_87B8),
        _ => (0xD1_2E7E, 0xC8_5A22),
    }
}

/// From when on a part is warm and hot, °C
fn limits(part: usize, drive: Option<&Disk>) -> (f32, f32) {
    match part {
        CPU => (70.0, 85.0),
        GPU => (75.0, 87.0),
        RAM => (60.0, 75.0),
        // The drive says itself what is too much.
        _ => drive.and_then(|d| d.limit).map_or((60.0, 70.0), |l| (f32::from(l) - 10.0, f32::from(l))),
    }
}

fn heat(p: &Palette, t: f32, (warm, hot): (f32, f32)) -> u32 {
    if t < warm {
        lerp(p.accent, p.warn, 1.0 - (warm - t) / 12.0)
    } else {
        lerp(p.warn, p.bad, (t - warm) / (hot - warm))
    }
}

const GAP: f32 = 14.0;
const FOOT: f32 = 66.0;
/// Height of one line of text next to a gauge
const LINE: f32 = 24.0;

/// Width of a gauge, and how far its light reaches, as parts of its radius
const THICK: f32 = 0.17;
const SHINE: f32 = 0.19;

/// Places inside a card
struct Place {
    cx: f32,
    cy: f32,
    radius: f32,
    graph: Rect,
}

fn place(r: Rect) -> Place {
    // The gauge grows with the window.
    let radius = ((r.h - 246.0) * 0.30 + 62.0).clamp(40.0, 104.0);
    // Its light ends below the title.
    let (cx, cy) = (r.x + radius + 28.0, r.y + 38.0 + radius * (1.0 + SHINE));
    let top = cy + radius * 0.92;
    Place { cx, cy, radius, graph: rect(r.x + 1.0, top, r.w - 2.0, r.bottom() - 1.0 - top) }
}

impl Place {
    /// Everything of the gauge that is not over the graph
    fn ring(&self) -> Rect {
        let reach = self.radius * (1.0 + SHINE);
        rect(self.cx - reach, self.cy - reach, 2.0 * reach, self.graph.y - self.cy + reach)
    }
}

fn cards(mut r: Rect) -> [Rect; 4] {
    r.h -= FOOT + GAP;
    let (w, h) = ((r.w - GAP) / 2.0, (r.h - GAP) / 2.0);
    std::array::from_fn(|i| rect(r.x + (w + GAP) * (i % 2) as f32, r.y + (h + GAP) * (i / 2) as f32, w, h))
}

pub fn draw(app: &mut App, ui: &mut Ui, r: Rect) {
    let r = super::header(ui, r, t!("Sistem", "System"), &app.summary());
    app.system.body = r;
    for (part, c) in cards(r).into_iter().enumerate() {
        card(app, ui, c, part);
    }
    strip(app, ui, rect(r.x, r.bottom() - FOOT, r.w, FOOT));
}

/// The card with everything that moves between two measurements.
fn moving(app: &App, ui: &mut Ui, r: Rect, part: usize) {
    let p = ui.p;
    ui.card(r);
    let (ink, end) = inks(part, p.dark);
    let at = place(r);
    ui.c.set_clip(Some(r.inset(1.0)));
    ui.c.glow(at.cx, at.cy, at.radius * 2.1, ink, if p.dark { 0.13 } else { 0.07 });
    history(app, ui, at.graph, part, ink);
    ui.c.set_clip(None);
    ui.corners(r);
    let limits = limits(part, app.system.drive(&app.disks));
    gauge(ui, (at.cx, at.cy), at.radius, app.system.levels(app.now)[part], (ink, end), limits);
}

fn card(app: &mut App, ui: &mut Ui, r: Rect, part: usize) {
    moving(app, ui, r, part);
    let (ink, end) = inks(part, ui.p.dark);
    let mut head = r.pad(18.0, 12.0).top(26.0);
    title(app, ui, &mut head, part, ink);

    let at = place(r);
    let x = at.cx + at.radius + 26.0;
    let side = rect(x, r.y + 48.0, r.right() - 18.0 - x, at.graph.y - r.y - 48.0);
    match part {
        CPU => processor(app, ui, side, (ink, end)),
        GPU => graphics(app, ui, side, (ink, end)),
        RAM => memory(app, ui, side, ink),
        _ => drive(app, ui, side, (ink, end)),
    }
}

/// Name of the part, what it is, and buttons where there are several.
fn title(app: &mut App, ui: &mut Ui, head: &mut Rect, part: usize, ink: u32) {
    let p = ui.p;
    let (cpu, ram) = if new_icons() { (icon::CPU, icon::RAM) } else { (icon::CHIP, icon::CARD) };
    let (mark, name) = match part {
        CPU => (cpu, t!("İşlemci", "Processor")),
        GPU => (icon::SCREEN, t!("Ekran kartı", "Graphics card")),
        RAM => (ram, "RAM"),
        _ => {
            let name = match app.system.drive(&app.disks).map(|d| d.kind) {
                Some(Kind::Hdd) => "HDD",
                Some(Kind::Unknown) => t!("Disk", "Drive"),
                _ => "SSD",
            };
            (icon::DRIVE, name)
        }
    };
    ui.center(head.left(18.0), mark, Font::Icon, ink);
    head.left(10.0);
    let w = ui.c.measure(name, Font::Title) + 10.0;
    ui.text(head.left(w), name, Font::Title, p.text);

    let mut choices: Vec<(String, usize)> = Vec::new();
    let mut active = 0;
    if part == GPU {
        let n = app.system.load.as_ref().map_or(0, |l| l.cards);
        choices = (0..n).map(|i| ((i + 1).to_string(), i)).collect();
        active = app.system.card;
    } else if part == SSD {
        let list = app.disks.list.as_deref().unwrap_or_default();
        let label = |d: &Disk| d.volumes.first().map_or(format!("#{}", d.number), |v| format!("{}:", v.letter));
        choices = list.iter().map(|d| (label(d), d.number as usize)).collect();
        active = app.system.drive(&app.disks).map_or(0, |d| d.number as usize);
    }
    if choices.len() > 1 {
        choices.truncate(6);
        let w = 34.0;
        let mut row = head.take_right((w + 4.0) * choices.len() as f32 - 4.0);
        head.take_right(8.0);
        for (label, n) in choices {
            let cell = row.left(w);
            row.left(4.0);
            if ui.chip(rect(cell.x, cell.y + 1.0, w, 24.0), id("part choice", 16 * part + n), &label, n == active) {
                if part == GPU {
                    app.system.card = n;
                } else {
                    app.system.drive = Some(n as u32);
                }
                app.system.forget(part);
            }
        }
    }
    let load = app.system.load.as_ref();
    let model = match part {
        CPU => app.cpu.clone(),
        GPU => load.and_then(|l| l.gpu.as_ref()).map_or(String::new(), |g| g.name.clone()),
        RAM if app.memory.usage.total > 0 => app.memory.short(),
        SSD => app.system.drive(&app.disks).map_or(String::new(), |d| d.model.clone()),
        _ => String::new(),
    };
    ui.text(*head, &model, Font::Small, p.dim);
}

fn gauge(ui: &mut Ui, (cx, cy): (f32, f32), radius: f32, level: Level, (ink, end): (u32, u32), limits: (f32, f32)) {
    let p = ui.p;
    let shine = if p.dark { 0.50 } else { 0.24 };
    let thick = radius * THICK;
    let r = radius - thick / 2.0;
    let last = FIRST + SWEEP;
    ui.c.arc(cx, cy, r, thick, FIRST, last, p.raised);
    if let Some(v) = level.busy {
        let to = FIRST + SWEEP * v.clamp(0.0, 100.0) / 100.0;
        let color = |deg: f32| lerp(ink, end, (deg - FIRST) / SWEEP);
        ui.c.glow_arc(cx, cy, r, thick, (FIRST, to), radius * SHINE, shine, color);
    }
    let (r, thick) = (radius * 0.735, radius * 0.065);
    ui.c.arc(cx, cy, r, thick, FIRST, last, p.raised);
    if let Some(t) = level.temp {
        let to = FIRST + SWEEP * t.clamp(0.0, 100.0) / 100.0;
        let color = |deg: f32| heat(p, (deg - FIRST) * 100.0 / SWEEP, limits);
        ui.c.glow_arc(cx, cy, r, thick, (FIRST, to), thick * 1.4, shine, color);
    }
    let value = level.busy.map_or("–".into(), |v| percent(v.round() as u8));
    // Three digits need a smaller font inside a small ring.
    let font = if ui.c.measure(&value, Font::Huge) > radius * 1.24 { Font::Heading } else { Font::Huge };
    ui.center(rect(cx - radius, cy - 24.0, 2.0 * radius, 44.0), &value, font, p.text);
    let (text, color) = match level.temp {
        Some(t) => (format!("{} °C", t.round()), heat(p, t, limits)),
        None => ("– °C".into(), p.faint),
    };
    ui.center(rect(cx - 45.0, cy + radius * 0.76 - 12.0, 90.0, 24.0), &text, Font::Title, color);
}

/// The last minute, from 0 to 100 percent.
fn history(app: &App, ui: &mut Ui, g: Rect, part: usize, ink: u32) {
    let p = ui.p;
    for k in [0.5, 1.0] {
        let y = g.bottom() - (g.h - 4.0) * k;
        ui.c.fill(rect(g.x, y, g.w, 1.0 / ui.c.scale), lerp(p.card, p.border, 0.6));
    }
    let values = &app.system.history[part];
    if values.is_empty() {
        return;
    }
    let step = g.w / (KEEP - 1) as f32;
    // The newest value slides in from the right.
    let x0 = g.right() + step * (1.0 - app.system.progress(app.now)) - step * (values.len() - 1) as f32;
    let y = |v: f32| g.bottom() - 1.5 - (g.h - 5.5) * v.clamp(0.0, 100.0) / 100.0;
    let pts: Vec<(f32, f32)> = values.iter().enumerate().map(|(i, &v)| (x0 + step * i as f32, y(v))).collect();
    ui.c.area(&pts, g.bottom(), ink, if p.dark { 0.36 } else { 0.26 });
    ui.c.polyline(&pts, 2.0, ink);
}

fn line(ui: &Ui, side: &mut Rect, label: &str, value: &str) {
    let p = ui.p;
    let row = side.top(LINE);
    let w = ui.c.measure(value, Font::Strong) + 4.0;
    ui.text(rect(row.x, row.y, (row.w - w - 6.0).max(0.0), row.h), label, Font::Body, p.dim);
    ui.right(row, value, Font::Strong, p.text);
}

fn bar(ui: &mut Ui, side: &mut Rect, share: f32, (ink, end): (u32, u32)) {
    side.gap(5.0);
    let track = side.top(6.0);
    ui.c.round(track, 3.0, ui.p.raised);
    let w = (track.w * share.clamp(0.0, 1.0)).max(6.0);
    ui.c.round_gradient(rect(track.x, track.y, w, 6.0), 3.0, ink, end);
}

/// `4,38 GHz`, below that `630 MHz`
fn clock(mhz: f32) -> String {
    if mhz >= 1000.0 { format!("{} GHz", decimal(mhz / 1000.0, 2)) } else { format!("{mhz:.0} MHz") }
}

/// Bytes per second, without units that change all the time.
fn rate(v: f32) -> String {
    let (kb, s) = (v / 1024.0, t!("sn", "s"));
    if kb < 1000.0 { format!("{kb:.0} KB/{s}") } else { format!("{} MB/{s}", decimal(kb / 1024.0, 1)) }
}

/// `1,8 / 11,7 GB`
fn of(used: u64, total: u64) -> String {
    let gb = |v: u64| v as f32 / (1u64 << 30) as f32;
    let digits = usize::from(gb(total) < 100.0);
    format!("{} / {} GB", decimal(gb(used), digits), decimal(gb(total), digits))
}

const NONE: &str = "–";

fn processor(app: &App, ui: &mut Ui, mut side: Rect, (ink, end): (u32, u32)) {
    let p = ui.p;
    let load = app.system.load.as_ref();
    let cores = load.map_or(&[][..], |l| &l.cores);
    line(ui, &mut side, t!("Saat hızı", "Clock"), &load.and_then(|l| l.clock).map_or(NONE.into(), clock));
    let most = cores.iter().copied().reduce(f32::max).map_or(NONE.into(), |v| percent(v.round() as u8));
    line(ui, &mut side, t!("En yoğun çekirdek", "Busiest core"), &most);
    if cores.is_empty() {
        return;
    }
    side.gap(8.0);
    // One bar for each logical processor
    let h = (side.h - 8.0).clamp(12.0, 60.0);
    let cell = side.w / cores.len() as f32;
    let w = (cell * 0.72).min(16.0);
    for (i, &v) in cores.iter().enumerate() {
        let b = rect(side.x + cell * i as f32 + (cell - w) / 2.0, side.y, w, h);
        let round = (w / 2.0).min(3.0);
        ui.c.round(b, round, p.raised);
        let fill = (h * v / 100.0).max(2.0);
        let color = lerp(ink, end, i as f32 / cores.len() as f32);
        ui.c.round(rect(b.x, b.bottom() - fill, w, fill), round, color);
    }
}

fn graphics(app: &App, ui: &mut Ui, mut side: Rect, inks: (u32, u32)) {
    let load = app.system.load.as_ref();
    let Some(g) = load.and_then(|l| l.gpu.as_ref()) else {
        if load.is_some() {
            ui.text(side.top(24.0), t!("Ekran kartı okunamadı.", "No graphics card found."), Font::Body, ui.p.dim);
        }
        return;
    };
    line(ui, &mut side, t!("Saat hızı", "Clock"), &g.clock.map_or(NONE.into(), clock));
    if let Some(v) = g.power {
        line(ui, &mut side, t!("Güç", "Power"), &percent(v.round().min(255.0) as u8));
    }
    if let Some(n) = g.rpm {
        line(ui, &mut side, "Fan", &format!("{n} {}", t!("d/dk", "RPM")));
    }
    let label = t!("Bellek", "Memory");
    // Built-in graphics take what they need from the memory of the computer.
    if g.memory.1 < 1 << 30 {
        line(ui, &mut side, label, &size(g.memory.0 + g.shared, 1024));
        return;
    }
    line(ui, &mut side, label, &of(g.memory.0, g.memory.1));
    bar(ui, &mut side, g.memory.0 as f32 / g.memory.1 as f32, inks);
}

fn memory(app: &App, ui: &mut Ui, mut side: Rect, ink: u32) {
    let p = ui.p;
    let u = app.system.load.as_ref().map_or(app.memory.usage, |l| l.memory);
    line(ui, &mut side, t!("Dolu", "In use"), &of(u.used, u.total));
    line(ui, &mut side, t!("Boş", "Free"), &size(u.total.saturating_sub(u.used), 1024));
    if let Some(top) = app.memory.top.first() {
        let label = format!("{} {}", t!("En çok:", "Most:"), top.name);
        line(ui, &mut side, &label, &size(top.bytes, 1024));
    }
    // The slots of the board, the full ones lit
    let slots = app.memory.slots.as_deref().unwrap_or_default();
    if slots.is_empty() || side.h < 26.0 {
        return;
    }
    side.gap(8.0);
    let n = slots.len().min(8);
    let w = (side.w - 6.0 * (n - 1) as f32) / n as f32;
    for s in &slots[..n] {
        let b = side.left(w);
        side.left(6.0);
        let b = rect(b.x, b.y, w, 18.0);
        let full = s.module.is_some();
        ui.c.round(b, 4.0, if full { lerp(p.card, ink, 0.28) } else { p.raised });
        ui.center(b, &s.name, Font::Small, if full { p.text } else { p.faint });
    }
}

fn drive(app: &App, ui: &mut Ui, mut side: Rect, inks: (u32, u32)) {
    let work = app.system.load.as_ref().and_then(|l| l.disk);
    line(ui, &mut side, t!("Okuma", "Read"), &work.map_or(NONE.into(), |w| rate(w.read)));
    line(ui, &mut side, t!("Yazma", "Write"), &work.map_or(NONE.into(), |w| rate(w.written)));
    let Some(d) = app.system.drive(&app.disks) else { return };
    let space = d.volumes.iter().filter_map(|v| v.space);
    let (total, free) = space.fold((0, 0), |a, v| (a.0 + v.0, a.1 + v.1));
    if total > 0 {
        line(ui, &mut side, t!("Boş alan", "Free space"), &size(free, 1024));
        bar(ui, &mut side, 1.0 - free as f32 / total as f32, inks);
    }
}

fn uptime(ms: u64) -> String {
    let m = ms / 60_000;
    let (d, h, m) = (m / 1440, m / 60 % 24, m % 60);
    let (day, hour, minute) = (t!("gün", "d"), t!("sa", "h"), t!("dk", "min"));
    match (d, h) {
        (0, 0) => format!("{m} {minute}"),
        (0, _) => format!("{h} {hour} {m} {minute}"),
        _ => format!("{d} {day} {h} {hour}"),
    }
}

/// Fans and what else is worth a glance, in one row.
fn strip(app: &mut App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    ui.card(r);
    let mut b = r.pad(18.0, 10.0);
    if app.hw.status == Status::Failed(HwError::AccessDenied) {
        let label = t!("Yönetici olarak aç", "Restart as administrator");
        let w = ui.button_width(icon::SHIELD, label);
        let side = b.take_right(w);
        if ui.button(rect(side.x, side.y + 5.0, w, 36.0), id("administrator", 0), icon::SHIELD, label, Look::Normal) {
            app.act(Action::Elevate);
        }
        b.take_right(12.0);
        let text = t!("İşlemci, RAM ve fanlar için izin gerekiyor:", "Processor, RAM and fans need permission:");
        let w = ui.c.measure(text, Font::Small).min(b.w * 0.45);
        ui.right(b.take_right(w + 4.0), text, Font::Small, p.dim);
        b.take_right(12.0);
    }
    let (down, up) = match app.system.load.as_ref().and_then(|l| l.net) {
        Some((down, up)) => (rate(down), rate(up)),
        None => (NONE.into(), NONE.into()),
    };
    let always = [
        (t!("İndirme", "Download"), down, p.text),
        (t!("Yükleme", "Upload"), up, p.text),
        (t!("Açık kalma", "Uptime"), uptime(win::tick()), p.text),
    ];
    let mut cells: Vec<(&str, String, u32)> = Vec::new();
    if let (Some(labels), Some(sample)) = (app.hw.labels, app.hw.sample) {
        for &ch in app.hw.channels.iter().filter(|&&c| sample.rpm[c] > 0) {
            let name = labels.fans[ch].map_or("Fan", |f| pick(f.0));
            cells.push((name, format!("{} {}", sample.rpm[ch], t!("d/dk", "RPM")), p.text));
        }
        // The voltage regulators get hotter than anything else on the board.
        const VRM: usize = 4;
        if let Some((name, t)) = labels.temps[VRM].zip(sample.temps[VRM]) {
            cells.truncate(((b.w / 104.0) as usize).saturating_sub(always.len() + 1));
            cells.push((pick(name), format!("{t} °C"), p.text));
        }
    }
    cells.truncate(((b.w / 104.0) as usize).saturating_sub(always.len()));
    cells.extend(always);
    let w = b.w / cells.len() as f32;
    for (i, (label, value, ink)) in cells.into_iter().enumerate() {
        let c = b.left(w);
        if i > 0 {
            ui.c.fill(rect(c.x - 10.0, c.y + 6.0, 1.0 / ui.c.scale, c.h - 12.0), p.border);
        }
        // `CPU OPT / pump`: the second half only where there is room for it
        let wide = ui.c.measure(label, Font::Small) > w - 12.0;
        let label = if wide { label.split(" / ").next().unwrap_or(label) } else { label };
        ui.text(rect(c.x, c.y + 2.0, w - 11.0, 18.0), label, Font::Small, p.dim);
        ui.text(rect(c.x, c.y + 21.0, w - 11.0, 22.0), &value, Font::Strong, ink);
    }
}

#[cfg(test)]
pub mod tests {
    use super::super::super::Page;
    use super::super::super::shots::{demo, render};
    use super::super::super::theme::{DARK, LIGHT};
    use super::*;
    use crate::memory::Usage;
    use crate::system::{Graphics, Traffic};

    /// A minute in a game.
    pub fn fill(a: &mut App) {
        let gb = |n: f32| (n * (1u64 << 30) as f32) as u64;
        a.hw.module_temp = Some(41.5);
        let choice = a.system.choice(&a.disks);
        for i in 0..KEEP + 1 {
            let x = i as f32;
            let wave = |a: f32, b: f32| (x / a).sin() * (x / b).cos();
            let cores = (0..16).map(|c| (34.0 + 30.0 * ((c * 7 + i) as f32).sin()).clamp(1.0, 100.0)).collect();
            let load = Load {
                choice,
                cpu: Some(36.0 + 12.0 * wave(5.0, 13.0) + 5.0 * wave(1.3, 3.0)),
                cores,
                clock: Some(5230.0),
                memory: Usage { total: gb(31.1), used: gb(17.6 + 1.2 * wave(9.0, 31.0)) },
                cards: 2,
                gpu: Some(Graphics {
                    name: "NVIDIA GeForce RTX 5070".into(),
                    busy: Some(78.0 + 14.0 * wave(7.0, 11.0) + 5.0 * wave(1.1, 2.0)),
                    temp: Some(63.4),
                    memory: (gb(7.9), gb(11.66)),
                    shared: gb(0.2),
                    clock: Some(2790.0),
                    power: Some(74.0),
                    rpm: Some(1480),
                }),
                disk: Some(Traffic {
                    busy: (16.0 * wave(3.0, 7.0).abs() + 40.0 * wave(2.0, 19.0).max(0.6) - 23.0).max(0.4),
                    read: 214.0e6,
                    written: 38.5e6,
                }),
                disk_temp: Some(47),
                net: Some((5.4e6, 212.0e3)),
            };
            a.now = 1000 * i as u64;
            a.measured(load);
        }
        a.now += EASE;
    }

    #[test]
    fn gauges_move_to_the_new_value() {
        let mut a = demo();
        fill(&mut a);
        let v = &mut a.system;
        let load = v.load.clone().unwrap();
        let t = a.now + 1000;
        let before = v.levels(t)[CPU];
        v.push(Load { cpu: Some(80.0), ..load.clone() }, [Some(90.0), None, None, None], t);
        assert_eq!(v.levels(t)[CPU], before);
        assert!(v.moving(t) && !v.moving(t + EASE));
        let half = v.levels(t + EASE / 4)[CPU].busy.unwrap();
        assert!(half > before.busy.unwrap() && half < 80.0, "{half}");
        assert_eq!(v.levels(t + EASE)[CPU], Level { busy: Some(80.0), temp: Some(90.0) });
        // What is not known is not shown, and appears at once when it is.
        assert_eq!(v.levels(t)[GPU].temp, None);
        v.push(load, [None, Some(61.0), None, None], t + 1000);
        assert_eq!((v.levels(t + 1000)[CPU].temp, v.levels(t + 1000)[GPU].temp), (None, Some(61.0)));
        assert_eq!(v.history[CPU].len(), KEEP + 1);
    }

    #[test]
    fn easing_draws_the_same_as_a_whole_frame() {
        for (w, h, scale) in [(1060, 700, 1.0), (1000, 660, 1.0), (1590, 1050, 1.5), (1900, 1000, 1.0)] {
            let mut a = demo();
            a.page = Page::System;
            fill(&mut a);
            let load = Load { cpu: Some(97.0), disk_temp: Some(71), ..a.system.load.clone().unwrap() };
            a.now += 1000 - EASE;
            a.measured(load);
            render(&mut a, w, h, scale);
            let first = a.canvas.as_mut().unwrap().pixels().to_vec();
            a.now += EASE / 3;
            let areas = a.ease();
            let eased = a.canvas.as_mut().unwrap().pixels().to_vec();
            a.frame(Input::default());
            let whole = a.canvas.as_mut().unwrap().pixels();
            // Below the cards is the time.
            let end = (areas[7].bottom() * scale) as usize * w as usize;
            let wrong = (0..end).filter(|&i| eased[i] != whole[i]).map(|i| (i % w as usize, i / w as usize));
            assert_eq!(wrong.collect::<Vec<_>>(), [], "{w}×{h}");
            assert!(first[..end] != whole[..end]);
        }
    }

    #[test]
    fn another_drive_starts_with_an_empty_graph() {
        let mut a = demo();
        fill(&mut a);
        let old = a.system.load.clone().unwrap();
        a.system.drive = Some(2);
        a.system.forget(SSD);
        // It is on USB, so it is not asked for its temperature.
        assert_eq!(a.system.choice(&a.disks), Choice { card: 0, drive: Some(2), warm: false });
        a.measured(old);
        assert!(a.system.history[SSD].is_empty(), "a measurement of the drive before");
        // A drive that was pulled out: back to the first one.
        a.system.drive = Some(77);
        assert_eq!(a.system.choice(&a.disks), Choice { card: 0, drive: Some(1), warm: true });
        a.disks.list = None;
        assert_eq!(a.system.choice(&a.disks), Choice::default());
        a.system.close();
        assert!(a.system.load.is_none() && a.system.drive == Some(77));
    }

    #[test]
    fn colours_can_be_told_from_the_card() {
        for p in [&DARK, &LIGHT] {
            for part in 0..4 {
                let (a, b) = inks(part, p.dark);
                for c in [a, b, lerp(a, b, 0.5)] {
                    let contrast = super::super::super::theme::contrast(c, p.card);
                    assert!(contrast >= 3.0, "{part} {c:06X}: {contrast}");
                }
            }
            let l = limits(CPU, None);
            assert_eq!(heat(p, 40.0, l), p.accent);
            assert_eq!(heat(p, 70.0, l), p.warn);
            assert_eq!(heat(p, 95.0, l), p.bad);
        }
    }

    #[test]
    fn time_since_the_start() {
        let minutes = |m: u64| uptime(m * 60_000);
        let expected = if crate::lang::is_turkish() {
            ["7 dk", "2 sa 18 dk", "3 gün 4 sa"]
        } else {
            ["7 min", "2 h 18 min", "3 d 4 h"]
        };
        assert_eq!([minutes(7), minutes(138), minutes(3 * 1440 + 245)], expected);
    }
}
