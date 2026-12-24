//! What the parts of the computer did in the last hour, as graphs.

use std::collections::VecDeque;

use super::super::gfx::{Font, Rect, lerp, rect};
use super::super::kit::{Ui, id};
use super::super::{Action, App};
use super::system::{CPU, GPU, RAM, SSD, inks};
use crate::lang::{fill, percent};
use crate::t;
use crate::win;

/// Nothing older is kept.
const HOUR: u64 = 3_600_000;
const SPANS: [u64; 3] = [60_000, 600_000, HOUR];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Value {
    /// Percent in use
    Busy,
    /// °C
    Temp,
    /// Watts, only of the processor and the graphics card
    Watt,
}

const VALUES: [Value; 3] = [Value::Busy, Value::Temp, Value::Watt];

/// What was measured at one time. NaN stands for what is not known.
pub struct Moment {
    /// ms since Windows was started
    pub at: u64,
    /// Nothing was measured for a while before this
    first: bool,
    values: [[f32; 4]; 3],
}

impl Moment {
    pub fn new(at: u64, busy: [Option<f32>; 4], temp: [Option<f32>; 4], watt: [Option<f32>; 4]) -> Moment {
        Moment { at, first: false, values: [busy, temp, watt].map(|v| v.map(|v| v.unwrap_or(f32::NAN))) }
    }

    pub fn get(&self, what: Value, part: usize) -> Option<f32> {
        Some(self.values[what as usize][part]).filter(|v| !v.is_nan())
    }
}

#[derive(Default)]
pub struct Log {
    moments: VecDeque<Moment>,
    /// Usual time between two of them, ms
    every: u64,
}

impl Log {
    pub fn push(&mut self, mut m: Moment, every: u64) {
        let usual = self.every.max(every);
        m.first = self.moments.back().is_none_or(|b| m.at.saturating_sub(b.at) > 3 * usual + 500);
        self.every = every;
        while self.moments.front().is_some_and(|f| m.at.saturating_sub(f.at) > HOUR) {
            self.moments.pop_front();
        }
        self.moments.push_back(m);
    }

    /// Another drive or card was chosen: its past is not known.
    pub fn forget(&mut self, part: usize) {
        for m in &mut self.moments {
            for v in &mut m.values {
                v[part] = f32::NAN;
            }
        }
    }

    pub fn last(&self) -> Option<&Moment> {
        self.moments.back()
    }

    /// The last but one, if nothing was missed in between
    pub fn before_last(&self) -> Option<&Moment> {
        let n = self.moments.len();
        self.moments.back().filter(|m| !m.first && n > 1).map(|_| &self.moments[n - 2])
    }

    /// The measurement closest to a time, unless nothing was measured then.
    fn near(&self, at: f64) -> Option<&Moment> {
        let i = self.moments.partition_point(|m| (m.at as f64) < at);
        let (a, b) = (i.checked_sub(1).and_then(|i| self.moments.get(i)), self.moments.get(i));
        // Inside of a gap there is nothing to tell.
        if b.is_some_and(|b| b.first) && a.is_some_and(|a| at - a.at as f64 > 1500.0) {
            return b.filter(|b| b.at as f64 - at < 1500.0);
        }
        let far = |m: &&Moment| (m.at as f64 - at).abs();
        a.into_iter().chain(b).min_by(|a, b| far(a).total_cmp(&far(b)))
    }

    pub fn highest(&self, what: Value, parts: &[usize], from: f64) -> f32 {
        let recent = self.moments.iter().filter(|m| m.at as f64 >= from);
        recent.flat_map(|m| parts.iter().filter_map(|&p| m.get(what, p))).fold(0.0, f32::max)
    }
}

/// A piece of the past and where it is drawn.
#[derive(Clone, Copy)]
pub struct Frame {
    pub area: Rect,
    pub from: f64,
    pub to: f64,
    /// The value at the upper edge
    pub top: f32,
    /// Measurements closer together than this become one point
    pub step: f32,
}

impl Frame {
    fn x(&self, at: f64) -> f32 {
        self.area.x + self.area.w * ((at - self.from) / (self.to - self.from)) as f32
    }

    fn y(&self, v: f32) -> f32 {
        self.area.bottom() - self.area.h * (v / self.top).clamp(0.0, 1.0)
    }

