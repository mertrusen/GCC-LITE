//! Colours as 0xRRGGBB, from and to hue, saturation and brightness.

/// Hue from 0 to 360, saturation and brightness from 0 to 1.
pub fn hsv(h: f32, s: f32, v: f32) -> u32 {
    let h = h.rem_euclid(360.0) / 60.0;
    let f = |n: f32| {
        let k = (n + h) % 6.0;
        let c = v - v * s * k.min(4.0 - k).clamp(0.0, 1.0);
        (c * 255.0).round() as u32
    };
    f(5.0) << 16 | f(3.0) << 8 | f(1.0)
}

pub fn to_hsv(rgb: u32) -> (f32, f32, f32) {
    let [_, r, g, b] = rgb.to_be_bytes().map(|c| c as f32 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h, if max == 0.0 { 0.0 } else { d / max }, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_round_trip() {
        for c in [0xFF0000, 0x00FF00, 0x0000FF, 0xFFFFFF, 0x000000, 0x20C8FF, 0x808080, 0xFF5A00] {
            let (h, s, v) = to_hsv(c);
            assert_eq!(hsv(h, s, v), c, "{c:06X}");
        }
        assert_eq!(hsv(360.0, 1.0, 1.0), 0xFF0000);
    }
}
