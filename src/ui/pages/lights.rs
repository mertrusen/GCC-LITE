//! The lighting page.

use super::super::gfx::{Font, Rect, lerp, rect};
use super::super::kit::{Key, Look, Ui, icon, id};
use super::super::{Action, App};
use super::header;
use crate::color::{hsv, to_hsv};
use crate::config::{Config, Together};
use crate::hw::rgb::{self, Effect, HEAT, LEVEL_MAX, Light, RAINBOW, Zone, ZoneKind};
use crate::lang::pick;
use crate::t;
use crate::worker::PROCESSOR;

pub struct View {
    /// The chosen zone. It stands for all that share its light.
    pub zone: usize,
    pub light: Light,
    /// Hue, saturation and brightness. Kept apart from the colour, because close to
    /// grey the hue cannot be calculated back from it.
    hsv: (f32, f32, f32),
    /// Where the pictures of the zones are; the animation only draws this part again
    pub strip: Rect,
}

impl View {
    pub fn new(cfg: &Config, zones: &[Zone]) -> View {
        let mut v = View { zone: 0, light: Light::default(), hsv: (0.0, 0.0, 0.0), strip: Rect::default() };
        let grouped = |z: &Zone| cfg.light_sync == Together::Group && cfg.light_group.contains(&z.key());
        v.select(zones.iter().position(grouped).unwrap_or(0), cfg, zones);
        v
    }

    pub fn select(&mut self, zone: usize, cfg: &Config, zones: &[Zone]) {
        self.zone = zone;
        let own = zones.get(zone).and_then(|z| cfg.lights.get(&z.key()));
        let shared = || members(cfg, zones, zone).into_iter().find_map(|i| cfg.lights.get(&zones[i].key()));
        self.set(own.or_else(shared).copied().unwrap_or(self.light));
    }

    fn set(&mut self, light: Light) {
        self.light = light;
        self.hsv = to_hsv(light.color);
    }
}

/// The zones that show the same light as the chosen one.
fn members(cfg: &Config, zones: &[Zone], chosen: usize) -> Vec<usize> {
    let shares = |i: usize| match cfg.light_sync {
        Together::All => true,
        Together::Group => {
            [i, chosen].iter().all(|&n| zones.get(n).is_some_and(|z| cfg.light_group.contains(&z.key())))
        }
        Together::None => false,
    };
    (0..zones.len()).filter(|&i| i == chosen || shares(i)).collect()
}

/// Zones to begin a group with: the addressable headers, or else the first two.
fn first_group(zones: &[Zone]) -> Vec<u8> {
    let argb: Vec<u8> = zones.iter().filter(|z| z.kind == ZoneKind::Argb).map(Zone::key).collect();
    if argb.len() > 1 { argb } else { zones.iter().take(2).map(Zone::key).collect() }
}

impl App {
    /// Does one of the pictures move?
    pub fn lights_move(&self) -> bool {
        let moves = |z: &Zone| self.cfg.lights.get(&z.key()).is_some_and(|l| l.effect.uses_speed());
        self.layout.zones.iter().any(moves)
    }
}

pub fn effect_name(e: Effect) -> &'static str {
    match e {
        Effect::Off => t!("Kapalı", "Off"),
        Effect::Static => t!("Sabit", "Static"),
        Effect::Breath => t!("Nefes", "Breathing"),
        Effect::Cycle => t!("Renk döngüsü", "Color cycle"),
        Effect::Wave => t!("Dalga", "Wave"),
        Effect::Heat => t!("Sıcaklık", "Temperature"),
    }
}

/// Height of a tile with a picture, and of one without
const TILE: f32 = 146.0;
const SMALL: f32 = 54.0;
/// Boards with more zones than this get the small tiles.
const PICTURES: usize = 6;
const PER_ROW: usize = 5;
const SPACE: f32 = 10.0;

fn tiles_height(zones: usize) -> f32 {
    let rows = zones.div_ceil(PER_ROW) as f32;
    if zones <= PICTURES { TILE } else { rows * SMALL + (rows - 1.0) * SPACE }
}