    fn time(&self, x: f32) -> f64 {
        self.from + (self.to - self.from) * f64::from((x - self.area.x) / self.area.w)
    }

    /// One value as lines; where nothing was measured they stop. Measurements that
    /// are closer together than `step` become their mean.
    fn lines(&self, log: &Log, what: Value, part: usize) -> Vec<Vec<(f32, f32)>> {
        // One more on the left, so that the line begins at the edge.
        let start = log.moments.partition_point(|m| (m.at as f64) < self.from).saturating_sub(1);
        let shown = log.moments.len() - start;
        let points = self.area.w / self.step;
        let column = if shown as f32 > points { ((self.to - self.from) / f64::from(points)) as u64 } else { 0 };
        let mut lines: Vec<Vec<(f32, f32)>> = Vec::new();
        let mut open = false;
        // Column, how many, and their sums
        let (mut at, mut n, mut time, mut sum) = (u64::MAX, 0.0f64, 0.0f64, 0.0f32);
        let end = |lines: &mut Vec<Vec<(f32, f32)>>, n: &mut f64, time: &mut f64, sum: &mut f32| {
            if let Some(line) = lines.last_mut().filter(|_| *n > 0.0) {
                line.push((self.x(*time / *n), self.y(*sum / *n as f32)));
            }
            (*n, *time, *sum) = (0.0, 0.0, 0.0);
        };
        for m in log.moments.range(start..) {
            let v = m.get(what, part);
            let here = m.at / column.max(1);
            if m.first || v.is_none() || here != at {
                end(&mut lines, &mut n, &mut time, &mut sum);
            }
            open &= !m.first && v.is_some();
            if let Some(v) = v {
                if !open {
                    lines.push(Vec::new());
                    open = true;
                }
                (at, n, time, sum) = (here, n + 1.0, time + m.at as f64, sum + v);
            }
        }
        end(&mut lines, &mut n, &mut time, &mut sum);
        lines
    }

    pub fn draw(&self, ui: &mut Ui, log: &Log, (what, part): (Value, usize), (ink, thick, fill): (u32, f32, f32)) {
        for line in self.lines(log, what, part) {
            if let [(x, y)] = line[..] {
                ui.c.disc(x, y, thick, ink);
                continue;
            }
            if fill > 0.0 {
                ui.c.area(&line, self.area.bottom() + 1.0, ink, fill);
            }
            ui.c.polyline(&line, thick, ink);
        }
    }

    /// The value the drawn line has at this place
    fn height(&self, log: &Log, (what, part): (Value, usize), x: f32) -> Option<f32> {
        let lines = self.lines(log, what, part);
        let two = lines.iter().flat_map(|l| l.windows(2)).find(|w| w[0].0 <= x && x <= w[1].0);
        let y = match two {
            Some(w) => lerp_y(w[0], w[1], x),
            // Before the first point of a line, or behind its last
            None => {
                let ends = lines.iter().flatten().filter(|q| (q.0 - x).abs() <= self.step + 1.0);
                ends.min_by(|a, b| (a.0 - x).abs().total_cmp(&(b.0 - x).abs()))?.1
            }
        };
        Some((self.area.bottom() - y) / self.area.h * self.top)
    }

    /// The measurement under the mouse and where it is.
    pub fn under<'a>(&self, log: &'a Log, (x, y): (f32, f32)) -> Option<(&'a Moment, f32)> {
        if !self.area.contains(x, y) {
            return None;
        }
        let m = log.near(self.time(x))?;
        let x = self.x(m.at as f64);
        (self.area.x - 1.0..=self.area.right() + 1.0).contains(&x).then_some((m, x))
    }

    /// Marks a time and the values that belong to it.
    pub fn mark(&self, ui: &mut Ui, x: f32, dots: &[(f32, u32)]) {
        let (p, w) = (ui.p, 1.0 / ui.c.scale);
        ui.c.fill(rect(x - w / 2.0, self.area.y, w, self.area.h), p.dim);
        for &(v, ink) in dots {
            ui.c.disc(x, self.y(v), 5.0, p.card);
            ui.c.disc(x, self.y(v), 3.5, ink);
        }
    }
}

