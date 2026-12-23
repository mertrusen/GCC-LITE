//! The lighting page.

use super::super::gfx::{Font, Rect, hsv, lerp, rect, to_hsv};
use super::super::kit::{Key, Ui, icon, id};
use super::super::{Action, App};
use super::header;
use crate::config::Config;
use crate::hw::rgb::{Effect, LEVEL_MAX, Light, Zone};
use crate::lang::pick;
use crate::t;

pub struct View {
    /// The chosen zone; `None` for all
    pub zone: Option<usize>,
    pub light: Light,
    /// Hue, saturation and brightness. Kept apart from the colour, because close to
    /// grey the hue cannot be calculated back from it.
    hsv: (f32, f32, f32),
    /// Where the preview is; the animation only draws this part again
    pub strip: Rect,
}

impl View {
    pub fn new(cfg: &Config, zones: &[Zone]) -> View {
        let light = zones.iter().find_map(|z| cfg.lights.get(&z.key())).copied().unwrap_or_default();
        View { zone: None, light, hsv: to_hsv(light.color), strip: Rect::default() }
    }

    fn select(&mut self, zone: Option<usize>, cfg: &Config, zones: &[Zone]) {
        self.zone = zone;
        let key = zone.map(|i| zones[i].key());
        let saved = match key {
            Some(d) => cfg.lights.get(&d),
            None => zones.iter().find_map(|z| cfg.lights.get(&z.key())),
        };
        if let Some(l) = saved {
            self.light = *l;
            self.hsv = to_hsv(l.color);
        }
    }

    /// Does the preview move?
    pub fn animated(&self) -> bool {
        !matches!(self.light.effect, Effect::Off | Effect::Static)
    }
}

pub fn effect_name(e: Effect) -> &'static str {
    match e {
        Effect::Off => t!("Kapalı", "Off"),
        Effect::Static => t!("Sabit", "Static"),
        Effect::Breath => t!("Nefes", "Breathing"),
        Effect::Flash => t!("Yanıp sönme", "Flashing"),
        Effect::DoubleFlash => t!("Çift yanıp sönme", "Double flash"),
        Effect::Cycle => t!("Renk döngüsü", "Color cycle"),
        Effect::Random => t!("Rastgele", "Random"),
        Effect::Wave => t!("Dalga", "Wave"),
    }
}

/// What comes closest to an effect the zone cannot play.
fn for_zone(l: Light, z: &Zone) -> Light {
    if l.effect.fits(z.kind) { l } else { Light { effect: Effect::Cycle, ..l } }
}

pub fn draw(app: &mut App, ui: &mut Ui, r: Rect) {
    let sub = if app.layout.exact || app.layout.zones.is_empty() {
        t!(
            "Efektleri karttaki ışık denetleyicisi oynatır; arka planda program gerekmez.",
            "The controller on the board plays the effects; nothing runs in the background."
        )
    } else {
        t!(
            "Bu kartın ışık düzeni bilinmiyor. Benzer kartların bütün bölgeleri burada; bazıları boş olabilir.",
            "The light layout of this board is unknown. All zones of similar boards are listed; some may be unused."
        )
    };
    let mut r = header(ui, r, t!("Işıklar", "Lighting"), sub);
    if app.layout.missing || app.layout.zones.is_empty() {
        let text = match (app.layout.missing, app.layout.zones.is_empty()) {
            (true, true) => t!(
                "Bu kartın ışıklarını fan çipi yönetiyor; bu program onlara henüz ulaşamıyor.",
                "The fan chip drives the lights of this board; this program cannot reach them yet."
            ),
            (true, false) => t!(
                "Karttaki ışıkları fan çipi yönetiyor; bu program yalnızca aşağıdaki başlıkları ayarlayabilir.",
                "The fan chip drives the lights on the board itself; only the headers below can be set here."
            ),
            _ => t!(
                "Bu bilgisayarda desteklenen bir ışık denetleyicisi bulunamadı.",
                "No supported light controller was found in this computer."
            ),
        };
        let line = r.top(ui.note_height(r.w, text, 0.0));
        ui.note(line, icon::INFO, text, false, 0.0);
        r.gap(14.0);
        if app.layout.zones.is_empty() {
            return;
        }
    }
    let strip = r.top(64.0);
    app.lights.strip = strip;
    r.gap(14.0);
    preview(app, ui, strip);

    let before = app.lights.light;
    let mut touched = false;

    // Zones; those that do not fit go to the next line.
    let mut line = r.top(34.0);
    let zones = app.layout.zones;
    let mut names = vec![t!("Hepsi", "All")];
    names.extend(zones.iter().map(|z| pick(z.name)));
    for (i, name) in names.iter().enumerate() {
        let w = (ui.c.measure(name, Font::Strong) + 32.0).max(56.0);
        if line.w < w {
            r.gap(8.0);
            line = r.top(34.0);
        }
        let on = app.lights.zone == i.checked_sub(1);
        if ui.chip(line.left(w), id("zone", i), name, on) && !on {
            app.lights.select(i.checked_sub(1), &app.cfg, zones);
        }
        line.left(8.0);
    }
    r.gap(14.0);

    let mut left = r.left((r.w - 14.0) * 0.46);
    r.left(14.0);
    effects(app, ui, &mut left, &mut touched);
    colors(app, ui, r, &mut touched);

    if touched || app.lights.light != before {
        let l = app.lights.light;
        for (i, z) in zones.iter().enumerate() {
            if app.lights.zone.is_none_or(|n| n == i) {
                app.cfg.lights.insert(z.key(), for_zone(l, z));
            }
        }
        app.act(Action::Lights);
    }
}

