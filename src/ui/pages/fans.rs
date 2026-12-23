//! Fan page: the profiles, the list of headers and the curve editor.

use std::time::Instant;

use super::super::gfx::{Align, Font, Rect, lerp, rect};
use super::super::kit::{Key, Look, Ui, icon, id};
use super::super::{Action, App};
use super::home::{percent, preset_name};
use super::profiles::{self, Ask, Naming};
use super::{hardware_gate, header};
use crate::hw::board::FANS;
use crate::hw::curve::{Curve, FanCfg, MAX_HYST, POINTS, Preset, Role, STOP_MAX, STOP_MIN, to_percent};
use crate::hw::fan::Sample;
use crate::lang::{self, pick};
use crate::service::Service;
use crate::t;
use crate::worker::{BOOST_SECS, Cmd, State};

pub struct View {
    pub selected: usize,
    /// Changes that are not applied yet
    pub draft: [Option<FanCfg>; FANS],
    /// Distance between mouse and point while a point is dragged
    grab: (f32, f32),
    pub naming: Option<Naming>,
    pub ask: Option<Ask>,
    /// Since when a fan has had no power, ms; 0 while it has
    idle: [u64; FANS],
}

impl Default for View {
    fn default() -> Self {
        // No header is selected; the first spinning fan will be.
        View { selected: usize::MAX, draft: [None; FANS], grab: (0.0, 0.0), naming: None, ask: None, idle: [0; FANS] }
    }
}

/// A fan without power needs this long to reach its lowest speed.
const SLOWED_MS: u64 = 40_000;

impl View {
    /// Notes with every measurement which fans have no power.
    pub fn watch(&mut self, hw: &State, now: u64) {
        let Some(s) = hw.sample else { return };
        for (ch, since) in self.idle.iter_mut().enumerate() {
            let off = hw.boost.is_none_or(|b| b.0 != ch)
                && hw.fans[ch].zip(source_temp(hw, ch, None, &s)).is_some_and(|(f, t)| {
                    // While it cools down the chip keeps the power a little longer.
                    s.pwm[ch].map_or(f.power(f32::from(t) + f32::from(f.hyst)) == 0, |p| p == 0)
                });
            *since = match (off, *since) {
                (false, _) => 0,
                (true, 0) => now.max(1),
                (true, before) => before,
            };
        }
    }

    #[cfg(test)]
    pub fn begin_naming(&mut self, name: &str) {
        self.naming = Some(Naming::new(name));
    }

    /// Without power this fan still turns, at its lowest speed.
    fn never_stops(&self, hw: &State, ch: usize, now: u64) -> bool {
        let since = self.idle[ch];
        since != 0 && now.saturating_sub(since) >= SLOWED_MS && hw.sample.is_some_and(|s| s.rpm[ch] > 0)
    }
}

/// Power of a fan right now. The main chip does not tell; the curve does.
pub fn duty(hw: &State, ch: usize) -> Option<u8> {
    let s = hw.sample?;
    if hw.boost.is_some_and(|b| b.0 == ch) {
        return Some(255);
    }
    s.pwm[ch].or_else(|| Some(hw.fans[ch]?.power(source_temp(hw, ch, None, &s)?.into())))
}

/// Stands still because it is cool.
fn resting(hw: &State, ch: usize) -> bool {
    let (Some(s), Some(f)) = (hw.sample, hw.fans[ch]) else { return false };
    let cool = f.stop.zip(source_temp(hw, ch, None, &s)).is_some_and(|(limit, t)| t < limit.into());
    cool && s.rpm[ch] == 0
}

/// The temperature a header follows, or another input.
fn source_temp(hw: &State, ch: usize, input: Option<u8>, s: &Sample) -> Option<i16> {
    let input = input.or(hw.fans[ch].map(|f| f.source))?;
    let &(_, i) = hw.sources[ch].iter().find(|x| x.0 == input)?;
    s.temps[i]
}

