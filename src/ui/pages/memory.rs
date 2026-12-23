//! Memory: modules, use, and the programs that use the most.

use std::collections::VecDeque;

use super::super::App;
use super::super::gfx::{Font, Rect, rect};
use super::super::kit::{Ui, icon};
use super::header;
use super::home::percent;
use crate::lang::{decimal, size};
use crate::memory::{self, Hint, Program, Slot, Usage};
use crate::t;

/// Milliseconds between two samples.
pub const EVERY_MS: u32 = 2000;
/// Three minutes
const KEEP: usize = 90;
const PROGRAMS: usize = 8;

#[derive(Default)]
pub struct View {
    pub slots: Option<Vec<Slot>>,
    pub usage: Usage,
    pub history: VecDeque<f32>,
    pub top: Vec<Program>,
    buffer: Vec<u64>,
}

impl View {
    pub fn sample(&mut self) {
        self.slots.get_or_insert_with(memory::slots);
        let u = memory::usage();
        let top = memory::top(PROGRAMS, &mut self.buffer);
        self.push(u, top);
    }

    pub fn push(&mut self, usage: Usage, top: Vec<Program>) {
        (self.usage, self.top) = (usage, top);
        if self.history.len() >= KEEP {
            self.history.pop_front();
        }
        self.history.push_back(usage.used as f32 / usage.total.max(1) as f32);
    }

    /// Nothing but the description of the modules is kept.
    pub fn close(&mut self) {
        *self = View { slots: self.slots.take(), ..View::default() };
    }

    /// `16 GB DDR5-6000`
    pub fn short(&self) -> String {
        let modules: Vec<_> = self.slots.iter().flatten().filter_map(|s| s.module.as_ref()).collect();
        let Some(first) = modules.first() else { return size(self.usage.total, 1024) };
        let total: u64 = modules.iter().map(|m| m.megabytes).sum();
        let speed = modules.iter().map(|m| m.speed).min().filter(|&s| s > 0);
        let speed = speed.map_or(String::new(), |s| format!("-{s}"));
        format!("{} {}{speed}", size(total << 20, 1024), first.kind)
    }
}

pub fn draw(app: &mut App, ui: &mut Ui, r: Rect) {
    let v = &app.memory;
    let slots = v.slots.as_deref().unwrap_or_default();
    let channels = {
        let mut used: Vec<usize> = slots.iter().filter(|s| s.module.is_some()).filter_map(|s| s.channel).collect();
        used.sort_unstable();
        used.dedup();
        used.len()
    };
    let mut sub = v.short();
    match channels {
        0 => {}
        1 => sub.push_str(t!("  ·  tek kanal", "  ·  single channel")),
        2 => sub.push_str(t!("  ·  çift kanal", "  ·  dual channel")),
        n => sub.push_str(&format!("  ·  {n} {}", t!("kanal", "channels"))),
    }
    let mut r = header(ui, r, t!("Bellek", "Memory"), &sub);
    if !slots.is_empty() {
        // Up to four in a row, on workstation boards two rows.
        let columns = slots.len().min(4);
        let rows = slots.len().min(8).div_ceil(columns);
        let h = if rows == 1 { 128.0 } else { 92.0 };
        let w = (r.w - 12.0 * (columns - 1) as f32) / columns as f32;
        for row in slots.chunks(columns).take(rows) {
            let mut line = r.top(h);
            for s in row {
                stick(ui, line.left(w), s);
                line.left(12.0);
            }
            r.gap(12.0);
        }
    }
    for hint in memory::hints(slots) {
        let text = match hint {
            Hint::OneChannel(mate) => {
                let place = mate.and_then(|i| slots.get(i)).map_or(String::new(), |s| s.name.clone());
                let first = t!(
                    "Bellek tek kanalda çalışıyor, bu yüzden bant genişliğinin yarısı boşta.",
                    "The memory runs in one channel, so half of its bandwidth is unused."
                );
                if place.is_empty() {
                    let more = t!(
                        "Modülleri iki kanala paylaştırmak oyunlarda fark ettirir.",
                        "Spreading the modules over both channels helps in games."
                    );
                    format!("{first} {more}")
                } else if crate::lang::is_turkish() {
                    format!("{first} {place} yuvasına aynı modülden bir tane daha takmak oyunlarda fark ettirir.")
                } else {
                    format!("{first} A second module of the same kind in slot {place} helps in games.")
                }
            }
            Hint::Slow(rated, now) => {
                if crate::lang::is_turkish() {
                    format!(
                        "Modüller {rated} MT/s için üretilmiş ama {now} MT/s hızında çalışıyor. \
                         BIOS'ta XMP ya da EXPO profilini açmak hızlandırabilir."
                    )
                } else {
                    format!(
                        "The modules are made for {rated} MT/s but run at {now} MT/s. \
                         Turning on the XMP or EXPO profile in the BIOS may speed them up."
                    )
                }
            }
        };
        let line = r.top(ui.note_height(r.w, &text, 0.0));
        ui.note(line, icon::INFO, &text, false, 0.0);
        r.gap(12.0);
    }
    let left = r.left((r.w - 14.0) / 2.0);
    r.left(14.0);
    usage(app, ui, left);
    programs(app, ui, r);
}

