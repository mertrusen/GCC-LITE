//! The processor: what it does right now, every core, and what it is.

use super::super::App;
use super::super::gfx::{Font, Rect, rect};
use super::super::kit::Ui;
use super::past::{self, Value};
use super::system::{CPU, clock, inks, line};
use super::{header_inside, home};
use crate::cpu::{self, Chip, Program, Programs};
use crate::lang::{decimal, percent, pick, size};
use crate::t;

const PROGRAMS: usize = 8;

#[derive(Default)]
pub struct View {
    pub chip: Option<Chip>,
    programs: Programs,
    pub top: Option<Vec<Program>>,
    pub open: bool,
}

impl View {
    pub fn sample(&mut self) {
        self.open = true;
        self.chip.get_or_insert_with(cpu::chip);
        if let Some(top) = self.programs.sample(PROGRAMS) {
            self.top = Some(top);
        }
    }

    /// Nothing but the description of the processor is kept.
    pub fn close(&mut self) {
        *self = View { chip: self.chip.take(), ..View::default() };
    }
}

pub fn draw(app: &mut App, ui: &mut Ui, r: Rect) {
    let name = app.cpu.clone();
    let mut r = header_inside(app, ui, r, t!("İşlemci", "Processor"), &name);
    values(app, ui, r.top(92.0));
    r.gap(14.0);
    let mut left = r.left((r.w - 14.0) * 0.6);
    r.left(14.0);
    cores(app, ui, left.top((left.h - 14.0) * 0.5));
    left.gap(14.0);
    programs(app, ui, left);
    about(app, ui, r);
}

/// Voltages of the processor, as the board calls them
fn voltages(app: &App) -> Vec<(&'static str, f32)> {
    let (Some(labels), Some(sample)) = (app.hw.labels, app.hw.sample) else { return Vec::new() };
    let named = labels.volts.iter().zip(sample.volts).filter_map(|(name, v)| Some(((*name)?, v)));
    named.filter(|(name, _)| name.1.starts_with("CPU")).map(|(name, v)| (pick(name), v)).collect()
}

fn values(app: &App, ui: &mut Ui, mut r: Rect) {
    let p = ui.p;
    let load = app.system.load.as_ref();
    let now = |what, v: Option<f32>| v.map_or("–".to_owned(), |v| past::text(what, v));
    let most = |what| {
        let v = app.system.log.highest(what, &[CPU], 0.0);
        if v > 0.0 { format!("{} {}", t!("en yüksek", "highest"), past::text(what, v)) } else { String::new() }
    };
    let temp = app.hw.sample.and_then(|s| s.temps[home::CPU]).map(f32::from);
    let mut cells = vec![
        (t!("Kullanım", "Usage"), now(Value::Busy, load.and_then(|l| l.cpu)), most(Value::Busy)),
        (t!("Sıcaklık", "Temperature"), now(Value::Temp, temp), most(Value::Temp)),
    ];
    if let Some(w) = load.and_then(|l| l.watts) {
        cells.push((t!("Güç", "Power"), past::text(Value::Watt, w), most(Value::Watt)));
    }
    let base = app.processor.chip.as_ref().and_then(|c| c.base);
    let base = base.map_or(String::new(), |mhz| format!("{} {}", t!("temel", "base"), clock(mhz as f32)));
    cells.push((t!("Saat hızı", "Clock"), load.and_then(|l| l.clock).map_or("–".into(), clock), base));
    if let Some((name, v)) = voltages(app).into_iter().next() {
        cells.push((t!("Voltaj", "Voltage"), format!("{} V", decimal(v, 2)), name.to_owned()));
    }
    let w = (r.w - 12.0 * (cells.len() - 1) as f32) / cells.len() as f32;
    for (name, value, more) in cells {
        let c = r.left(w);
        r.left(12.0);
        ui.card(c);
        let mut b = c.pad(16.0, 11.0);
        ui.text(b.top(20.0), name, Font::Small, p.dim);
        ui.text(b.top(30.0), &value, Font::Heading, p.text);
        ui.text(b.top(20.0), &more, Font::Small, p.dim);
    }
}

/// Every logical processor in the last minute
fn cores(app: &App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    ui.card(r);
    let mut b = r.pad(16.0, 12.0);
    let head = b.top(26.0);
    ui.text(head, t!("Çekirdekler", "Cores"), Font::Title, p.text);
    let past = &app.system.cores;
    let n = past.back().map_or(0, Vec::len);
    b.gap(6.0);
    if n == 0 {
        return ui.center(b, t!("Ölçülüyor…", "Measuring…"), Font::Body, p.dim);
    }
    const GAP: f32 = 6.0;
    let columns = match n {
        0..=8 => 4,
        9..=32 => 8,
        _ => 16,
    };
    let rows = n.div_ceil(columns);
    let w = (b.w - GAP * (columns - 1) as f32) / columns as f32;
    let h = ((b.h - GAP * (rows - 1) as f32) / rows as f32).max(10.0);
    let ink = inks(CPU, p.dark).0;
    for i in 0..n {
        let c = rect(b.x + (w + GAP) * (i % columns) as f32, b.y + (h + GAP) * (i / columns) as f32, w, h);
        ui.c.card(c, 4.0, p.raised, p.border);
        let inner = c.inset(1.0);
        let step = inner.w / (KEEP - 1) as f32;
        let x = |k: usize| inner.right() - step * (past.len() - 1 - k) as f32;
        let y = |v: f32| inner.bottom() - inner.h * (v / 100.0).clamp(0.0, 1.0);
        let loads: Vec<f32> = past.iter().map(|all| all.get(i).copied().unwrap_or(0.0)).collect();
        let line: Vec<(f32, f32)> = calm(&loads).into_iter().enumerate().map(|(k, v)| (x(k), y(v))).collect();
        if line.len() > 1 {
            ui.c.area(&line, inner.bottom(), ink, 0.24);
            ui.c.polyline(&line, 1.25, ink);
        }
        if h >= 22.0 {
            let v = past.back().and_then(|all| all.get(i)).copied().unwrap_or(0.0);
            ui.center(rect(c.x, c.y + 2.0, c.w, 18.0), &past::text(Value::Busy, v), Font::Small, p.text);
        }
    }
}