pub fn draw(app: &mut App, ui: &mut Ui, r: Rect) {
    let title = t!("Fanlar", "Fans");
    let sub = t!(
        "Eğriler çipin kendisinde çalışır; program kapalıyken de geçerlidir.",
        "Curves run inside the chip and keep working when the program is closed."
    );
    let mut line = rect(r.x, r.y, r.w, 34.0);
    line.left(ui.c.measure(title, Font::Heading) + 16.0);
    let mut r = header(ui, r, title, sub);
    if hardware_gate(app, ui, &mut r) {
        return;
    }
    profiles::bar(app, ui, line);
    profiles::question(app, ui, &mut r);
    if app.gcc == Service::Running {
        let text = t!(
            "GIGABYTE Control Center'ın fan hizmeti çalışıyor ve kendi ayarını geri yazabilir. Fanları buradan yöneteceksen kapat; Ayarlar'dan geri açabilirsin.",
            "GIGABYTE Control Center's fan service is running and may write its own settings back. Turn it off to control the fans here; you can turn it on again in Settings."
        );
        let label =
            if app.gcc_busy { t!("Kapatılıyor…", "Turning off…") } else { t!("Hizmeti kapat", "Turn it off") };
        let w = ui.button_width("", label);
        let line = r.top(ui.note_height(r.w, text, w + 14.0));
        ui.note(line, icon::WARN, text, true, w + 14.0);
        let button = rect(line.right() - w - 12.0, line.y + (line.h - 32.0) / 2.0, w, 32.0);
        ui.enabled = !app.gcc_busy;
        if ui.button(button, id("service", 0), "", label, Look::Normal) {
            app.act(Action::GccService(false));
        }
        ui.enabled = true;
        r.gap(12.0);
    }
    if app.hw.missing > 0 {
        let text = if lang::is_turkish() {
            format!("Bu kartın {} fan başlığına ulaşılamıyor. BIOS'u güncellemek çözebilir.", app.hw.missing)
        } else {
            format!("{} fan headers of this board cannot be reached. A BIOS update may help.", app.hw.missing)
        };
        let line = r.top(ui.note_height(r.w, &text, 0.0));
        ui.note(line, icon::INFO, &text, false, 0.0);
        r.gap(12.0);
    }
    if app.hw.labels.is_some_and(|l| !l.known) {
        let text = t!(
            "Bu kart listede yok; fan ve sıcaklık adları tahmindir. Hangi fanın hangisi olduğunu \"Fanı bul\" ile öğren.",
            "This board is not in the list, so fan and temperature names are guesses. Use \"Find this fan\" to tell them apart."
        );
        let line = r.top(ui.note_height(r.w, text, 0.0));
        ui.note(line, icon::INFO, text, false, 0.0);
        r.gap(12.0);
    }
    let Some(sample) = app.hw.sample else { return };
    if !app.hw.channels.contains(&app.fans.selected) {
        let first = app.hw.channels.iter().copied().find(|&c| sample.rpm[c] > 0);
        app.fans.selected = first.or(app.hw.channels.first().copied()).unwrap_or(0);
    }
    let list = r.left(236.0);
    r.left(14.0);
    fan_list(app, ui, list, &sample);
    editor(app, ui, r, &sample);
}

fn fan_list(app: &mut App, ui: &mut Ui, r: Rect, sample: &Sample) {
    let p = ui.p;
    let Some(labels) = app.hw.labels else { return };
    ui.card(r);
    let b = r.inset(8.0);
    let mut order = app.hw.channels.clone();
    order.sort_by_key(|&c| (sample.rpm[c] == 0, c));
    let h = (b.h / order.len().max(1) as f32).min(56.0);
    ui.scroll(id("fan list", 0), b, h.max(44.0) * order.len() as f32, |ui, mut b| {
        for ch in order {
            let row = b.top(h.max(44.0)).pad(0.0, 2.0);
            let s = ui.sense(id("fan", ch), row);
            let on = app.fans.selected == ch;
            if on || s.over {
                ui.c.round(row, 7.0, if on { p.soft } else { p.raised });
            }
            ui.ring(row, 7.0, s);
            let live = sample.rpm[ch] > 0;
            let name = labels.fans[ch].map_or("Fan", |f| pick(f.0));
            let ink = if on {
                p.accent
            } else if live {
                p.text
            } else {
                p.dim
            };
            let text = rect(row.x + 12.0, row.y, row.w - 24.0, row.h);
            ui.text(rect(text.x, text.y, text.w - 52.0, text.h), name, if on { Font::Strong } else { Font::Body }, ink);
            let rpm = if live { sample.rpm[ch].to_string() } else { "–".into() };
            ui.right(text, &rpm, Font::Strong, if live { p.text } else { p.faint });
            if app.fans.draft[ch].is_some() {
                ui.c.disc(row.x + 5.0, row.y + row.h / 2.0, 3.0, p.warn);
            }
            if s.clicked {
                app.fans.selected = ch;
            }
        }
    });
}