fn effects(app: &mut App, ui: &mut Ui, r: &mut Rect, touched: &mut bool) {
    let p = ui.p;
    let zone = app.lights.zone.map(|i| app.layout.zones[i].kind);
    let list: Vec<Effect> = Effect::ALL.into_iter().filter(|e| zone.is_none_or(|k| e.fits(k))).collect();
    ui.card(*r);
    let mut b = r.pad(16.0, 14.0);
    ui.text(b.top(26.0), t!("Efekt", "Effect"), Font::Title, p.text);
    b.gap(6.0);
    let rows = list.len().div_ceil(2);
    let sliders = 2.0 * 58.0;
    let h = ((b.h - sliders - 12.0) / rows as f32).clamp(38.0, 54.0);
    for pair in list.chunks(2) {
        let mut row = b.top(h).pad(0.0, 3.0);
        let w = (row.w - 8.0) / 2.0;
        for &e in pair {
            let c = row.left(w);
            row.left(8.0);
            let on = app.lights.light.effect == e;
            let s = ui.sense(id("effect", e as usize), c);
            let (fill, border) =
                if on { (p.soft, p.accent) } else { (if s.over { p.hover } else { p.raised }, p.border) };
            ui.c.card(c, 8.0, fill, border);
            ui.ring(c, 8.0, s);
            // A small sample: the colour of the effect
            let dot = (c.x + 20.0, c.y + c.h / 2.0);
            match e {
                Effect::Off => ui.c.disc(dot.0, dot.1, 6.0, p.hover),
                _ if e.uses_color() => ui.c.disc(dot.0, dot.1, 6.0, app.lights.light.color),
                _ => ui.c.round_with(rect(dot.0 - 6.0, dot.1 - 6.0, 12.0, 12.0), 6.0, 1.0, |x, _| {
                    hsv(x as f32 * 360.0 / (12.0 * 1.5), 0.85, 1.0)
                }),
            }
            let ink = if on { p.accent } else { p.text };
            ui.text(
                rect(c.x + 36.0, c.y, c.w - 40.0, c.h),
                effect_name(e),
                if on { Font::Strong } else { Font::Body },
                ink,
            );
            if s.clicked {
                app.lights.light.effect = e;
                *touched = true;
            }
        }
    }
    b.gap(8.0);
    let l = &mut app.lights.light;
    ui.enabled = l.effect.uses_brightness();
    level(ui, b.top(54.0), 0, t!("Parlaklık", "Brightness"), &mut l.brightness);
    ui.enabled = l.effect.uses_speed();
    level(ui, b.top(54.0), 1, t!("Hız", "Speed"), &mut l.speed);
    ui.enabled = true;
}

fn level(ui: &mut Ui, mut r: Rect, n: usize, name: &str, v: &mut u8) {
    let p = ui.p;
    let head = r.top(22.0);
    let ink = if ui.enabled { p.dim } else { p.faint };
    ui.text(head, name, Font::Small, ink);
    let shown = if ui.enabled { (*v + 1).to_string() } else { "–".into() };
    ui.right(head, &shown, Font::Strong, if ui.enabled { p.text } else { p.faint });
    if let Some(x) = ui.slider(r.top(28.0), id("step", n), i32::from(*v) + 1, 1, i32::from(LEVEL_MAX) + 1) {
        *v = (x - 1) as u8;
    }
}