pub fn draw(app: &mut App, ui: &mut Ui, r: Rect) {
    let sub = if app.layout.exact || app.layout.zones.is_empty() {
        ""
    } else {
        t!("Bu kart listede yok, bazı bölgeler boş olabilir.", "This board is not listed, some zones may be unused.")
    };
    let mut r = header(ui, r, t!("Işıklar", "Lighting"), sub);
    if app.check.facts.as_ref().is_some_and(|f| f.rivals.gcc) {
        let text = t!(
            "GIGABYTE Control Center açık, ışıklar yanıp sönebilir.",
            "GIGABYTE Control Center is open, the lights can flicker."
        );
        let label = t!("Kapat", "Close it");
        let w = ui.button_width(icon::CHECK, label);
        let h = ui.note_height(r.w, text, w + 14.0);
        let line = r.top(h);
        ui.note(line, icon::WARN, text, true, w + 14.0);
        ui.enabled = !app.check.busy;
        let b = rect(line.right() - w - 10.0, line.y + (h - 32.0) / 2.0, w, 32.0);
        if ui.button(b, id("close gcc", 0), icon::CHECK, label, Look::Primary) {
            app.act(Action::CloseGcc);
        }
        ui.enabled = true;
        r.gap(12.0);
    }
    let zones = app.layout.zones;
    if app.layout.missing || zones.is_empty() {
        let text = match (app.layout.missing, zones.is_empty()) {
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
        if zones.is_empty() {
            return;
        }
    }
    let top = tiles_height(zones.len()) + 72.0;
    let whole = (top + 14.0 + 330.0).max(r.h);
    ui.scroll(id("lights", 0), r, whole, |ui, mut r| {
        let mut touched = false;
        zone_card(app, ui, r.top(top), &mut touched);
        r.gap(14.0);
        let before = app.lights.light;
        let mut left = r.left((r.w - 14.0) * 0.46);
        r.left(14.0);
        effects(app, ui, &mut left, &mut touched);
        colors(app, ui, r, &mut touched);
        if touched || app.lights.light != before {
            let l = app.lights.light;
            for i in members(&app.cfg, zones, app.lights.zone) {
                app.cfg.lights.insert(zones[i].key(), l.on(&zones[i]));
            }
            app.act(Action::Lights);
        }
    });
}

/// All zones with what they show, and which of them belong together.
fn zone_card(app: &mut App, ui: &mut Ui, r: Rect, touched: &mut bool) {
    let p = ui.p;
    let zones = app.layout.zones;
    ui.card(r);
    let mut b = r.pad(16.0, 14.0);
    let mut head = b.top(34.0);
    b.gap(10.0);
    if zones.len() > 1 {
        let names = [t!("Hepsi birlikte", "All together"), t!("Grup", "Group"), t!("Ayrı ayrı", "Separate")];
        let all = [Together::All, Together::Group, Together::None];
        let at = all.iter().position(|&s| s == app.cfg.light_sync);
        if let Some(n) = ui.segment(head.take_right(330.0), "light sync", &names, at) {
            synchronize(app, all[n]);
            // Zones that belong together get the same light right away.
            *touched = all[n] != Together::None;
        }
        head.take_right(14.0);
    }
    ui.text(rect(head.x, head.y, head.w, 26.0), t!("Bölgeler", "Zones"), Font::Title, p.text);

    app.lights.strip = b;
    let share = members(&app.cfg, zones, app.lights.zone);
    let grouping = app.cfg.light_sync == Together::Group && zones.len() > 1;
    let (per_row, h) = if zones.len() <= PICTURES { (zones.len(), TILE) } else { (PER_ROW, SMALL) };
    let w = ((b.w - SPACE * (per_row - 1) as f32) / per_row as f32).min(200.0);
    for (i, z) in zones.iter().enumerate() {
        let cell = rect(b.x + (w + SPACE) * (i % per_row) as f32, b.y + (h + SPACE) * (i / per_row) as f32, w, h);
        let grouped = app.cfg.light_group.contains(&z.key());
        // Asked first: it lies on top of the tile.
        let tick = rect(cell.right() - 26.0, cell.y + if h == TILE { 8.0 } else { 27.0 }, 18.0, 18.0);
        let ticked = grouping.then(|| ui.sense(id("zone tick", i), tick.inset(-5.0)));
        let s = ui.sense(id("zone", i), cell);
        let on = share.contains(&i);
        let (fill, border) = if on { (p.soft, p.accent) } else { (if s.over { p.hover } else { p.raised }, p.border) };
        ui.c.card(cell, 9.0, fill, border);
        ui.ring(cell, 9.0, s);
        let light = app.cfg.lights.get(&z.key()).copied();
        let what = light.map_or(t!("Ayarlanmadı", "Not set"), |l| effect_name(l.effect));
        let ink = if on { p.accent } else { p.text };
        if h == TILE {
            picture(app, ui, (cell.x + cell.w / 2.0, cell.y + 50.0), z.kind, light);
            ui.center(rect(cell.x + 6.0, cell.y + 94.0, cell.w - 12.0, 22.0), pick(z.name), Font::Strong, ink);
            ui.center(rect(cell.x + 6.0, cell.y + 115.0, cell.w - 12.0, 20.0), what, Font::Small, p.dim);
        } else {
            let color = led(light, 0, app.now, celsius(app));
            ui.c.card(rect(cell.x + 10.0, cell.y + 10.0, 16.0, 16.0), 8.0, color, lerp(color, p.faint, 0.5));
            let x = cell.x + 34.0;
            let end = if grouping { tick.x - 4.0 } else { cell.right() - 6.0 };
            ui.text(rect(x, cell.y + 7.0, cell.right() - 4.0 - x, 22.0), pick(z.name), Font::Strong, ink);
            ui.text(rect(x, cell.y + 28.0, end - x, 18.0), what, Font::Small, p.dim);
        }
        if let Some(t) = ticked {
            if grouped {
                ui.c.round(tick, 5.0, p.fill);
                let at = |x: f32, y: f32| (tick.x + x, tick.y + y);
                ui.c.polyline(&[at(4.5, 9.5), at(7.7, 12.6), at(13.5, 5.8)], 1.8, p.on_fill);
            } else {
                ui.c.card(tick, 5.0, p.card, if t.over { p.accent } else { p.faint });
            }
            ui.ring(tick, 5.0, t);
            if t.clicked {
                *touched |= join(app, i, !grouped);
            }
        }
        if s.clicked && !on {
            app.lights.select(i, &app.cfg, zones);
        }
    }
}

/// Another way to share the light between the zones.
fn synchronize(app: &mut App, how: Together) {
    let zones = app.layout.zones;
    app.cfg.light_sync = how;
    if how == Together::Group {
        let there = |cfg: &Config| zones.iter().filter(|z| cfg.light_group.contains(&z.key())).count();
        if there(&app.cfg) < 2 {
            app.cfg.light_group = first_group(zones).into_iter().collect();
        }
        let first = zones.iter().position(|z| app.cfg.light_group.contains(&z.key())).unwrap_or(0);
        app.lights.select(first, &app.cfg, zones);
    }
    app.act(Action::Save);
}

/// Takes a zone into the group or out of it. `true` if it gets another light.
fn join(app: &mut App, i: usize, on: bool) -> bool {
    let (zones, key) = (app.layout.zones, app.layout.zones[i].key());
    let others = |cfg: &Config| {
        let mut others = zones.iter().filter(|z| z.key() != key && cfg.light_group.contains(&z.key()));
        others.find_map(|z| cfg.lights.get(&z.key())).copied()
    };
    let shared = others(&app.cfg);
    if on {
        app.cfg.light_group.insert(key)
    } else {
        app.cfg.light_group.remove(&key)
    };
    app.act(Action::Save);
    app.lights.select(i, &app.cfg, zones);
    if let Some(l) = shared.filter(|_| on) {
        app.lights.set(l);
    }
    on && shared.is_some()
}

/// °C of the processor, if that can be read.
fn celsius(app: &App) -> Option<f32> {
    app.hw.sample.and_then(|s| s.temps[PROCESSOR]).map(f32::from)
}

/// What the zone looks like, with its LEDs in the colours of this moment.
fn picture(app: &App, ui: &mut Ui, (cx, cy): (f32, f32), kind: ZoneKind, light: Option<Light>) {
    let p = ui.p;
    let (now, warm) = (app.now, celsius(app));
    let (body, line) = if p.dark { (0x0A_0D11, 0x4A_5663) } else { (0x1B_222B, 0x5E_6B79) };
    let c = &mut *ui.c;
    match kind {
        ZoneKind::Argb => {
            // A fan with LEDs in its frame
            c.disc(cx, cy, 38.0, body);
            for i in 0..12 {
                let at = 30.0 * i as f32;
                c.arc(cx, cy, 32.0, 6.0, at - 8.0, at + 8.0, led(light, i * RAINBOW / 12, now, warm));
            }
            c.propeller(cx, cy, 24.0, line);
        }
        ZoneKind::Strip12V => {
            for i in 0..4 {
                c.fill(rect(cx - 56.0, cy - 7.0 + 4.0 * i as f32, 14.0, 1.5), line);
            }
            c.round(rect(cx - 44.0, cy - 13.0, 96.0, 26.0), 4.0, body);
            for i in 0..3 {
                let x = cx - 37.0 + 30.0 * i as f32;
                c.card(rect(x, cy - 7.0, 14.0, 14.0), 2.5, led(light, 0, now, warm), line);
                c.fill(rect(x + 19.0, cy - 4.0, 6.0, 1.5), line);
                c.fill(rect(x + 19.0, cy + 3.0, 6.0, 1.5), line);
            }
        }
        ZoneKind::Onboard => {
            let lit = led(light, 0, now, warm);
            c.round(rect(cx - 33.0, cy - 38.0, 66.0, 76.0), 5.0, body);
            // Cover of the ports, socket, memory, slots and chipset
            c.round(rect(cx - 28.0, cy - 33.0, 13.0, 34.0), 3.0, lit);
            c.frame(rect(cx - 9.0, cy - 28.0, 20.0, 20.0), 2.5, 1.5, line);
            for i in 0..3 {
                c.fill(rect(cx + 17.0 + 4.5 * i as f32, cy - 32.0, 2.0, 30.0), line);
            }
            for i in 0..3 {
                c.fill(rect(cx - 27.0, cy + 8.0 + 9.0 * i as f32, 32.0, 2.5), line);
            }
            c.round(rect(cx + 11.0, cy + 10.0, 17.0, 17.0), 3.0, lit);
        }
    }
}

/// Colour of one LED right now. The times are close to those of the controller.
fn led(light: Option<Light>, i: usize, now: u64, celsius: Option<f32>) -> u32 {
    const DARK: u32 = 0x2A_323B;
    let Some(l) = light else { return DARK };
    let v = u64::from(l.speed.min(LEVEL_MAX));
    let level = 0.25 + 0.75 * f32::from(l.brightness.min(LEVEL_MAX)) / f32::from(LEVEL_MAX);
    let dim = |c: u32, k: f32| lerp(0x10_1418, c, k);
    match l.effect {
        Effect::Off => DARK,
        Effect::Static => dim(l.color, level),
        Effect::Breath => {
            let period = 3400 - 280 * v;
            let t = (now % period) as f32 / period as f32;
            dim(l.color, 0.5 - 0.5 * (t * std::f32::consts::TAU).cos())
        }
        Effect::Cycle => {
            let period = 7 * (2600 - 230 * v);
            dim(hsv((now % period) as f32 * 360.0 / period as f32, 1.0, 1.0), level)
        }
        Effect::Wave => dim(rgb::wave(&Light { brightness: LEVEL_MAX, ..l }, i, now), level),
        Effect::Heat => dim(rgb::heat(celsius.unwrap_or(HEAT.0)), level),
    }
}

fn effects(app: &mut App, ui: &mut Ui, r: &mut Rect, touched: &mut bool) {
    let p = ui.p;
    let zones = app.layout.zones;
    let kinds: Vec<ZoneKind> = members(&app.cfg, zones, app.lights.zone).iter().map(|&i| zones[i].kind).collect();
    let list: Vec<Effect> = Effect::ALL.into_iter().filter(|e| kinds.iter().any(|&k| e.fits(k))).collect();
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
            // A small sample: the colours of the effect
            let dot = rect(c.x + 14.0, c.y + c.h / 2.0 - 6.0, 12.0, 12.0);
            let (from, span) = (dot.x * ui.c.scale, dot.w * ui.c.scale);
            let along = move |x: i32| ((x as f32 - from) / span).clamp(0.0, 1.0);
            match e {
                Effect::Off => ui.c.round(dot, 6.0, p.hover),
                Effect::Heat => ui.c.round_with(dot, 6.0, 1.0, |x, _| hsv(210.0 * (1.0 - along(x)), 0.9, 1.0)),
                _ if e.uses_color() => ui.c.round(dot, 6.0, app.lights.light.color),
                _ => ui.c.round_with(dot, 6.0, 1.0, |x, _| hsv(300.0 * along(x), 0.85, 1.0)),
            }
            let (font, ink) = if on { (Font::Strong, p.accent) } else { (Font::Body, p.text) };
            ui.text(rect(c.x + 36.0, c.y, c.w - 40.0, c.h), effect_name(e), font, ink);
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

/// A bar in the colours of an effect, and what there is to know about it.
fn spectrum(ui: &mut Ui, b: &mut Rect, color: impl Fn(f32) -> u32) -> Rect {
    b.gap(4.0);
    let bar = b.top(22.0);
    let (x0, w) = (bar.x * ui.c.scale, bar.w * ui.c.scale);
    ui.c.round_with(bar, 6.0, 1.0, |x, _| color(((x as f32 - x0) / w).clamp(0.0, 1.0)));
    bar
}

fn about_wave(app: &App, ui: &mut Ui, mut b: Rect) {
    let p = ui.p;
    spectrum(ui, &mut b, |k| hsv(360.0 * k, 1.0, 1.0));
    b.gap(16.0);
    let text = t!("Program açık kalmalı.", "The program has to stay open.");
    let h = ui.c.paragraph(b, text, Font::Body, p.dim);
    b.top(h + 12.0);
    let zones = app.layout.zones;
    let single = |&i: &usize| zones[i].kind != ZoneKind::Argb;
    if members(&app.cfg, zones, app.lights.zone).iter().any(single) {
        let text = t!(
            "Kart ışıkları ve 12 V şeritlerde renk döngüsü oynar.",
            "Board lights and 12 V strips play the color cycle."
        );
        ui.c.paragraph(b, text, Font::Body, p.dim);
    }
}

fn about_heat(app: &App, ui: &mut Ui, mut b: Rect) {
    let p = ui.p;
    let warm = celsius(app);
    let label = b.top(24.0);
    let degrees = |k: f32| HEAT.0 + (HEAT.1 - HEAT.0) * k;
    let bar = spectrum(ui, &mut b, |k| rgb::heat(degrees(k)));
    let scale = b.top(24.0);
    for k in [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0] {
        let text = format!("{:.0} °C", degrees(k));
        let cell = rect(bar.x + bar.w * k - 60.0, scale.y, 120.0, 24.0);
        match k {
            0.0 => ui.text(scale, &text, Font::Small, p.dim),
            1.0 => ui.right(scale, &text, Font::Small, p.dim),
            _ => ui.center(cell, &text, Font::Small, p.dim),
        }
    }
    if let Some(t) = warm {
        let k = ((t - HEAT.0) / (HEAT.1 - HEAT.0)).clamp(0.0, 1.0);
        let x = bar.x + bar.w * k;
        knob(ui, (x, bar.y + bar.h / 2.0), bar, rgb::heat(t));
        let at = (x - 60.0).clamp(b.x, b.right() - 120.0);
        ui.center(rect(at, label.y, 120.0, 22.0), &format!("{t:.0} °C"), Font::Strong, p.text);
    }
    b.gap(12.0);
    let text = if warm.is_some() {
        t!("Program açık kalmalı.", "The program has to stay open.")
    } else {
        t!("Sıcaklık için yönetici izni gerekir.", "The temperature needs administrator rights.")
    };
    ui.c.paragraph(b, text, Font::Body, p.dim);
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
    let mut head = b.top(26.0);
    let hex = format!("#{:06X}", app.lights.light.color);
    let chip = head.take_right(112.0);
    ui.text(head, t!("Renk", "Color"), Font::Title, p.text);
    b.gap(6.0);
    match app.lights.light.effect {
        Effect::Wave => return about_wave(app, ui, b),
        Effect::Heat => return about_heat(app, ui, b),
        Effect::Off => return ui.center(b, t!("Işık kapalı.", "The light is off."), Font::Body, p.dim),
        Effect::Cycle => {
            spectrum(ui, &mut b, |k| hsv(360.0 * k, 1.0, 1.0));
            return;
        }
        Effect::Static | Effect::Breath => {}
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

#[cfg(test)]
mod tests {
    use super::super::super::shots::demo;
    use super::*;

    #[test]
    fn pictures_never_divide_by_zero_or_overflow() {
        for effect in Effect::ALL {
            for speed in 0..=LEVEL_MAX {
                for now in [0, 1, 99, 5000, u64::MAX / 2] {
                    led(Some(Light { effect, speed, ..Light::default() }), 7, now, Some(f32::MIN));
                }
            }
        }
    }

    #[test]
    fn zones_share_a_light_as_chosen() {
        let mut a = demo();
        let zones = a.layout.zones;
        a.cfg.light_sync = Together::All;
        a.cfg.light_group.clear();
        a.cfg.lights.clear();
        a.lights = View::new(&a.cfg, zones);
        let of = |a: &App| members(&a.cfg, zones, a.lights.zone);
        assert_eq!(of(&a), [0, 1, 2, 3, 4]);
        synchronize(&mut a, Together::None);
        a.lights.select(1, &a.cfg, zones);
        assert_eq!(of(&a), [1]);
        // A new group: the headers for addressable strips
        synchronize(&mut a, Together::Group);
        assert_eq!((of(&a), a.lights.zone), (vec![2, 3, 4], 2));
        a.lights.select(0, &a.cfg, zones);
        assert_eq!(of(&a), [0], "the others keep a light of their own");
        // Whoever joins takes over the light of the group.
        a.cfg.lights.insert(zones[2].key(), Light { color: 0xFF_0000, ..Light::default() });
        a.cfg.lights.insert(zones[0].key(), Light { color: 0x00_FF00, ..Light::default() });
        assert!(join(&mut a, 0, true));
        assert_eq!((of(&a), a.lights.light.color), (vec![0, 2, 3, 4], 0xFF_0000));
        assert!(!join(&mut a, 3, false));
        assert_eq!((of(&a), a.lights.zone), (vec![3], 3));
        // The group is still there after a look at the other ways.
        synchronize(&mut a, Together::All);
        synchronize(&mut a, Together::Group);
        assert_eq!(of(&a), [0, 2, 4]);
    }

    #[test]
    fn a_wave_becomes_a_cycle_where_there_are_no_addressable_leds() {
        let zones = demo().layout.zones;
        let wave = Light { effect: Effect::Wave, ..Light::default() };
        assert_eq!([0, 2].map(|i: usize| wave.on(&zones[i]).effect), [Effect::Cycle, Effect::Wave]);
    }
}