fn editor(app: &mut App, ui: &mut Ui, r: Rect, sample: &Sample) {
    let p = ui.p;
    let ch = app.fans.selected;
    ui.card(r);
    let mut b = r.pad(18.0, 14.0);
    let (Some(labels), Some(applied)) = (app.hw.labels, app.hw.fans.get(ch).copied().flatten()) else {
        ui.text(b.top(30.0), t!("Bu başlık okunamadı.", "This header could not be read."), Font::Body, p.dim);
        return;
    };
    let Some((name, default_role)) = labels.fans[ch] else { return };
    let role = app.cfg.role(ch, default_role);
    let mut cfg = app.fans.draft[ch].unwrap_or(applied);
    let boosting = app.hw.boost;

    // Name, speed and, where a pump can be connected, what it is
    let mut head = b.top(32.0);
    if default_role == Role::Pump {
        let w = 176.0;
        let pump = role == Role::Pump;
        let labels = [t!("Pompa", "Pump"), "Fan"];
        if let Some(n) = ui.segment(head.take_right(w), "role", &labels, Some(usize::from(!pump))) {
            app.cfg.fans[ch].pump = Some(n == 0);
            app.act(Action::Save);
            if n == 0 {
                cfg.curve.sanitize(Role::Pump.floor());
            }
        }
        head.take_right(12.0);
    }
    let title_w = ui.c.measure(pick(name), Font::Title) + 10.0;
    ui.text(head.left(title_w), pick(name), Font::Title, p.text);
    let slowest = app.fans.never_stops(&app.hw, ch, app.now);
    let live = match (sample.rpm[ch], duty(&app.hw, ch)) {
        (0, _) if resting(&app.hw, ch) => t!("soğuk, duruyor", "cool, stopped").to_string(),
        (0, _) => t!("dönmüyor", "not spinning").to_string(),
        (rpm, Some(d)) => format!("{rpm} {}  ·  {}", t!("d/dk", "RPM"), percent(to_percent(d))),
        (rpm, None) => format!("{rpm} {}", t!("d/dk", "RPM")),
    };
    ui.text(head, &live, Font::Body, p.dim);
    b.gap(10.0);

    // Ready-made curves
    let presets = Preset::ALL.map(preset_name);
    let now = Preset::ALL.iter().position(|&x| Curve::preset(x, role) == cfg.curve);
    if let Some(n) = ui.segment(b.top(36.0), "preset", &presets, now) {
        cfg.curve = Curve::preset(Preset::ALL[n], role);
        if Preset::ALL[n] == Preset::Full {
            cfg.stop = None;
        }
    }
    b.gap(12.0);

    // From the bottom up: buttons, options; the graph gets the rest.
    let buttons = rect(b.x, b.bottom() - 36.0, b.w, 36.0);
    let can_stop = role == Role::Case;
    if !can_stop {
        cfg.stop = None;
    }
    let stop_h = if can_stop { 46.0 } else { 0.0 };
    let stop = rect(b.x, buttons.y - 10.0 - stop_h, b.w, stop_h);
    let options = rect(b.x, stop.y - 4.0 - 58.0, b.w, 58.0);
    let graph = rect(b.x, b.y, b.w, options.y - 12.0 - b.y);
    curve_editor(app, ui, graph, &mut cfg, &applied, role, sample);
    settings(app, ui, options, ch, &mut cfg, sample);
    if can_stop {
        // The answer only fits the setting in force.
        let slowest = (slowest && applied.stop.is_some() && cfg == applied).then_some(sample.rpm[ch]);
        stop_row(ui, stop, &mut cfg, slowest);
    }

    app.fans.draft[ch] = (cfg != applied).then_some(cfg);
    let changed = app.fans.draft[ch].is_some();

    let mut line = buttons;
    ui.enabled = changed && boosting.is_none();
    let label = t!("Uygula", "Apply");
    let w = ui.button_width(icon::CHECK, label);
    if ui.button(line.left(w), id("apply", 0), icon::CHECK, label, Look::Primary) {
        let cfg = role.secure(cfg);
        app.cfg.fans[ch].cfg = Some(cfg);
        app.fans.draft[ch] = None;
        app.act(Action::Hw(Cmd::Fan(ch, cfg)));
        app.act(Action::Save);
    }
    line.left(8.0);
    let label = t!("Vazgeç", "Discard");
    let w = ui.button_width("", label);
    if changed && ui.button(line.left(w), id("cancel", 0), "", label, Look::Quiet) {
        app.fans.draft[ch] = None;
    }

    let left = boosting.filter(|b| b.0 == ch).map(|b| b.1.saturating_duration_since(Instant::now()).as_secs() + 1);
    let label = match left {
        Some(s) => format!("{} {}", t!("Durdur", "Stop"), s.min(BOOST_SECS)),
        None => t!("Fanı bul", "Find this fan").into(),
    };
    ui.enabled = boosting.is_none() || left.is_some();
    let w = ui.button_width(icon::FIND, &label);
    if ui.button(line.take_right(w), id("find", 0), icon::FIND, &label, Look::Normal) {
        if left.is_some() {
            app.act(Action::Hw(Cmd::EndBoost));
        } else {
            app.act(Action::Hw(Cmd::Boost(ch)));
            app.say(
                t!(
                    "Bu fan 15 saniye boyunca hızlanacak. Sesinden ya da artan devrinden bulabilirsin.",
                    "This fan speeds up for 15 seconds. Find it by its sound or its rising RPM."
                ),
                false,
            );
        }
    }
    line.take_right(8.0);
    let original = app.cfg.fans[ch].original.clone();
    ui.enabled = boosting.is_none() && original.is_some() && app.cfg.fans[ch].cfg.is_some();
    let label = t!("İlk ayara dön", "Restore original");
    let w = ui.button_width(icon::UNDO, label);
    if ui.button(line.take_right(w), id("original", 0), icon::UNDO, label, Look::Normal)
        && let Some(raw) = original
    {
        app.cfg.fans[ch].cfg = None;
        app.fans.draft[ch] = None;
        app.act(Action::Hw(Cmd::Restore(ch, raw)));
        app.act(Action::Save);
    }
    ui.enabled = true;
}