fn lerp_y(a: (f32, f32), b: (f32, f32), x: f32) -> f32 {
    a.1 + (b.1 - a.1) * ((x - a.0) / (b.0 - a.0).max(1e-3)).clamp(0.0, 1.0)
}

/// `12 sn önce`, `4 dk 10 sn önce`
pub fn ago(ms: u64) -> String {
    let s = (ms + 500) / 1000;
    match (s / 60, s % 60) {
        (0, 0) => t!("şimdi", "now").into(),
        (0, s) => fill(t!("{0} sn önce", "{0} s ago"), &[&s]),
        (m, 0) => fill(t!("{0} dk önce", "{0} min ago"), &[&m]),
        (m, s) => fill(t!("{0} dk {1} sn önce", "{0} min {1} s ago"), &[&m, &s]),
    }
}

/// `52 °C`; watts with a decimal while they are few
pub fn text(what: Value, v: f32) -> String {
    match what {
        Value::Busy => percent(v.round() as u8),
        Value::Temp => format!("{} °C", v.round()),
        Value::Watt => format!("{} W", v.round()),
    }
}

/// What the large graph shows.
#[derive(Default)]
pub struct Shown {
    pub span: usize,
    /// 0 for everything, else the part + 1
    pub part: usize,
    value: usize,
    /// Where it was drawn
    pub area: Rect,
}

fn part_name(part: usize) -> &'static str {
    match part {
        CPU => t!("İşlemci", "Processor"),
        GPU => t!("Ekran kartı", "Graphics card"),
        RAM => "RAM",
        _ => "SSD",
    }
}

fn value_name(v: Value) -> &'static str {
    match v {
        Value::Busy => t!("Kullanım", "Usage"),
        Value::Temp => t!("Sıcaklık", "Temperature"),
        Value::Watt => t!("Güç", "Power"),
    }
}

/// An end for the scale of the watts that is easy to divide by four
fn round_up(watts: f32) -> f32 {
    let steps = [20.0, 40.0, 80.0, 120.0, 160.0, 200.0, 280.0, 400.0, 600.0, 800.0];
    steps.into_iter().find(|&s| s >= watts).unwrap_or(1200.0)
}

/// Shortly after the start there is less than was asked for. Then the graph covers
/// what is there, instead of squeezing it into a corner.
fn fitting(wanted: u64, have: u64) -> u64 {
    const MINUTES: [u64; 9] = [1, 2, 3, 5, 10, 15, 20, 30, 45];
    MINUTES.into_iter().map(|m| 60_000 * m).find(|&s| s >= have).unwrap_or(HOUR).min(wanted)
}

pub const HEIGHT: f32 = 452.0;
/// Space for the numbers of the scale, and between two lanes
const SCALE: f32 = 48.0;
const LANE_GAP: f32 = 6.0;
/// Width of one point of the line over a longer time
const CALM: f32 = 7.0;