const SWATCHES: [u32; 10] =
    [0xFF_FFFF, 0xFF_0000, 0xFF_5A00, 0xFF_C800, 0x40_FF00, 0x00_FF96, 0x00_C8FF, 0x00_40FF, 0x82_00FF, 0xFF_0082];

fn colors(app: &mut App, ui: &mut Ui, r: Rect, touched: &mut bool) {
    let p = ui.p;
    ui.card(r);
    let mut b = r.pad(16.0, 14.0);
    let usable = app.lights.light.effect.uses_color();
    let mut head = b.top(26.0);
    let hex = format!("#{:06X}", app.lights.light.color);
    let chip = head.take_right(112.0);
    ui.text(head, t!("Renk", "Color"), Font::Title, p.text);
    b.gap(6.0);
    if !usable {
        let why = if app.lights.light.effect == Effect::Off {
            t!("Işık kapalı.", "The light is off.")
        } else {
            t!("Bu efekt renkleri kendisi seçer.", "This effect picks its own colors.")
        };
        ui.center(b, why, Font::Body, p.dim);
        return;
    }
    ui.c.round(rect(chip.x + 20.0, chip.y + 3.0, 20.0, 20.0), 5.0, app.lights.light.color);
    ui.right(chip, &hex, Font::Strong, p.text);

    let swatches = rect(b.x, b.bottom() - 30.0, b.w, 30.0);
    let hue = rect(b.x, swatches.y - 34.0, b.w, 20.0);
    let field = rect(b.x, b.y, b.w, hue.y - 14.0 - b.y);
    let (mut h, mut s, mut v) = app.lights.hsv;
    let before = (h, s, v);

    // Saturation and brightness
    let sense = ui.sense(id("colour area", 0), field);
    if sense.held {
        s = ((ui.i.x - field.x) / field.w).clamp(0.0, 1.0);
        v = 1.0 - ((ui.i.y - field.y) / field.h).clamp(0.0, 1.0);
    }
    match ui.arrow(sense) {
        Some(Key::Left) => s = (s - 0.02).max(0.0),
        Some(Key::Right) => s = (s + 0.02).min(1.0),
        Some(Key::Down) => v = (v - 0.02).max(0.0),
        Some(Key::Up) => v = (v + 0.02).min(1.0),
        _ => {}
    }
    let scale = ui.c.scale;
    let (fx, fy, fw, fh) = (field.x * scale, field.y * scale, field.w * scale, field.h * scale);
    ui.c.round_with(field, 8.0, 1.0, |x, y| {
        let (ks, kv) = ((x as f32 - fx) / fw, 1.0 - (y as f32 - fy) / fh);
        hsv(h, ks.clamp(0.0, 1.0), kv.clamp(0.0, 1.0))
    });
    ui.ring(field, 8.0, sense);
    let mark = (field.x + field.w * s, field.y + field.h * (1.0 - v));
    knob(ui, mark, field, hsv(h, s, v));

    // Hue
    let sense = ui.sense(id("hue", 0), hue);
    if sense.held {
        h = ((ui.i.x - hue.x - 8.0) / (hue.w - 16.0)).clamp(0.0, 1.0) * 359.9;
    }
    match ui.arrow(sense) {
        Some(Key::Left | Key::Down) => h = (h - 3.0).max(0.0),
        Some(Key::Right | Key::Up) => h = (h + 3.0).min(359.9),
        _ => {}
    }
    let (hx, hw) = ((hue.x + 8.0) * scale, (hue.w - 16.0) * scale);
    ui.c.round_with(hue.pad(0.0, 3.0), 7.0, 1.0, |x, _| hsv(((x as f32 - hx) / hw).clamp(0.0, 1.0) * 359.9, 1.0, 1.0));
    ui.ring(hue, 9.0, sense);
    let x = hue.x + 8.0 + (hue.w - 16.0) * h / 359.9;
    knob(ui, (x, hue.y + 10.0), hue, hsv(h, 1.0, 1.0));

    if (h, s, v) != before {
        app.lights.hsv = (h, s, v);
        app.lights.light.color = hsv(h, s, v);
        *touched = true;
    }

    // Ready-made colours
    let step = (swatches.w - 28.0) / (SWATCHES.len() - 1) as f32;
    for (i, &c) in SWATCHES.iter().enumerate() {
        let cell = rect(swatches.x + step * i as f32, swatches.y + 1.0, 28.0, 28.0);
        let sense = ui.sense(id("preset colour", i), cell);
        let on = app.lights.light.color == c;
        if on {
            ui.c.round(cell.inset(-2.0), 9.0, p.accent);
            ui.c.round(cell.inset(0.0), 8.0, p.card);
        }
        let box_ = if on {
            cell.inset(3.0)
        } else if sense.over {
            cell
        } else {
            cell.inset(1.5)
        };
        ui.c.card(box_, if on { 5.0 } else { 7.0 }, c, lerp(c, p.border, 0.6));
        ui.ring(cell, 7.0, sense);
        if sense.clicked {
            app.lights.light.color = c;
            app.lights.hsv = to_hsv(c);
            *touched = true;
        }
    }
}