fn settings(app: &App, ui: &mut Ui, mut r: Rect, ch: usize, cfg: &mut FanCfg, sample: &Sample) {
    let p = ui.p;
    let Some(labels) = app.hw.labels else { return };
    let mut a = r.left((r.w - 24.0) / 2.0);
    r.left(24.0);
    ui.text(a.top(22.0), t!("İzlenen sıcaklık", "Temperature source"), Font::Small, p.dim);
    // Inputs without a reading cannot be chosen; the current one always stays.
    let list: Vec<(u8, String)> = app.hw.sources[ch]
        .iter()
        .filter(|&&(input, i)| input == cfg.source || sample.temps[i].is_some())
        .map(|&(input, i)| {
            let name = labels.temps[i].map_or("?", pick);
            let value = sample.temps[i].map_or("–".into(), |t| format!("{t} °C"));
            (input, format!("{name}  ({value})"))
        })
        .collect();
    let names: Vec<String> = list.iter().map(|x| x.1.clone()).collect();
    let at = list.iter().position(|x| x.0 == cfg.source).unwrap_or(0);
    if let Some(n) = ui.dropdown(a.top(34.0), id("source", 0), &names, at) {
        cfg.source = list[n].0;
    }
    let mut head = r.top(22.0);
    let value = format!("{} °C", cfg.hyst);
    ui.right(head.take_right(50.0), &value, Font::Strong, p.text);
    ui.text(head, t!("Kaç derece düşünce yavaşlasın", "Slow down after a drop of"), Font::Small, p.dim);
    if let Some(v) = ui.slider(r.top(34.0), id("latency", 0), cfg.hyst.into(), 0, MAX_HYST.into()) {
        cfg.hyst = v as u8;
    }
}