/// The large graph at the end of the page.
pub fn card(app: &mut App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    ui.card(r);
    let mut b = r.pad(18.0, 14.0);
    let mut head = b.top(34.0);
    let spans = [t!("1 dakika", "1 minute"), t!("10 dakika", "10 minutes"), t!("1 saat", "1 hour")];
    if let Some(n) = ui.segment(head.take_right(290.0), "past span", &spans, Some(app.system.shown.span)) {
        app.system.shown.span = n;
    }
    let title = t!("Geçmiş", "History");
    let w = ui.c.measure(title, Font::Title) + 14.0;
    ui.text(rect(head.x, head.y, w, 30.0), title, Font::Title, p.text);
    let label = t!("Arkada da kaydet", "Record in background");
    let place = rect(head.x + w, head.y + 2.0, ui.c.measure(label, Font::Strong) + 24.0, 26.0);
    if place.right() < head.right() - 10.0 && ui.chip(place, id("past background", 0), label, app.cfg.history) {
        app.cfg.history ^= true;
        app.act(Action::Save);
    }
    b.gap(10.0);
    let mut row = b.top(34.0);
    let names = [t!("Hepsi", "All"), part_name(CPU), part_name(GPU), part_name(RAM), part_name(SSD)];
    let one = app.system.shown.part.checked_sub(1);
    let w = (row.w * 0.6).min(500.0);
    if let Some(n) = ui.segment(row.left(w), "past part", &names, Some(app.system.shown.part)) {
        app.system.shown.part = n;
    }
    if one.is_none() {
        let w = (row.w - 14.0).min(330.0);
        let at = app.system.shown.value;
        if let Some(n) = ui.segment(row.take_right(w), "past value", &VALUES.map(value_name), Some(at)) {
            app.system.shown.value = n;
        }
    }
    b.gap(12.0);

    let v = &app.system;
    let shown = &v.shown;
    let parts: &[usize] = &[CPU, GPU, RAM, SSD];
    let has = |what: Value, part: usize| v.log.moments.iter().any(|m| m.get(what, part).is_some());
    // What is drawn, and in which colour
    let lines: Vec<(Value, usize, u32, &str)> = match one {
        None => {
            let what = VALUES[shown.value];
            let all = parts.iter().filter(|&&q| what != Value::Watt || q < RAM);
            all.map(|&q| (what, q, inks(q, p.dark).0, part_name(q))).collect()
        }
        Some(q) => {
            let ink = [inks(q, p.dark).0, p.warn, p.text];
            VALUES
                .iter()
                .zip(ink)
                .filter(|(v, _)| **v == Value::Busy || has(**v, q))
                .map(|(&v, i)| (v, q, i, value_name(v)))
                .collect()
        }
    };
    let to = v.log.last().map_or(app.now, |m| m.at);
    let have = v.log.moments.front().map_or(0, |m| to.saturating_sub(m.at));
    let span = fitting(SPANS[shown.span], have);
    let to = to as f64;
    let from = to - span as f64;
    let now = v.log.last();
    let times = b.take_bottom(20.0);
    let ink_line = |i: usize| lerp(p.card, p.border, if i == 0 { 1.0 } else { 0.65 });
    // Everything together shares one scale. The values of one part have a lane each,
    // so that their lines never cross.
    let lanes = if one.is_some() { lines.len() } else { 1 };
    let h = (b.h - LANE_GAP * (lanes - 1) as f32) / lanes as f32;
    let mut whole = Rect::default();
    let mut marks: Vec<(Frame, Value, usize, u32)> = Vec::new();
    for lane in 0..lanes {
        let mut c = b.top(h);
        b.gap(LANE_GAP);
        let group = if one.is_some() { &lines[lane..=lane] } else { &lines[..] };
        let mut head = c.top(22.0);
        head.left(SCALE);
        if let (&[(what, part, _, _)], true) = (group, one.is_some())
            && let Some(last) = now.and_then(|m| m.get(what, part))
        {
            let most = text(what, v.log.highest(what, &[part], from));
            let say = fill(t!("şimdi {0}  ·  en çok {1}", "now {0}  ·  highest {1}"), &[&text(what, last), &most]);
            let w = ui.c.measure(&say, Font::Small) + 4.0;
            ui.right(head.take_right(w), &say, Font::Small, p.dim);
        }
        for &(_, _, ink, name) in group {
            let w = ui.c.measure(name, Font::Small);
            let c = head.left(w + 34.0);
            ui.c.round(rect(c.x, c.y + 8.0, 12.0, 4.0), 2.0, ink);
            ui.text(rect(c.x + 18.0, c.y, w + 4.0, 20.0), name, Font::Small, p.text);
        }
        let what = group.first().map_or(Value::Busy, |l| l.0);
        let top = if what == Value::Watt {
            let of: Vec<usize> = group.iter().map(|l| l.1).collect();
            round_up(v.log.highest(what, &of, from))
        } else {
            100.0
        };
        let area = rect(c.x + SCALE, c.y + 6.0, c.w - SCALE - 8.0, c.h - 14.0);
        let parts = if one.is_some() { 2 } else { 4 };
        for i in 0..=parts {
            let y = area.bottom() - area.h * i as f32 / parts as f32;
            ui.c.fill(rect(area.x, y, area.w, 1.0 / ui.c.scale), ink_line(i));
            let label = text(what, top * i as f32 / parts as f32);
            ui.right(rect(c.x, y - 9.0, SCALE - 8.0, 18.0), &label, Font::Small, p.dim);
        }
        ui.c.set_clip(Some(area.inset(-1.0).overlap(v.view)));
        // Over a longer time the line follows the mean of some seconds. What was
        // measured shows through behind it, if it is alone.
        let step = if span <= SPANS[0] { 1.0 } else { CALM };
        let frame = Frame { area, from, to, top, step };
        for &(what, part, ink, _) in group {
            if step > 1.0 && one.is_some() {
                let all = Frame { step: 1.0, ..frame };
                all.draw(ui, &v.log, (what, part), (lerp(p.card, ink, 0.30), 1.0, 0.0));
            }
            let under = if one.is_some() { if p.dark { 0.20 } else { 0.15 } } else { 0.0 };
            frame.draw(ui, &v.log, (what, part), (ink, 2.0, under));
            marks.push((frame, what, part, ink));
        }
        ui.c.set_clip(Some(v.view));
        whole = if lane == 0 { area } else { rect(area.x, whole.y, area.w, area.bottom() - whole.y) };
    }
    for i in 0..=4u64 {
        let x = whole.x + whole.w * i as f32 / 4.0;
        let label = ago(span * (4 - i) / 4);
        match i {
            0 => ui.text(rect(x, times.y, 100.0, 20.0), &label, Font::Small, p.dim),
            4 => ui.right(rect(x - 100.0, times.y, 100.0, 20.0), &label, Font::Small, p.dim),
            _ => ui.center(rect(x - 50.0, times.y, 100.0, 20.0), &label, Font::Small, p.dim),
        }
    }
    if v.log.moments.is_empty() {
        ui.center(whole, t!("Ölçüm başlıyor…", "Starting to measure…"), Font::Body, p.dim);
    }
    let mouse = Frame { area: whole, from, to, top: 100.0, step: 1.0 };
    if let Some((m, x)) = mouse.under(&v.log, v.mouse).filter(|_| v.live == Some(LARGE)) {
        ui.c.fill(rect(x - 0.5 / ui.c.scale, whole.y, 1.0 / ui.c.scale, whole.h), p.faint);
        for (frame, what, part, ink) in &marks {
            // On the line that is seen: the mean, or what was measured
            let at = m.get(*what, *part).and_then(|_| frame.height(&v.log, (*what, *part), x));
            frame.mark(ui, x, at.map(|v| (v, *ink)).as_slice());
        }
        bubble(ui, whole, x, m, app.now, one);
    }
    app.system.shown.area = whole;
}