/// Measurements that are kept for the cores
pub const KEEP: usize = 60;

/// The load of a core jumps with every measurement, and in a picture this small
/// that is only a hatched area. The average of the neighbours shows how it went.
fn calm(loads: &[f32]) -> Vec<f32> {
    const REACH: usize = 4;
    let near = |i: usize| &loads[i.saturating_sub(REACH)..(i + REACH + 1).min(loads.len())];
    (0..loads.len()).map(|i| near(i).iter().sum::<f32>() / near(i).len() as f32).collect()
}

fn programs(app: &App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    ui.card(r);
    let mut b = r.pad(16.0, 12.0);
    ui.text(b.top(26.0), t!("En çok işlemci kullananlar", "Busiest programs"), Font::Title, p.text);
    b.gap(2.0);
    let Some(list) = &app.processor.top else {
        return ui.center(b, t!("Ölçülüyor…", "Measuring…"), Font::Body, p.dim);
    };
    let most = list.first().map_or(1.0, |x| x.share).max(1.0);
    let fit = ((b.h / 32.0) as usize).clamp(1, PROGRAMS);
    let h = (b.h / fit as f32).min(38.0);
    for x in list.iter().take(fit) {
        let line = b.top(h);
        let mid = line.y + h / 2.0;
        let value = percent(decimal(x.share, 1));
        let w = ui.c.measure(&value, Font::Strong) + 12.0;
        ui.right(rect(line.right() - w, mid - 16.0, w, 20.0), &value, Font::Strong, p.text);
        let mut name = x.name.clone();
        if x.processes > 1 {
            name.push_str(&format!("  ×{}", x.processes));
        }
        ui.text(rect(line.x, mid - 16.0, line.w - w, 20.0), &name, Font::Body, p.text);
        ui.c.round(rect(line.x, mid + 7.0, line.w, 3.0), 1.5, p.hover);
        ui.c.round(rect(line.x, mid + 7.0, (line.w * x.share / most).clamp(3.0, line.w), 3.0), 1.5, p.fill);
    }
}

fn about(app: &App, ui: &mut Ui, r: Rect) {
    ui.card(r);
    let mut b = r.pad(18.0, 12.0);
    ui.text(b.top(26.0), t!("Özellikler", "Specifications"), Font::Title, ui.p.text);
    b.gap(6.0);
    let Some(c) = &app.processor.chip else { return };
    let mut rows: Vec<(&str, String)> = Vec::new();
    if let Some(design) = c.design {
        rows.push((t!("Mimari", "Architecture"), design.into()));
    }
    if let Some(socket) = &c.socket {
        rows.push((t!("Soket", "Socket"), socket.clone()));
    }
    // `8 + 16` where there are fast and small ones
    let cores = if c.small > 0 { format!("{} + {}", c.cores - c.small, c.small) } else { c.cores.to_string() };
    rows.push((t!("Çekirdekler", "Cores"), cores));
    rows.push((t!("İş parçacığı", "Threads"), c.threads.to_string()));
    if let Some(mhz) = c.base {
        rows.push((t!("Temel hız", "Base clock"), clock(mhz as f32)));
    }
    let names = [t!("L1 önbellek", "L1 cache"), t!("L2 önbellek", "L2 cache"), t!("L3 önbellek", "L3 cache")];
    for (name, bytes) in names.into_iter().zip(c.caches) {
        if bytes > 0 {
            rows.push((name, size(bytes, 1024)));
        }
    }
    rows.push((t!("Komut setleri", "Instruction sets"), c.sets.into()));
    let state = if c.virtual_machines { t!("Açık", "On") } else { t!("Kapalı", "Off") };
    rows.push((t!("Sanallaştırma", "Virtualization"), state.into()));
    for (name, v) in voltages(app) {
        rows.push((name, format!("{} V", decimal(v, 2))));
    }
    for (name, value) in rows {
        if b.h < 24.0 {
            break;
        }
        line(ui, &mut b, name, &value);
        b.gap(4.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jumping_loads_are_drawn_calmly() {
        let jumps: Vec<f32> = (0..KEEP).map(|i| if i % 2 == 0 { 0.0 } else { 100.0 }).collect();
        let line = calm(&jumps);
        assert_eq!(line.len(), jumps.len());
        assert!(line[4..KEEP - 4].iter().all(|v| (40.0..60.0).contains(v)), "{line:?}");
        assert_eq!(calm(&[25.0; 7]), [25.0; 7]);
        // Work that goes on for a while can still be seen.
        let work: Vec<f32> = (0..KEEP).map(|i| if (20..40).contains(&i) { 100.0 } else { 0.0 }).collect();
        assert_eq!((calm(&work)[10], calm(&work)[30], calm(&work)[50]), (0.0, 100.0, 0.0));
        assert!(calm(&[]).is_empty());
    }
}