/// Takes the power from the fan while it is cool. `slowest` is the speed of a
/// fan that turned out not to stop.
fn stop_row(ui: &mut Ui, mut r: Rect, cfg: &mut FanCfg, slowest: Option<u16>) {
    let p = ui.p;
    let switch = r.left(40.0);
    if ui.toggle(rect(switch.x, r.y + (r.h - 36.0) / 2.0, 40.0, 36.0), id("stop", 0), cfg.stop.is_some()) {
        cfg.stop = if cfg.stop.is_some() { None } else { Some(STOP_USUAL) };
    }
    r.left(12.0);
    let name = t!("Soğukken fanı durdur", "Stop the fan while it is cool");
    let (hint, ink) = match slowest {
        Some(rpm) if lang::is_turkish() => (format!("Bu fan durmuyor, en düşük hızı {rpm} d/dk."), p.warn),
        Some(rpm) => (format!("This fan does not stop, its lowest speed is {rpm} RPM."), p.warn),
        None => {
            let hint = t!("Duramayan fan en düşük hızında döner.", "A fan that cannot stop keeps its lowest speed.");
            (hint.to_string(), p.dim)
        }
    };
    let w = ui.c.measure(name, Font::Body).max(ui.c.measure(&hint, Font::Small)) + 20.0;
    let text = r.left(w.min(r.w - 180.0));
    let mid = r.y + r.h / 2.0;
    ui.text(rect(text.x, mid - 20.0, text.w, 20.0), name, Font::Body, p.text);
    ui.text(rect(text.x, mid, text.w, 18.0), &hint, Font::Small, ink);
    let Some(limit) = cfg.stop else { return };
    let value = format!("< {limit} °C");
    ui.right(r.take_right(56.0), &value, Font::Strong, p.text);
    r.take_right(8.0);
    let bar = rect(r.x, r.y + (r.h - 34.0) / 2.0, r.w, 34.0);
    if let Some(v) = ui.slider(bar, id("stop limit", 0), limit.into(), STOP_MIN.into(), STOP_MAX.into()) {
        cfg.stop = Some(v as u8);
    }
}

const STOP_USUAL: u8 = 45;
const T0: f32 = 15.0;
const T1: f32 = 100.0;