/// Number of the large graph among those that follow the mouse
pub const LARGE: usize = 4;

/// All values of one moment, next to it.
fn bubble(ui: &mut Ui, area: Rect, x: f32, m: &Moment, now: u64, one: Option<usize>) {
    let p = ui.p;
    let parts: Vec<usize> = one.map_or(vec![CPU, GPU, RAM, SSD], |q| vec![q]);
    let rows = if one.is_some() { 3 } else { parts.len() };
    let (w, h) = (if one.is_some() { 190.0 } else { 268.0 }, 38.0 + 22.0 * rows as f32);
    let left = if x + 14.0 + w > area.right() { x - 14.0 - w } else { x + 14.0 };
    let r = rect(left.max(area.x), area.y + (area.h - h).max(0.0) * 0.35, w, h);
    ui.c.card(r, 8.0, p.raised, p.faint);
    let mut b = r.pad(12.0, 8.0);
    let head = b.top(22.0);
    ui.text(head, &win::clock_at(m.at), Font::Strong, p.text);
    ui.right(head, &ago(now.saturating_sub(m.at)), Font::Small, p.dim);
    let value = |what, part| m.get(what, part).map_or("–".into(), |v| text(what, v));
    if let Some(part) = one {
        for what in VALUES {
            let row = b.top(22.0);
            ui.text(row, value_name(what), Font::Body, p.dim);
            ui.right(row, &value(what, part), Font::Strong, p.text);
        }
        return;
    }
    for part in parts {
        let mut row = b.top(22.0);
        let ink = inks(part, p.dark).0;
        ui.c.round(rect(row.x, row.y + 7.0, 8.0, 8.0), 4.0, ink);
        row.left(14.0);
        for what in [Value::Watt, Value::Temp, Value::Busy] {
            let cell = row.take_right(50.0);
            if what != Value::Watt || part < RAM {
                ui.right(cell, &value(what, part), Font::Strong, p.text);
            }
        }
        ui.text(row, part_name(part), Font::Body, p.dim);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(times: impl IntoIterator<Item = u64>, every: u64) -> Log {
        let mut l = Log::default();
        for at in times {
            l.push(Moment::new(at, [Some(at as f32 / 1000.0 % 100.0); 4], [None; 4], [None; 4]), every);
        }
        l
    }

    fn frame(from: u64, to: u64, w: f32) -> Frame {
        Frame { area: rect(10.0, 20.0, w, 100.0), from: from as f64, to: to as f64, top: 100.0, step: 1.0 }
    }

    #[test]
    fn a_short_history_fills_the_graph() {
        assert_eq!(fitting(60_000, 5_000), 60_000);
        assert_eq!(fitting(600_000, 150_000), 180_000);
        assert_eq!((fitting(HOUR, 61_000), fitting(HOUR, 3_500_000)), (120_000, HOUR));
        assert_eq!(fitting(600_000, 3_000_000), 600_000);
    }

    #[test]
    fn keeps_one_hour() {
        let l = log((0..5000).map(|i| i * 1000), 1000);
        assert_eq!((l.moments.len(), l.moments[0].at), (3601, 1_399_000));
        assert!(size_of::<Moment>() <= 64);
    }

    #[test]
    fn lines_stop_where_nothing_was_measured() {
        // Ten seconds, half a minute without the window, ten more
        let mut l = log((0..10).chain(40..50).map(|i| i * 1000), 1000);
        let f = frame(0, 60_000, 600.0);
        let lines = f.lines(&l, Value::Busy, CPU);
        assert_eq!(lines.iter().map(Vec::len).collect::<Vec<_>>(), [10, 10]);
        assert_eq!(lines[1][0], (410.0, 80.0));
        assert_eq!(f.lines(&l, Value::Temp, CPU), Vec::<Vec<_>>::new());
        // The mouse finds what was measured, and nothing in between.
        let at = |x: f32| f.under(&l, (x, 60.0)).map(|(m, _)| m.at);
        assert_eq!([at(50.0), at(250.0), at(418.0), at(9.0)], [Some(4000), None, Some(41_000), None]);
        l.forget(CPU);
        assert!(f.lines(&l, Value::Busy, CPU).is_empty() && !f.lines(&l, Value::Busy, GPU).is_empty());
        assert_eq!(log([5000], 1000).before_last().map(|m| m.at), None);
    }

    #[test]
    fn many_measurements_share_a_column() {
        let l = log((0..3600).map(|i| i * 1000), 1000);
        let lines = frame(0, 3_600_000, 300.0).lines(&l, Value::Busy, CPU);
        assert_eq!((lines.len(), lines[0].len()), (1, 300));
        assert!(lines[0].is_sorted_by(|a, b| a.0 < b.0));
        // A calmer line has fewer points, and the mark of the mouse sits on it.
        let calm = Frame { step: 6.0, ..frame(0, 3_600_000, 300.0) };
        let lines = calm.lines(&l, Value::Busy, CPU);
        assert!((50..=52).contains(&lines[0].len()), "{}", lines[0].len());
        let (x, y) = lines[0][20];
        let v = calm.height(&l, (Value::Busy, CPU), x).unwrap();
        assert!((v - (120.0 - y)).abs() < 0.01);
        assert_eq!(calm.height(&l, (Value::Watt, CPU), x), None);
        // A slower pace in the background is no gap.
        let l = log((0..20).map(|i| i * 5000).chain((96..110).map(|i| i * 1000)), 5000);
        assert_eq!(frame(0, 110_000, 300.0).lines(&l, Value::Busy, CPU).len(), 1);
    }

    #[test]
    fn times_and_scales() {
        let short = |ms| ago(ms);
        if crate::lang::now() == crate::lang::Lang::Turkish {
            assert_eq!([short(200), short(12_400), short(60_000)], ["şimdi", "12 sn önce", "1 dk önce"]);
        } else if crate::lang::now() == crate::lang::Lang::English {
            assert_eq!([short(200), short(250_000)], ["now", "4 min 10 s ago"]);
        }
        assert_eq!([0.0, 20.1, 251.0, 5000.0].map(round_up), [20.0, 40.0, 280.0, 1200.0]);
    }
}
