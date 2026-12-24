//! Building blocks of the interface. Every frame draws the page from scratch, and
//! one call both draws a block and handles its input. Only `Memory` stays.

use super::gfx::{Align, Canvas, Font, Rect, lerp, rect};
use super::theme::Palette;

pub type Id = u32;

/// Identity of a block from a name and a number (FNV-1a).
pub const fn id(name: &str, n: usize) -> Id {
    let b = name.as_bytes();
    let mut h = 0x811C_9DC5u32;
    let mut i = 0;
    while i < b.len() {
        h = (h ^ b[i] as u32).wrapping_mul(0x0100_0193);
        i += 1;
    }
    (h ^ n as u32).wrapping_mul(0x0100_0193) | 1
}

/// Segoe Fluent Icons / Segoe MDL2 Assets
pub mod icon {
    pub const HOME: &str = "\u{E80F}";
    pub const LIGHT: &str = "\u{E790}";
    pub const WIFI: &str = "\u{E701}";
    pub const SYNC: &str = "\u{E895}";
    pub const GEAR: &str = "\u{E713}";
    pub const DOWN: &str = "\u{E70D}";
    pub const CHECK: &str = "\u{E73E}";
    pub const WARN: &str = "\u{E7BA}";
    pub const INFO: &str = "\u{E946}";
    pub const SHIELD: &str = "\u{EA18}";
    pub const DOWNLOAD: &str = "\u{E896}";
    pub const UNDO: &str = "\u{E7A7}";
    pub const FIND: &str = "\u{E721}";
    pub const DRIVE: &str = "\u{EDA2}";
    pub const CHIP: &str = "\u{E950}";
    pub const PULSE: &str = "\u{E9D9}";
    pub const CARD: &str = "\u{E7F1}";
    /// These two are missing in Windows 10, see `gfx::new_icons`.
    pub const CPU: &str = "\u{EEA1}";
    pub const RAM: &str = "\u{EEA0}";
    pub const SCREEN: &str = "\u{E7F4}";
    pub const NEXT: &str = "\u{E76C}";
    pub const BACK: &str = "\u{E76B}";
    /// A shield with a tick would be nicer, but Windows 10 has only this one.
    pub const HEALTH: &str = "\u{E9D5}";
    pub const ADD: &str = "\u{E710}";
    pub const EDIT: &str = "\u{E70F}";
    pub const DELETE: &str = "\u{E74D}";
    pub const PHONE: &str = "\u{E8EA}";
    pub const DEVICE: &str = "\u{E772}";
    pub const QR: &str = "\u{ED14}";
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Tab,
    BackTab,
    Enter,
    Space,
    Left,
    Right,
    Up,
    Down,
    Escape,
    Home,
    End,
    Back,
    Delete,
    /// Ctrl+Z
    Undo,
}

#[derive(Clone, Copy, Debug)]
pub struct Input {
    pub x: f32,
    pub y: f32,
    /// The left button is down
    pub down: bool,
    /// It went down with this event
    pub pressed: bool,
    /// It was released with this event
    pub released: bool,
    pub wheel: f32,
    pub key: Option<Key>,
    /// A character was typed
    pub typed: Option<char>,
}

impl Default for Input {
    fn default() -> Self {
        Input { x: -1.0, y: -1.0, down: false, pressed: false, released: false, wheel: 0.0, key: None, typed: None }
    }
}

struct Popup {
    id: Id,
    r: Rect,
    items: Vec<String>,
    selected: Option<usize>,
    hover: usize,
}

struct Region {
    id: Id,
    r: Rect,
    /// The part of a scrolled area that is visible
    seen: Rect,
}

#[derive(Default)]
pub struct Memory {
    pub hot: Id,
    pub active: Id,
    focus: Id,
    /// The ring is drawn only while the keyboard is used
    keyboard: bool,
    regions: Vec<Region>,
    /// The block that got the focus by keyboard; a scrolled area moves it into view
    reveal: Option<Rect>,
    popup: Option<Popup>,
    choice: Option<(Id, usize)>,
    scroll: Vec<(Id, f32)>,
    /// Place in the text field with the focus, in characters
    caret: usize,
    /// All of its text is selected
    all: bool,
    /// Something changed: draw once more for the same event
    pub again: bool,
}

impl Memory {
    /// The block at this place. Used to draw only when that changes.
    pub fn over(&self, x: f32, y: f32) -> Id {
        self.regions.iter().rev().find(|r| r.seen.contains(x, y)).map_or(0, |r| r.id)
    }