/// One slot of the board, drawn as a module.
fn stick(ui: &mut Ui, r: Rect, s: &Slot) {
    let p = ui.p;
    let full = s.module.is_some();
    ui.c.card(r, 10.0, if full { p.card } else { p.bg }, p.border);
    // The contacts at the lower edge, with the notch
    let ink = if full { p.fill } else { p.border };
    let n = ((r.w - 32.0) / 9.0) as usize;
    for i in (0..n).filter(|&i| i != n * 5 / 9) {
        ui.c.fill(rect(r.x + 16.0 + 9.0 * i as f32, r.bottom() - 7.0, 5.0, 6.0), ink);
    }
    let mut b = r.pad(16.0, 10.0);
    let mut head = b.top(24.0);
    ui.text(head.left(head.w.min(72.0)), &s.name, Font::Strong, if full { p.accent } else { p.faint });
    let Some(m) = &s.module else {
        ui.right(head, t!("Boş", "Empty"), Font::Body, p.faint);
        return;
    };
    ui.right(head, m.kind, Font::Small, p.dim);
    if r.h > 100.0 {
        ui.text(b.top(30.0), &size(m.megabytes << 20, 1024), Font::Heading, p.text);
        ui.text(b.top(20.0), &format!("{} {}", m.maker, m.part), Font::Small, p.dim);
    } else {
        ui.text(b.top(20.0), &size(m.megabytes << 20, 1024), Font::Title, p.text);
    }
    let mut parts = Vec::new();
    if m.speed > 0 {
        parts.push(format!("{} MT/s", m.speed));
    }
    if m.volts > 0.0 {
        parts.push(format!("{} V", decimal(m.volts, 2)));
    }
    ui.text(b.top(20.0), &parts.join("  ·  "), Font::Small, p.dim);
}

fn usage(app: &App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    ui.card(r);
    let v = &app.memory;
    let now = v.history.back().copied().unwrap_or(0.0);
    let mut b = r.pad(20.0, 14.0);
    ui.text(b.top(26.0), t!("Kullanım", "In use"), Font::Title, p.text);
    let mut line = b.top(44.0);
    let value = percent((now * 100.0).round() as u8);
    let w = ui.c.measure(&value, Font::Huge) + 14.0;
    ui.text(line.left(w), &value, Font::Huge, p.text);
    let free = v.usage.total.saturating_sub(v.usage.used);
    ui.text(
        rect(line.x, line.y + 3.0, line.w, 20.0),
        &format!("{} / {}", size(v.usage.used, 1024), size(v.usage.total, 1024)),
        Font::Body,
        p.text,
    );
    let text = format!("{} {}", size(free, 1024), t!("kullanılabilir", "available"));
    ui.text(rect(line.x, line.y + 22.0, line.w, 18.0), &text, Font::Small, p.dim);
    b.gap(10.0);
    if b.h < 40.0 {
        return;
    }
    let g = rect(r.x + 1.0, b.y, r.w - 2.0, r.bottom() - 1.0 - b.y);
    let step = g.w / (KEEP - 1) as f32;
    let x0 = g.right() - step * v.history.len().saturating_sub(1) as f32;
    let pts: Vec<(f32, f32)> =
        v.history.iter().enumerate().map(|(i, &k)| (x0 + step * i as f32, g.bottom() - g.h * k)).collect();
    if pts.len() > 1 {
        let color = if now > 0.9 { p.warn } else { p.accent };
        ui.c.area(&pts, g.bottom(), color, 0.28);
        ui.corners(r);
        ui.c.polyline(&pts, 2.0, color);
    }
}

fn programs(app: &App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    ui.card(r);
    let mut b = r.pad(20.0, 14.0);
    ui.text(b.top(26.0), t!("En çok bellek kullananlar", "What uses the most"), Font::Title, p.text);
    b.gap(4.0);
    let list = &app.memory.top;
    let most = list.first().map_or(1, |x| x.bytes).max(1);
    let fit = ((b.h / 34.0) as usize).clamp(1, PROGRAMS);
    let h = (b.h / fit as f32).min(40.0);
    for x in list.iter().take(fit) {
        let line = b.top(h);
        let mid = line.y + h / 2.0;
        let name = match x.name.as_str() {
            "Memory Compression" => t!("Windows bellek sıkıştırması", "Windows memory compression"),
            other => other,
        };
        let value = size(x.bytes, 1024);
        let w = ui.c.measure(&value, Font::Strong) + 12.0;
        let text = rect(line.x, mid - 16.0, line.w - w, 20.0);
        ui.right(rect(line.right() - w, mid - 16.0, w, 20.0), &value, Font::Strong, p.text);
        let mut full = name.to_string();
        if x.processes > 1 {
            full.push_str(&format!("  ×{}", x.processes));
        }
        ui.text(text, &full, Font::Body, p.text);
        ui.c.round(rect(line.x, mid + 7.0, line.w, 3.0), 1.5, p.hover);
        let k = (x.bytes as f64 / most as f64) as f32;
        ui.c.round(rect(line.x, mid + 7.0, (line.w * k).max(3.0), 3.0), 1.5, p.fill);
    }
}
