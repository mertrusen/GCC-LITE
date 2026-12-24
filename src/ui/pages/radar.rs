//! The networks around here on a radar: the stronger, the closer to the middle.

use super::super::App;
use super::super::gfx::{Font, Rect, lerp, rect};
use super::super::kit::{Ui, id};
use super::channels::{ink, name};
use crate::net::channels::Network;
use crate::t;

/// One turn, ms
const TURN: u64 = 5000;
/// dBm in the middle and at the edge
const NEAR: f32 = -30.0;
const FAR: f32 = -95.0;
/// More would only cover each other.
const MOST: usize = 40;

/// Direction in degrees. A radio cannot tell where something is, so every network
/// gets one of its own and keeps it.
fn bearing(n: &Network) -> f32 {
    let hash = n.address.iter().fold(7u32, |h, &b| h.wrapping_mul(0x0100_0193) ^ u32::from(b));
    (hash.wrapping_mul(0x9E37_79B1) >> 16) as f32 * 360.0 / 65536.0
}

fn distance(n: &Network) -> f32 {
    ((NEAR - n.signal as f32) / (NEAR - FAR)).clamp(0.0, 1.0) * 0.80 + 0.14
}

pub fn draw(app: &mut App, ui: &mut Ui, mut r: Rect) {
    let p = ui.p;
    let mut all = app.wifi.channels.found.clone().and_then(Result::ok).unwrap_or_default();
    all.sort_by_key(|n| (!n.own, std::cmp::Reverse(n.signal)));
    let side = r.left((r.w - 14.0) * 0.58);
    r.left(14.0);
    ui.card(side);
    let radius = (side.h / 2.0 - 26.0).min(side.w / 2.0 - 26.0).max(20.0);
    let (cx, cy) = (side.x + side.w / 2.0, side.y + side.h / 2.0);
    app.wifi.radar = rect(cx - radius - 2.0, cy - radius - 2.0, 2.0 * radius + 4.0, 2.0 * radius + 4.0);
    let area = app.wifi.radar.inset(-40.0).overlap(side.inset(1.0));
    app.wifi.radar = area;
    ui.c.fill(area, p.card);
    ui.c.disc(cx, cy, radius, lerp(p.card, p.bg, 0.8));
    let hand = (app.now % TURN) as f32 / TURN as f32 * 360.0;
    // The trail behind the hand
    const SLICES: usize = 14;
    for i in 0..SLICES {
        let k = (1.0 - (i as f32 + 0.5) / SLICES as f32).powi(2);
        let color = lerp(lerp(p.card, p.bg, 0.8), p.accent, 0.26 * k);
        ui.c.wedge(cx, cy, 0.0, radius, hand - 4.0 * (i as f32 + 0.5), 2.2, color);
    }
    let line = lerp(p.card, p.accent, 0.28);
    for k in [0.33, 0.66, 1.0] {
        ui.c.arc(cx, cy, radius * k, 1.0, 0.0, 360.0, line);
    }
    let hair = 1.0 / ui.c.scale;
    ui.c.fill(rect(cx - radius, cy, 2.0 * radius, hair), line);
    ui.c.fill(rect(cx, cy - radius, hair, 2.0 * radius), line);
    let (sin, cos) = hand.to_radians().sin_cos();
    ui.c.polyline(&[(cx, cy), (cx + radius * sin, cy - radius * cos)], 2.0, p.accent);
    ui.c.disc(cx, cy, 5.0, p.accent);
    let mut used: Vec<Rect> = Vec::new();
    for n in all.iter().take(MOST) {
        let turn = bearing(n);
        let (sin, cos) = turn.to_radians().sin_cos();
        let d = radius * distance(n);
        let (x, y) = (cx + d * sin, cy - d * cos);
        // Bright when the hand has just passed
        let since = (hand - turn).rem_euclid(360.0) / 360.0;
        let color = lerp(p.card, ink(ui, n), 0.45 + 0.55 * (1.0 - since).powi(2));
        let size = if n.own { 7.0 } else { 4.5 };
        ui.c.disc(x, y, size, color);
        let w = (ui.c.measure(name(n), Font::Small) + 6.0).min(130.0);
        let left = (x - w / 2.0).min(area.right() - w).max(area.x);
        let spot = rect(left, y + size + 1.0, w, 17.0);
        let free = |u: &Rect| spot.overlap(*u).w <= 0.0 || spot.overlap(*u).h <= 0.0;
        if used.iter().all(free) && spot.bottom() < area.bottom() {
            let text = if n.own { p.accent } else { lerp(p.card, p.text, 0.55 + 0.45 * (1.0 - since)) };
            ui.center(spot, name(n), Font::Small, text);
            used.push(spot);
        }
    }

    ui.card(r);
    let mut b = r.pad(18.0, 14.0);
    let title = format!("{} ({})", t!("Çevredeki ağlar", "Networks around here"), all.len());
    ui.text(b.top(28.0), &title, Font::Title, p.text);
    let foot = t!(
        "Ortaya yakın olanın sinyali güçlü, yönler temsili.",
        "The closer to the middle, the stronger. The directions are not real."
    );
    let h = ui.c.paragraph_height(b.w, foot, Font::Small);
    ui.c.paragraph(b.take_bottom(h), foot, Font::Small, p.dim);
    b.take_bottom(8.0);
    if all.is_empty() {
        return ui.center(b, t!("Çevredeki ağlar aranıyor…", "Looking for networks around here…"), Font::Body, p.dim);
    }
    const ROW: f32 = 32.0;
    ui.scroll(id("radar", 0), b, ROW * all.len() as f32, |ui, mut r| {
        for n in &all {
            let mut row = r.top(ROW);
            ui.c.disc(row.x + 5.0, row.y + ROW / 2.0, 4.0, ink(ui, n));
            row.left(18.0);
            ui.right(row.take_right(66.0), &format!("{} dBm", n.signal), Font::Small, p.dim);
            ui.right(row.take_right(62.0), n.band().name(), Font::Small, p.dim);
            row.take_right(8.0);
            let (font, color) = if n.own { (Font::Strong, p.accent) } else { (Font::Body, p.text) };
            ui.text(row, name(n), font, color);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::channels::Band;
    use crate::net::channels::tests::network;

    #[test]
    fn strong_networks_are_in_the_middle() {
        let at = |signal| distance(&network("A", 36, Band::Five, 80, signal));
        assert!(at(-30) < at(-50) && at(-50) < at(-80));
        assert!(at(0) >= 0.14 && at(-200) <= 0.95);
        let turns: Vec<f32> = (0..64u8)
            .map(|i| Network { address: [4, 0, 0, 0, 0, i], ..network("", 1, Band::Two, 20, -60) })
            .map(|n| bearing(&n))
            .collect();
        assert!(turns.iter().all(|t| (0.0..360.0).contains(t)));
        // Spread over all sides
        assert!((0..4).all(|q| turns.iter().filter(|t| (**t / 90.0) as usize == q).count() > 6), "{turns:?}");
    }
}