fn knob(ui: &mut Ui, at: (f32, f32), r: Rect, color: u32) {
    let x = at.0.min(r.right() - 4.0).max(r.x + 4.0);
    let y = at.1.min(r.bottom() - 4.0).max(r.y + 4.0);
    ui.c.disc(x, y, 9.0, 0x20_2020);
    ui.c.disc(x, y, 8.0, 0xFF_FFFF);
    ui.c.disc(x, y, 5.5, color);
}

const LEDS: usize = 30;

fn preview(app: &App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    ui.c.card(r, 10.0, if p.dark { 0x0A_0D11 } else { 0x1B_222B }, p.border);
    let light = app.lights.light;
    let light = app.lights.zone.map_or(light, |i| for_zone(light, &app.layout.zones[i]));
    let step = (r.w - 60.0) / (LEDS - 1) as f32;
    for i in 0..LEDS {
        let c = led(&light, i, app.now);
        let (x, y) = (r.x + 30.0 + step * i as f32, r.y + r.h / 2.0);
        // The glow: two rings that fade outwards
        for (d, a) in [(11.0, 0.16), (8.0, 0.30)] {
            ui.c.round_alpha(rect(x - d, y - d, 2.0 * d, 2.0 * d), d, c, a);
        }
        ui.c.disc(x, y, 5.0, c);
    }
}

/// Colour of one LED right now. The times are close to those of the controller.
fn led(l: &Light, i: usize, now: u64) -> u32 {
    let v = u64::from(l.speed.min(LEVEL_MAX));
    let level = 0.25 + 0.75 * f32::from(l.brightness.min(LEVEL_MAX)) / f32::from(LEVEL_MAX);
    let dim = |c: u32, k: f32| lerp(0x10_1418, c, k);
    let flash = |period: u64, count: u64| {
        let t = now % (period + 200 * count);
        if (0..count).any(|n| (200 * n..200 * n + 100).contains(&t)) { level } else { 0.0 }
    };
    match l.effect {
        Effect::Off => 0x1C_2229,
        Effect::Static => dim(l.color, level),
        Effect::Breath => {
            let period = 3400 - 280 * v;
            let t = (now % period) as f32 / period as f32;
            dim(l.color, 0.5 - 0.5 * (t * std::f32::consts::TAU).cos())
        }
        Effect::Flash => dim(l.color, flash(2400 - 200 * v, 1)),
        Effect::DoubleFlash => dim(l.color, flash(2600 - 200 * v, 2)),
        Effect::Cycle => {
            let period = 7 * (2600 - 230 * v);
            dim(hsv((now % period) as f32 * 360.0 / period as f32, 1.0, 1.0), level)
        }
        Effect::Random => {
            let n = (now / 600) as u32 ^ 0x5bd1;
            dim(hsv((n.wrapping_mul(2_654_435_761) >> 8) as f32 % 360.0, 1.0, 1.0), level)
        }
        Effect::Wave => {
            let period = 4200 - 380 * v;
            let shift = (now % period) as f32 * 360.0 / period as f32;
            dim(hsv(i as f32 * 360.0 / LEDS as f32 - shift, 1.0, 1.0), level)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hw::rgb::Chip;
    use crate::hw::zones;

    #[test]
    fn preview_never_divides_by_zero_or_overflows() {
        for effect in Effect::ALL {
            for speed in 0..=LEVEL_MAX {
                for now in [0, 1, 99, 5000, u64::MAX / 2] {
                    led(&Light { effect, speed, ..Light::default() }, 7, now);
                }
            }
        }
    }

    #[test]
    fn wave_becomes_a_cycle_where_there_are_no_addressable_leds() {
        let zones = zones::layout("X870 AORUS ELITE WIFI7 ICE", Some(0x0140_01DF), Some(Chip::It5711)).zones;
        let wave = Light { effect: Effect::Wave, ..Light::default() };
        assert_eq!(for_zone(wave, &zones[0]).effect, Effect::Cycle);
        assert_eq!(for_zone(wave, &zones[2]).effect, Effect::Wave);
    }
}