    /// For tests: the middle of one of the blocks on the screen.
    #[cfg(test)]
    pub fn spot(&self, n: u32) -> Option<(f32, f32)> {
        self.regions.get(n as usize % self.regions.len().max(1)).map(|r| r.seen.center())
    }

    pub fn has_popup(&self) -> bool {
        self.popup.is_some()
    }

    /// Another page: closes the open menu and forgets the focus.
    pub fn reset(&mut self) {
        self.popup = None;
        self.choice = None;
        self.focus = 0;
        self.active = 0;
        self.scroll.clear();
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Sense {
    pub over: bool,
    pub held: bool,
    pub pressed: bool,
    pub clicked: bool,
    pub focus: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Primary,
    Normal,
    Quiet,
}

pub struct Ui<'a> {
    pub c: &'a mut Canvas,
    pub p: &'static Palette,
    pub m: &'a mut Memory,
    pub i: Input,
    /// If off, blocks are pale and do not react
    pub enabled: bool,
    clip: Option<Rect>,
    in_popup: bool,
}

const RADIUS: f32 = 7.0;

impl<'a> Ui<'a> {
    pub fn begin(c: &'a mut Canvas, p: &'static Palette, m: &'a mut Memory, i: Input) -> Ui<'a> {
        m.regions.clear();
        m.hot = 0;
        m.again = false;
        if i.pressed {
            m.keyboard = false;
        }
        Ui { c, p, m, i, enabled: true, clip: None, in_popup: false }
    }

    /// Draws the open menu and moves the focus on.
    pub fn end(mut self) {
        self.draw_popup();
        let step = match self.i.key {
            Some(Key::Tab) => 1,
            Some(Key::BackTab) => self.m.regions.len().saturating_sub(1),
            _ => 0,
        };
        if step > 0 && !self.m.regions.is_empty() {
            let n = self.m.regions.len();
            let at = self.m.regions.iter().position(|r| r.id == self.m.focus);
            let next = match at {
                Some(i) => (i + step) % n,
                None if step == 1 => 0,
                None => n - 1,
            };
            self.m.focus = self.m.regions[next].id;
            self.m.reveal = Some(self.m.regions[next].r);
            self.m.keyboard = true;
            self.m.again = true;
        }
        if self.i.released {
            self.m.active = 0;
        }
    }

    // ------------------------------------------------------------ input

    pub fn sense(&mut self, id: Id, r: Rect) -> Sense {
        let mut s = Sense::default();
        if !self.enabled {
            return s;
        }
        let (x, y) = (self.i.x, self.i.y);
        let seen = self.clip.map_or(r, |c| r.overlap(c));
        self.m.regions.push(Region { id, r, seen });
        let blocked = self.m.popup.is_some() && !self.in_popup;
        let over = !blocked && seen.contains(x, y);
        if over && (self.m.active == 0 || self.m.active == id) {
            s.over = true;
            self.m.hot = id;
        }
        if self.i.pressed && over && self.m.active == 0 {
            self.m.active = id;
            self.m.focus = id;
            s.pressed = true;
        }
        if self.m.active == id {
            s.held = self.i.down || s.pressed;
            if self.i.released {
                s.clicked = over;
                self.m.active = 0;
            }
        }
        if self.m.focus == id && self.m.keyboard && !blocked {
            s.focus = true;
            if matches!(self.i.key, Some(Key::Enter | Key::Space)) {
                self.i.key = None;
                s.clicked = true;
            }
        }
        if s.clicked {
            self.m.again = true;
        }
        s
    }

    /// An arrow key for the block with the focus.
    pub fn arrow(&mut self, s: Sense) -> Option<Key> {
        let k = self.i.key.filter(|k| s.focus && matches!(k, Key::Left | Key::Right | Key::Up | Key::Down))?;
        self.i.key = None;
        self.m.again = true;
        Some(k)
    }

    pub fn ring(&mut self, r: Rect, radius: f32, s: Sense) {
        if s.focus {
            self.c.frame(r.inset(-2.0), radius + 2.0, 2.0, self.p.blue);
        }
    }

    fn ink(&self, color: u32) -> u32 {
        if self.enabled { color } else { lerp(self.p.card, color, 0.42) }
    }

    // ------------------------------------------------------------ text

    pub fn text(&self, r: Rect, s: &str, font: Font, color: u32) {
        self.c.text(r, s, font, color, Align::Left);
    }

    pub fn right(&self, r: Rect, s: &str, font: Font, color: u32) {
        self.c.text(r, s, font, color, Align::Right);
    }

    pub fn center(&self, r: Rect, s: &str, font: Font, color: u32) {
        self.c.text(r, s, font, color, Align::Center);
    }

    // ------------------------------------------------------------ blocks

    pub fn card(&mut self, r: Rect) {
        self.c.card(r, 10.0, self.p.card, self.p.border);
    }

    /// For cards with a graph that reaches their lower edge.
    pub fn corners(&mut self, r: Rect) {
        self.c.corners(r, 10.0, self.p.border, self.p.bg);
    }

    pub fn button_width(&self, icon: &str, label: &str) -> f32 {
        let icon = if icon.is_empty() { 0.0 } else { 24.0 };
        (self.c.measure(label, Font::Strong) + icon + 28.0).ceil()
    }

    pub fn button(&mut self, r: Rect, id: Id, icon: &str, label: &str, look: Look) -> bool {
        let s = self.sense(id, r);
        let p = self.p;
        let press = |c: u32| {
            if s.held && s.over {
                lerp(c, p.bg, 0.25)
            } else if s.over {
                lerp(c, if p.dark { 0xFF_FFFF } else { 0 }, 0.10)
            } else {
                c
            }
        };
        let ink = match look {
            Look::Primary => {
                let fill = if self.enabled { press(p.fill) } else { p.raised };
                self.c.round(r, RADIUS, fill);
                if self.enabled { p.on_fill } else { p.faint }
            }
            Look::Normal => {
                self.c.card(r, RADIUS, press(p.raised), p.border);
                self.ink(p.text)
            }
            Look::Quiet => {
                if s.over {
                    self.c.round(r, RADIUS, press(p.raised));
                }
                self.ink(p.accent)
            }
        };
        self.ring(r, RADIUS, s);
        let mut text = r;
        if !icon.is_empty() {
            let w = self.c.measure(label, Font::Strong) + 24.0;
            let x = r.x + (r.w - w).max(0.0) / 2.0;
            self.center(rect(x, r.y, 18.0, r.h), icon, Font::Icon, ink);
            text = rect(x + 24.0, r.y, r.right() - x - 24.0, r.h);
            self.text(text, label, Font::Strong, ink);
        } else {
            text = text.pad(6.0, 0.0);
            self.center(text, label, Font::Strong, ink);
        }
        s.clicked
    }

    /// A square button with only a symbol on it.
    pub fn icon_button(&mut self, r: Rect, id: Id, icon: &str) -> bool {
        let s = self.sense(id, r);
        let p = self.p;
        let fill = if s.over { p.hover } else { p.raised };
        self.c.card(r, RADIUS, if s.held && s.over { lerp(fill, p.bg, 0.25) } else { fill }, p.border);
        self.ring(r, RADIUS, s);
        self.center(r, icon, Font::Icon, self.ink(p.text));
        s.clicked
    }

    /// Puts the focus into a text field and selects what is in it.
    pub fn enter(&mut self, id: Id, text: &str) {
        self.m.focus = id;
        self.m.caret = text.chars().count();
        self.m.all = true;
    }

    /// One line of text of at most `max` characters. `true` once Enter is pressed.
    pub fn field(&mut self, r: Rect, id: Id, text: &mut String, max: usize) -> bool {
        let mut done = false;
        let mine = self.enabled && self.m.focus == id && self.m.popup.is_none();
        let mut chars: Vec<char> = text.chars().collect();
        if mine {
            let mut at = self.m.caret.min(chars.len());
            let all = std::mem::take(&mut self.m.all);
            let mut used = true;
            match self.i.key {
                Some(Key::Enter) => done = true,
                // Follows as a character.
                Some(Key::Space) => self.m.all = all,
                Some(Key::Home) => at = 0,
                Some(Key::End) => at = chars.len(),
                Some(Key::Left) => at = if all { 0 } else { at.saturating_sub(1) },
                Some(Key::Right) => at = if all { chars.len() } else { (at + 1).min(chars.len()) },
                Some(Key::Back | Key::Delete) if all => (at, chars) = (0, Vec::new()),
                Some(Key::Back) if at > 0 => {
                    at -= 1;
                    chars.remove(at);
                }
                Some(Key::Delete) if at < chars.len() => {
                    chars.remove(at);
                }
                Some(Key::Back | Key::Delete) => {}
                _ => {
                    used = false;
                    self.m.all = all;
                }
            }
            if used {
                self.i.key = None;
            }
            if let Some(c) = self.i.typed.take().filter(|c| !c.is_control()) {
                if std::mem::take(&mut self.m.all) {
                    (at, chars) = (0, Vec::new());
                }
                if chars.len() < max {
                    chars.insert(at, c);
                    at += 1;
                }
            }
            self.m.caret = at;
            *text = chars.iter().collect();
        }
        let s = self.sense(id, r);
        let p = self.p;
        let inner = r.pad(11.0, 0.0);
        let width = |c: &Canvas, n: usize| c.measure(&chars[..n].iter().collect::<String>(), Font::Body);
        if s.pressed {
            // The gap between two characters that is closest to the mouse
            let x = self.i.x - inner.x;
            let off = |n: &usize| (width(self.c, *n) - x).abs();
            self.m.caret = (0..=chars.len()).min_by(|a, b| off(a).total_cmp(&off(b))).unwrap_or(0);
            self.m.all = false;
        }
        let on = self.m.focus == id;
        self.c.card(r, RADIUS, p.bg, if on { p.accent } else { p.border });
        let end = inner.x + width(self.c, chars.len()).min(inner.w);
        if on && self.m.all && !chars.is_empty() {
            self.c.round(rect(inner.x - 2.0, r.y + 7.0, end - inner.x + 4.0, r.h - 14.0), 3.0, p.soft);
        }
        self.text(inner, text, Font::Body, self.ink(p.text));
        if on {
            let x = inner.x + width(self.c, self.m.caret.min(chars.len())).min(inner.w);
            self.c.fill(rect(x, r.y + 8.0, 1.0, r.h - 16.0), p.text);
        }
        done
    }

    /// Choices side by side. Returns the one that was just chosen.
    pub fn segment(&mut self, r: Rect, name: &str, labels: &[&str], selected: Option<usize>) -> Option<usize> {
        let p = self.p;
        self.c.round(r, RADIUS, p.raised);
        // All the same width, unless a long word needs more than its share.
        let even = r.w / labels.len() as f32;
        let need: Vec<f32> = labels.iter().map(|l| self.c.measure(l, Font::Strong) + 16.0).collect();
        let spare = (r.w - need.iter().sum::<f32>()) / labels.len() as f32;
        let uneven = spare >= 0.0 && need.iter().any(|&n| n > even);
        let mut x = r.x;
        let mut out = None;
        for (i, label) in labels.iter().enumerate() {
            let w = if uneven { need[i] + spare } else { even };
            let cell = rect(x, r.y, w, r.h).inset(3.0);
            x += w;
            let s = self.sense(id(name, i), cell);
            let on = selected == Some(i);
            if on {
                let fill = if self.enabled { p.fill } else { p.hover };
                self.c.round(cell, RADIUS - 2.0, fill);
            } else if s.over {
                self.c.round(cell, RADIUS - 2.0, p.hover);
            }
            self.ring(cell, RADIUS - 2.0, s);
            let ink = match (on, self.enabled) {
                (true, true) => p.on_fill,
                (true, false) => p.dim,
                (false, _) => self.ink(p.dim),
            };
            self.center(cell.pad(4.0, 0.0), label, if on { Font::Strong } else { Font::Body }, ink);
            if s.clicked && !on {
                out = Some(i);
            }
        }
        out
    }

    /// A switch; `true` when it is clicked.
    pub fn toggle(&mut self, r: Rect, id: Id, on: bool) -> bool {
        let s = self.sense(id, r);
        let p = self.p;
        let track = rect(r.right() - 40.0, r.y + (r.h - 22.0) / 2.0, 40.0, 22.0);
        let fill = if on { p.fill } else { p.hover };
        self.c.round(track, 11.0, if self.enabled { fill } else { p.raised });
        let x = if on { track.right() - 11.0 } else { track.x + 11.0 };
        let knob = if on { p.on_fill } else { p.dim };
        self.c.disc(x, track.y + 11.0, if s.over { 8.0 } else { 7.0 }, if self.enabled { knob } else { p.faint });
        self.ring(track, 11.0, s);
        s.clicked
    }

    /// A slider for whole numbers. Returns the new value if it changed.
    pub fn slider(&mut self, r: Rect, id: Id, value: i32, min: i32, max: i32) -> Option<i32> {
        let s = self.sense(id, r);
        let p = self.p;
        let (x0, x1) = (r.x + 9.0, r.right() - 9.0);
        let y = r.y + r.h / 2.0;
        let mut v = value.clamp(min, max);
        if s.held {
            let k = ((self.i.x - x0) / (x1 - x0).max(1.0)).clamp(0.0, 1.0);
            v = min + (k * (max - min) as f32).round() as i32;
        }
        match self.arrow(s) {
            Some(Key::Left | Key::Down) => v = (v - 1).max(min),
            Some(Key::Right | Key::Up) => v = (v + 1).min(max),
            _ => {}
        }
        let x = x0 + (x1 - x0) * (v - min) as f32 / (max - min).max(1) as f32;
        self.c.round(rect(x0 - 3.0, y - 3.0, x1 - x0 + 6.0, 6.0), 3.0, p.hover);
        let fill = if self.enabled { p.fill } else { p.faint };
        self.c.round(rect(x0 - 3.0, y - 3.0, x - x0 + 6.0, 6.0), 3.0, fill);
        self.c.disc(x, y, if s.over || s.held { 9.0 } else { 8.0 }, fill);
        self.c.disc(x, y, if s.held { 3.0 } else { 4.0 }, p.card);
        self.ring(rect(x - 9.0, y - 9.0, 18.0, 18.0), 9.0, s);
        (v != value).then_some(v)
    }

    /// A drop-down list. Returns the choice that was just made.
    pub fn dropdown(&mut self, r: Rect, id: Id, items: &[String], selected: usize) -> Option<usize> {
        let label = items.get(selected).map_or("–", |s| s.as_str());
        self.dropdown_as(r, id, label, items, Some(selected))
    }

    /// A list under a label of its own. Without a selected item every choice
    /// counts as new.
    pub fn dropdown_as(
        &mut self,
        r: Rect,
        id: Id,
        label: &str,
        items: &[String],
        selected: Option<usize>,
    ) -> Option<usize> {
        let s = self.sense(id, r);
        let p = self.p;
        self.c.card(r, RADIUS, if s.over { p.hover } else { p.raised }, p.border);
        self.ring(r, RADIUS, s);
        self.text(rect(r.x + 12.0, r.y, r.w - 40.0, r.h), label, Font::Body, self.ink(p.text));
        self.center(rect(r.right() - 32.0, r.y, 24.0, r.h), icon::DOWN, Font::Icon, self.ink(p.dim));
        if s.clicked && !items.is_empty() {
            let h = items.len() as f32 * 32.0 + 8.0;
            let below = r.bottom() + 4.0;
            let limit = self.c.height as f32 / self.c.scale - 8.0;
            let y = if below + h > limit { (r.y - 4.0 - h).max(8.0) } else { below };
            let hover = selected.unwrap_or(0);
            self.m.popup = Some(Popup { id, r: rect(r.x, y, r.w, h), items: items.to_vec(), selected, hover });
        }
        match self.m.choice {
            Some((which, n)) if which == id => {
                self.m.choice = None;
                (selected != Some(n)).then_some(n)
            }
            _ => None,
        }
    }

    fn draw_popup(&mut self) {
        let Some(mut pop) = self.m.popup.take() else { return };
        self.in_popup = true;
        self.enabled = true;
        // While the menu is open, nothing below it can get the focus.
        self.m.regions.clear();
        let (p, r) = (self.p, pop.r);
        for (i, a) in [(6.0, 0.10), (3.0, 0.16)] {
            self.c.round_alpha(rect(r.x - i, r.y - i + 3.0, r.w + 2.0 * i, r.h + 2.0 * i), 9.0 + i, 0, a);
        }
        self.c.card(r, 8.0, p.card, p.border);
        let mut close = self.i.pressed && !r.contains(self.i.x, self.i.y);
        match self.i.key.take() {
            Some(Key::Down) => pop.hover = (pop.hover + 1).min(pop.items.len() - 1),
            Some(Key::Up) => pop.hover = pop.hover.saturating_sub(1),
            Some(Key::Enter | Key::Space) => {
                self.m.choice = Some((pop.id, pop.hover));
                close = true;
            }
            Some(Key::Escape | Key::Tab | Key::BackTab) => close = true,
            _ => {}
        }
        for (i, item) in pop.items.iter().enumerate() {
            let cell = rect(r.x + 4.0, r.y + 4.0 + 32.0 * i as f32, r.w - 8.0, 32.0);
            let s = self.sense(id("menu", i), cell);
            if s.over {
                pop.hover = i;
            }
            if i == pop.hover {
                self.c.round(cell, 5.0, p.hover);
            }
            let on = pop.selected == Some(i);
            let ink = if on { p.accent } else { p.text };
            self.text(cell.pad(10.0, 0.0), item, if on { Font::Strong } else { Font::Body }, ink);
            if s.clicked {
                self.m.choice = Some((pop.id, i));
                close = true;
            }
        }
        self.in_popup = false;
        if close {
            self.m.again = true;
        } else {
            self.m.popup = Some(pop);
        }
    }

    /// A small button that can be selected.
    pub fn chip(&mut self, r: Rect, id: Id, label: &str, on: bool) -> bool {
        let s = self.sense(id, r);
        let p = self.p;
        let (fill, border) = if on { (p.soft, p.accent) } else { (if s.over { p.hover } else { p.raised }, p.border) };
        self.c.card(r, r.h / 2.0, fill, border);
        self.ring(r, r.h / 2.0, s);
        let ink = self.ink(if on { p.accent } else { p.text });
        self.center(r.pad(8.0, 0.0), label, if on { Font::Strong } else { Font::Body }, ink);
        s.clicked
    }

    /// Height a note of width `w` needs for its text. `side` is kept free on the
    /// right for a button.
    pub fn note_height(&self, w: f32, text: &str, side: f32) -> f32 {
        (self.c.paragraph_height(w - 58.0 - side, text, Font::Body) + 24.0).max(44.0)
    }

    /// A warning or a hint.
    pub fn note(&mut self, r: Rect, icon: &str, text: &str, warn: bool, side: f32) {
        let p = self.p;
        let (fill, ink) = if warn { (p.warn_soft, p.warn) } else { (p.card, p.accent) };
        self.c.card(r, 9.0, fill, if warn { lerp(fill, ink, 0.35) } else { p.border });
        self.center(rect(r.x + 14.0, r.y, 20.0, r.h.min(46.0)), icon, Font::Icon, ink);
        self.c.paragraph(rect(r.x + 44.0, r.y + 12.0, r.w - 58.0 - side, r.h - 24.0), text, Font::Body, p.text);
    }

    /// An area that scrolls up and down. `content` is the height of everything in it.
    pub fn scroll(&mut self, id: Id, r: Rect, content: f32, draw: impl FnOnce(&mut Ui, Rect)) {
        let max = (content - r.h).max(0.0);
        let mut at = self.m.scroll.iter().find(|s| s.0 == id).map_or(0.0, |s| s.1).min(max);
        if self.i.wheel != 0.0 && r.contains(self.i.x, self.i.y) && self.m.popup.is_none() {
            at = (at - self.i.wheel * 60.0).clamp(0.0, max);
        }
        // Keep the focus in view.
        if let Some(f) = self.m.reveal.filter(|f| f.x >= r.x && f.right() <= r.right()) {
            let low = f.bottom() + 6.0 - r.bottom();
            let high = r.y + 6.0 - f.y;
            at = (at + low.max(0.0) - high.max(0.0)).clamp(0.0, max);
            self.m.reveal = None;
        }
        self.m.scroll.retain(|s| s.0 != id);
        self.m.scroll.push((id, at));
        self.c.set_clip(Some(r));
        let old = self.clip.replace(r);
        let bar = if max > 0.0 { 12.0 } else { 0.0 };
        draw(self, rect(r.x, r.y - at, r.w - bar, content));
        self.clip = old;
        self.c.set_clip(old);
        if max > 0.0 {
            let h = (r.h * r.h / content).max(30.0);
            let y = r.y + (r.h - h) * at / max;
            self.c.round(rect(r.right() - 5.0, y, 5.0, h), 2.5, self.p.hover);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::DARK;

    struct Bench {
        c: Canvas,
        m: Memory,
    }

    impl Bench {
        fn new() -> Bench {
            Bench { c: Canvas::new(400, 300, 1.0).unwrap(), m: Memory::default() }
        }
        fn frame<T>(&mut self, i: Input, f: impl FnOnce(&mut Ui) -> T) -> T {
            let mut ui = Ui::begin(&mut self.c, &DARK, &mut self.m, i);
            let r = f(&mut ui);
            ui.end();
            r
        }
    }

    fn at(x: f32, y: f32) -> Input {
        Input { x, y, ..Input::default() }
    }
    fn press(x: f32, y: f32) -> Input {
        Input { down: true, pressed: true, ..at(x, y) }
    }
    fn release(x: f32, y: f32) -> Input {
        Input { released: true, ..at(x, y) }
    }
    fn key(k: Key) -> Input {
        Input { key: Some(k), ..Input::default() }
    }

    const R: Rect = rect(10.0, 10.0, 100.0, 30.0);

    #[test]
    fn a_click_needs_press_and_release_on_the_same_part() {
        let mut b = Bench::new();
        let mut go = |i| b.frame(i, |ui| ui.button(R, 5, "", "Tamam", Look::Normal));
        assert!(!go(press(20.0, 20.0)));
        assert!(go(release(20.0, 20.0)));
        assert!(!go(press(20.0, 20.0)));
        assert!(!go(release(300.0, 20.0)), "dışarıda bırakınca vazgeçilir");
        assert!(!go(press(300.0, 20.0)));
        assert!(!go(release(20.0, 20.0)), "dışarıda basıp içeride bırakmak tıklama değildir");
    }

    #[test]
    fn disabled_parts_ignore_input() {
        let mut b = Bench::new();
        for i in [press(20.0, 20.0), release(20.0, 20.0)] {
            assert!(!b.frame(i, |ui| {
                ui.enabled = false;
                ui.button(R, 5, "", "Tamam", Look::Primary)
            }));
        }
        assert_eq!(b.m.over(20.0, 20.0), 0);
    }

    #[test]
    fn slider_follows_the_mouse_even_outside_its_box() {
        let mut b = Bench::new();
        let mut v = 5;
        let mut go = |i: Input| {
            if let Some(n) = b.frame(i, |ui| ui.slider(R, 7, v, 1, 10)) {
                v = n;
            }
            v
        };
        assert_eq!(go(press(20.0, 25.0)), 1);
        assert_eq!(go(Input { down: true, ..at(900.0, 200.0) }), 10);
        assert_eq!(go(release(60.0, 25.0)), 10);
        assert_eq!(go(at(20.0, 25.0)), 10, "it stops following when the button is released");
    }

    #[test]
    fn keyboard_moves_focus_and_activates() {
        let mut b = Bench::new();
        let mut go = |i| {
            b.frame(i, |ui| {
                let a = ui.button(R, 1, "", "A", Look::Normal);
                let c = ui.button(rect(10.0, 60.0, 100.0, 30.0), 3, "", "B", Look::Normal);
                (a, c)
            })
        };
        go(key(Key::Tab));
        assert_eq!(go(key(Key::Enter)), (true, false));
        go(key(Key::Tab));
        assert_eq!(go(key(Key::Space)), (false, true));
        go(key(Key::Tab));
        assert_eq!(go(key(Key::Enter)), (true, false), "after the last one comes the first");
        go(key(Key::BackTab));
        assert_eq!(go(key(Key::Enter)), (false, true));
    }

    #[test]
    fn dropdown_opens_picks_and_blocks_what_is_below() {
        let mut b = Bench::new();
        let items: Vec<String> = ["bir", "iki", "üç"].map(String::from).to_vec();
        let below = rect(10.0, 44.0, 100.0, 120.0);
        let mut go = |i| {
            b.frame(i, |ui| {
                let n = ui.dropdown(R, 9, &items, 0);
                (n, ui.sense(11, below).clicked)
            })
        };
        go(press(20.0, 20.0));
        go(release(20.0, 20.0));
        // The second choice: the menu starts at 44 and each line is 32 pixels high.
        assert_eq!(go(press(20.0, 90.0)), (None, false));
        assert_eq!(go(release(20.0, 90.0)), (None, false), "the block below must not get the click");
        assert_eq!(go(at(0.0, 0.0)).0, Some(1));
        assert_eq!(go(at(0.0, 0.0)).0, None, "a choice is reported once");
        assert!(!b.m.has_popup());
    }

    #[test]
    fn a_text_field_can_be_edited() {
        let mut b = Bench::new();
        let mut text = String::from("Gece");
        let mut fresh = true;
        let mut go = |i: Input| {
            let done = b.frame(i, |ui| {
                if std::mem::take(&mut fresh) {
                    ui.enter(41, &text);
                }
                ui.button(rect(10.0, 60.0, 100.0, 30.0), 43, "", "B", Look::Normal);
                ui.field(R, 41, &mut text, 8)
            });
            (text.clone(), done)
        };
        let typed = |c| Input { typed: Some(c), ..Input::default() };
        // What was there is selected: the first letter replaces it.
        for (c, want) in [('Ş', "Ş"), ('ı', "Şı"), ('k', "Şık")] {
            assert_eq!(go(typed(c)).0, want);
        }
        go(key(Key::Left));
        assert_eq!(go(key(Key::Back)).0, "Şk");
        assert_eq!(go(key(Key::Delete)).0, "Ş");
        // The space key arrives twice, as a key and as a character.
        go(key(Key::Space));
        assert_eq!(go(typed(' ')).0, "Ş ");
        assert_eq!(go(typed('\u{8}')).0, "Ş ", "control characters are not text");
        for c in "0123456789".chars() {
            go(typed(c));
        }
        assert_eq!(go(key(Key::Home)).0, "Ş 012345", "not longer than allowed");
        assert_eq!(go(key(Key::Delete)).0, " 012345");
        go(key(Key::End));
        assert_eq!(go(key(Key::Enter)), (" 01234 5".replace("4 5", "45"), true));
        go(key(Key::Tab));
        assert_eq!(go(typed('x')).0, " 012345", "the focus is somewhere else");
        go(press(12.0, 20.0));
        go(release(12.0, 20.0));
        assert_eq!(go(typed('x')).0, "x 012345", "a click puts the caret there");
    }

    #[test]
    fn a_list_without_a_selection_reports_every_choice() {
        let mut b = Bench::new();
        let items: Vec<String> = ["bir", "iki"].map(String::from).to_vec();
        let mut go = |k| b.frame(k, |ui| ui.dropdown_as(R, 9, "değişti", &items, None));
        go(key(Key::Tab));
        go(key(Key::Enter));
        go(key(Key::Enter));
        assert_eq!(go(at(0.0, 0.0)), Some(0));
    }

    #[test]
    fn dropdown_works_with_the_keyboard() {
        let mut b = Bench::new();
        let items: Vec<String> = ["bir", "iki"].map(String::from).to_vec();
        let mut go = |k| b.frame(key(k), |ui| ui.dropdown(R, 9, &items, 0));
        go(Key::Tab);
        go(Key::Enter);
        go(Key::Down);
        go(Key::Enter);
        assert_eq!(b.frame(at(0.0, 0.0), |ui| ui.dropdown(R, 9, &items, 0)), Some(1));
    }

    #[test]
    fn scrolled_parts_outside_the_view_cannot_be_clicked() {
        let mut b = Bench::new();
        let view = rect(0.0, 0.0, 200.0, 100.0);
        let mut go = |i| {
            let mut hit = false;
            b.frame(i, |ui| {
                ui.scroll(1, view, 400.0, |ui, r| {
                    hit = ui.sense(21, rect(r.x, r.y + 120.0, 100.0, 40.0)).clicked;
                });
            });
            hit
        };
        go(press(20.0, 130.0));
        assert!(!go(release(20.0, 130.0)));
        go(Input { wheel: -1.0, ..at(20.0, 50.0) });
        go(press(20.0, 70.0));
        assert!(go(release(20.0, 70.0)));
    }

    #[test]
    fn tab_scrolls_hidden_parts_into_view() {
        let mut b = Bench::new();
        let view = rect(0.0, 0.0, 200.0, 100.0);
        let mut seen = 0.0;
        for k in [Some(Key::Tab), None, Some(Key::Tab), None] {
            b.frame(Input { key: k, ..Input::default() }, |ui| {
                ui.scroll(1, view, 400.0, |ui, r| {
                    ui.button(rect(r.x, r.y, 80.0, 30.0), 31, "", "A", Look::Normal);
                    ui.button(rect(r.x, r.y + 300.0, 80.0, 30.0), 33, "", "B", Look::Normal);
                    seen = r.y + 300.0;
                });
            });
        }
        assert!(seen + 30.0 <= 100.0 && seen >= 0.0, "{seen}");
    }

    #[test]
    fn ids_differ() {
        let mut all: Vec<Id> = ["a", "b", "fan", "menü"].iter().flat_map(|n| (0..40).map(|i| id(n, i))).collect();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), 160);
        assert!(!all.contains(&0));
    }
}