fn curve_editor(app: &mut App, ui: &mut Ui, r: Rect, cfg: &mut FanCfg, applied: &FanCfg, role: Role, sample: &Sample) {
    let p = ui.p;
    let g = rect(r.x + 40.0, r.y + 8.0, r.w - 50.0, r.h - 32.0);
    let x_of = |t: f32| g.x + g.w * ((t - T0) / (T1 - T0)).clamp(0.0, 1.0);
    let y_of = |pwm: f32| g.y + g.h * (1.0 - pwm / 255.0);
    let floor = role.floor();

    // Grid
    for i in 0..=5 {
        let y = g.y + g.h * i as f32 / 5.0;
        ui.c.fill(rect(g.x, y - 0.5, g.w, 1.0), p.border);
        ui.right(rect(r.x, y - 9.0, 34.0, 18.0), &percent(100 - 20 * i), Font::Small, p.dim);
    }
    for t in (20..=100).step_by(10) {
        let x = x_of(t as f32);
        ui.c.fill(rect(x - 0.5, g.y, 1.0, g.h), p.border);
        if t % 20 == 0 {
            ui.center(rect(x - 24.0, g.bottom() + 5.0, 48.0, 18.0), &format!("{t}°"), Font::Small, p.dim);
        }
    }
    if floor > 0 {
        let y = y_of(floor.into());
        ui.c.round_with(rect(g.x, y, g.w, g.bottom() - y), 0.0, 0.10, |_, _| p.bad);
        let why = match role {
            Role::Pump => t!("pompa için en düşük güç", "lowest power for a pump"),
            Role::Board => t!("kart fanı için en düşük güç", "lowest power for a board fan"),
            _ => t!("işlemci için en düşük güç", "lowest power for the CPU"),
        };
        let label = format!("{} – {why}", percent(to_percent(floor)));
        ui.right(rect(g.x, y + 3.0, g.w - 8.0, 18.0), &label, Font::Small, p.dim);
    }

    // From the last point to the first, so that the one on top gets the mouse.
    let mut hot = None;
    for i in (0..POINTS).rev() {
        let pt = cfg.curve.0[i];
        let (x, y) = (x_of(pt.t.into()), y_of(pt.pwm.into()));
        let s = ui.sense(id("point", i), rect(x - 12.0, y - 12.0, 24.0, 24.0));
        if s.pressed {
            app.fans.grab = (ui.i.x - x, ui.i.y - y);
        }
        if s.held && !s.pressed {
            let (mx, my) = (ui.i.x - app.fans.grab.0, ui.i.y - app.fans.grab.1);
            let t = T0 + (mx - g.x) / g.w * (T1 - T0);
            let pwm = (1.0 - (my - g.y) / g.h) * 255.0;
            // Whole percents: what is shown is what the chip gets.
            let pct = (pwm / 2.55).round().clamp(0.0, 100.0);
            cfg.curve.move_point(i, t.round() as i32, (pct * 2.55).round() as i32, floor);
        }
        let (mut dt, mut dp) = (0, 0);
        match ui.arrow(s) {
            Some(Key::Left) => dt = -1,
            Some(Key::Right) => dt = 1,
            Some(Key::Down) => dp = -1,
            Some(Key::Up) => dp = 1,
            _ => {}
        }
        if (dt, dp) != (0, 0) {
            let pct = i32::from(to_percent(pt.pwm)) + dp;
            let pwm = if dp == 0 { pt.pwm.into() } else { (pct as f32 * 2.55).round() as i32 };
            cfg.curve.move_point(i, i32::from(pt.t) + dt, pwm, floor);
        }
        if s.over || s.held || s.focus {
            hot = Some((i, s));
        }
    }

    let path = |c: &Curve| {
        let mut v = vec![(g.x, y_of(c.0[0].pwm.into()))];
        v.extend(c.0.iter().map(|q| (x_of(q.t.into()), y_of(q.pwm.into()))));
        v.push((g.right(), y_of(255.0)));
        v
    };
    if cfg.curve != applied.curve {
        ui.c.polyline(&path(&applied.curve), 1.5, lerp(p.card, p.dim, 0.5));
    }
    let line = path(&cfg.curve);
    ui.c.area(&line, g.bottom(), p.accent, 0.22);
    ui.c.polyline(&line, 2.5, p.accent);
    if let Some(limit) = cfg.stop {
        // Left of the limit the curve does not matter.
        let x = x_of(limit.into());
        ui.c.round_with(rect(g.x, g.y, x - g.x, g.h), 0.0, 0.62, |_, _| p.card);
        ui.c.fill(rect(x - 0.5, g.y, 1.0, g.h), p.dim);
        ui.center(rect(g.x, g.y + 6.0, x - g.x, 18.0), t!("güç yok", "no power"), Font::Small, p.dim);
    }

    // The temperature right now
    if let Some(t) = source_temp(&app.hw, app.fans.selected, Some(cfg.source), sample) {
        let pwm = cfg.power(t.into());
        let (x, y) = (x_of(t.into()), y_of(pwm.into()));
        let mut dash = g.y;
        while dash < g.bottom() {
            ui.c.fill(rect(x - 0.5, dash, 1.0, 4.0f32.min(g.bottom() - dash)), p.blue);
            dash += 8.0;
        }
        ui.c.disc(x, y, 5.0, p.blue);
        if hot.is_none() {
            let label = format!("{t} °C → {}", percent(to_percent(pwm)));
            tag(ui, g, x, y, &label, p.blue);
        }
    }
    for (i, q) in cfg.curve.0.iter().enumerate() {
        let on = hot.is_some_and(|h| h.0 == i);
        let (x, y) = (x_of(q.t.into()), y_of(q.pwm.into()));
        ui.c.disc(x, y, if on { 8.0 } else { 6.0 }, p.accent);
        ui.c.disc(x, y, if on { 4.0 } else { 3.5 }, p.card);
    }
    if let Some((i, s)) = hot {
        let q = cfg.curve.0[i];
        let (x, y) = (x_of(q.t.into()), y_of(q.pwm.into()));
        ui.ring(rect(x - 8.0, y - 8.0, 16.0, 16.0), 8.0, s);
        tag(ui, g, x, y, &format!("{} °C → {}", q.t, percent(to_percent(q.pwm))), p.accent);
    }
}

/// The value next to a point, always inside the graph.
fn tag(ui: &mut Ui, g: Rect, x: f32, y: f32, label: &str, color: u32) {
    let w = ui.c.measure(label, Font::Small) + 16.0;
    let left = (x - w / 2.0).clamp(g.x, (g.right() - w).max(g.x));
    let top = if y - 36.0 < g.y { y + 14.0 } else { y - 36.0 };
    let b = rect(left, top, w, 22.0);
    ui.c.card(b, 6.0, ui.p.card, lerp(ui.p.border, color, 0.6));
    ui.c.text(b, label, Font::Small, ui.p.text, Align::Center);
}
