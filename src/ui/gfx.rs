//! A drawing surface in software.
//!
//! Shapes are painted straight into memory with smooth edges, text is drawn by GDI.
//! Direct2D and OpenGL are left out on purpose: the libraries of the graphics
//! driver alone take tens of megabytes.

use std::cell::Cell;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateDIBSection,
    CreateFontW, DEFAULT_CHARSET, DEFAULT_PITCH, DEFAULT_QUALITY, DIB_RGB_COLORS, DT_CALCRECT, DT_CENTER,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_TOP, DT_VCENTER, DT_WORDBREAK, DeleteDC,
    DeleteObject, DrawTextW, FW_NORMAL, FW_SEMIBOLD, GdiFlush, GetTextExtentPoint32W, HBITMAP, HDC, HFONT, HGDIOBJ,
    OUT_DEFAULT_PRECIS, SRCCOPY, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};

use crate::win::wide;

/// A rectangle in logical units, before scaling.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub const fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

impl Rect {
    pub fn right(self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(self) -> f32 {
        self.y + self.h
    }
    pub fn center(self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub fn inset(self, d: f32) -> Rect {
        self.pad(d, d)
    }
    pub fn pad(self, dx: f32, dy: f32) -> Rect {
        rect(self.x + dx, self.y + dy, (self.w - 2.0 * dx).max(0.0), (self.h - 2.0 * dy).max(0.0))
    }
    /// Cuts a strip of height `h` off the top and keeps the rest.
    pub fn top(&mut self, h: f32) -> Rect {
        let h = h.min(self.h);
        let r = rect(self.x, self.y, self.w, h);
        self.y += h;
        self.h -= h;
        r
    }
    pub fn left(&mut self, w: f32) -> Rect {
        let w = w.min(self.w);
        let r = rect(self.x, self.y, w, self.h);
        self.x += w;
        self.w -= w;
        r
    }
    pub fn take_right(&mut self, w: f32) -> Rect {
        let w = w.min(self.w);
        self.w -= w;
        rect(self.x + self.w, self.y, w, self.h)
    }
    pub fn gap(&mut self, d: f32) {
        self.top(d);
    }
    pub fn overlap(self, o: Rect) -> Rect {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        rect(x, y, (self.right().min(o.right()) - x).max(0.0), (self.bottom().min(o.bottom()) - y).max(0.0))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Font {
    Small,
    Body,
    Strong,
    Title,
    Heading,
    Huge,
    Icon,
    IconLarge,
}

const FONTS: [(f32, bool, bool); 8] = [
    // size, bold, icon
    (12.0, false, false),
    (13.5, false, false),
    (13.5, true, false),
    (15.0, true, false),
    (22.0, true, false),
    (34.0, true, false),
    (16.0, false, true),
    (26.0, false, true),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Align {
    Left,
    Center,
    Right,
}

pub struct Canvas {
    pub width: i32,
    pub height: i32,
    /// Scale of the screen; 1.0 = 100 %
    pub scale: f32,
    dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    bits: *mut u32,
    fonts: [HFONT; 8],
    old_font: HGDIOBJ,
    /// Where shapes may be painted, pixels
    clip: (i32, i32, i32, i32),
    /// Limit while only a part is drawn again
    base: Option<Rect>,
    gdi_pending: Cell<bool>,
}

#[inline]
fn mix(dst: u32, src: u32, a: u32) -> u32 {
    let b = 256 - a;
    let rb = (dst & 0xFF00FF) * b + (src & 0xFF00FF) * a;
    let g = (dst & 0x00FF00) * b + (src & 0x00FF00) * a;
    (rb >> 8 & 0xFF00FF) | (g >> 8 & 0x00FF00)
}

/// Mixes two colours; the first one at `t` 0.
pub fn lerp(a: u32, b: u32, t: f32) -> u32 {
    mix(a, b, (t.clamp(0.0, 1.0) * 256.0) as u32)
}

#[inline]
fn cover(d: f32) -> u32 {
    ((0.5 - d).clamp(0.0, 1.0) * 256.0) as u32
}

impl Canvas {
    pub fn new(width: i32, height: i32, scale: f32) -> Option<Canvas> {
        let (width, height) = (width.max(1), height.max(1));
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                DeleteDC(dc);
                return None;
            }
            let old_bitmap = SelectObject(dc, bitmap);
            SetBkMode(dc, TRANSPARENT as i32);
            let fonts = FONTS.map(|(size, bold, icon)| {
                let face = if icon {
                    icon_face()
                } else if bold {
                    "Segoe UI Semibold"
                } else {
                    "Segoe UI"
                };
                let face = wide(face);
                CreateFontW(
                    -(size * scale).round() as i32,
                    0,
                    0,
                    0,
                    if bold { FW_SEMIBOLD } else { FW_NORMAL } as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET as u32,
                    OUT_DEFAULT_PRECIS as u32,
                    CLIP_DEFAULT_PRECIS as u32,
                    DEFAULT_QUALITY as u32,
                    DEFAULT_PITCH as u32,
                    face.as_ptr(),
                )
            });
            let old_font = SelectObject(dc, fonts[Font::Body as usize]);
            Some(Canvas {
                width,
                height,
                scale,
                dc,
                bitmap,
                old_bitmap,
                bits: bits.cast(),
                fonts,
                old_font,
                clip: (0, 0, width, height),
                base: None,
                gdi_pending: Cell::new(false),
            })
        }
    }

    /// Copies the surface to the window.
    pub fn present(&self, target: HDC) {
        unsafe { BitBlt(target, 0, 0, self.width, self.height, self.dc, 0, 0, SRCCOPY) };
    }

    pub fn pixels(&mut self) -> &mut [u32] {
        if self.gdi_pending.replace(false) {
            unsafe { GdiFlush() };
        }
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.width * self.height) as usize) }
    }

    /// Limits everything that is drawn from now on to one part; `None` lifts that.
    pub fn set_base(&mut self, r: Option<Rect>) {
        self.base = r;
        self.set_clip(None);
    }

    /// Limits shapes to an area. Text outside of it is skipped.
    pub fn set_clip(&mut self, r: Option<Rect>) {
        let r = match (r, self.base) {
            (Some(r), Some(b)) => Some(r.overlap(b)),
            (r, b) => r.or(b),
        };
        self.clip = match r {
            None => (0, 0, self.width, self.height),
            Some(r) => {
                let (x0, y0, x1, y1) = self.device(r);
                (x0.max(0), y0.max(0), x1.min(self.width), y1.min(self.height))
            }
        };
        unsafe {
            use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, SelectClipRgn};
            let (x0, y0, x1, y1) = self.clip;
            let region = CreateRectRgn(x0, y0, x1.max(x0), y1.max(y0));
            SelectClipRgn(self.dc, region);
            DeleteObject(region);
        }
    }

    /// Rounds to whole pixels, so that edges stay sharp.
    fn device(&self, r: Rect) -> (i32, i32, i32, i32) {
        let s = self.scale;
        (
            (r.x * s).round() as i32,
            (r.y * s).round() as i32,
            (r.right() * s).round() as i32,
            (r.bottom() * s).round() as i32,
        )
    }

    // ------------------------------------------------------------ shapes

    pub fn clear(&mut self, color: u32) {
        let all = rect(0.0, 0.0, self.width as f32 / self.scale, self.height as f32 / self.scale);
        self.fill(all, color);
    }

    pub fn fill(&mut self, r: Rect, color: u32) {
        let (x0, y0, x1, y1) = self.device(r);
        let (cx0, cy0, cx1, cy1) = self.clip;
        let (x0, x1) = (x0.max(cx0) as usize, x1.min(cx1).max(0) as usize);
        let w = self.width as usize;
        let px = self.pixels();
        if x0 < x1 {
            for y in y0.max(cy0)..y1.min(cy1) {
                px[y as usize * w + x0..y as usize * w + x1].fill(color);
            }
        }
    }

    pub fn round(&mut self, r: Rect, radius: f32, color: u32) {
        self.round_with(r, radius, 1.0, |_, _| color);
    }

    pub fn round_alpha(&mut self, r: Rect, radius: f32, color: u32, alpha: f32) {
        self.round_with(r, radius, alpha, |_, _| color);
    }

    /// A rounded rectangle that changes its colour from left to right.
    pub fn round_gradient(&mut self, r: Rect, radius: f32, a: u32, b: u32) {
        let (x0, _, x1, _) = self.device(r);
        let span = (x1 - x0).max(1) as f32;
        self.round_with(r, radius, 1.0, move |x, _| lerp(a, b, (x - x0) as f32 / span));
    }

    /// Fills a rounded rectangle with the colours of a function.
    pub fn round_with(&mut self, r: Rect, radius: f32, alpha: f32, paint: impl Fn(i32, i32) -> u32) {
        let (x0, y0, x1, y1) = self.device(r);
        let rad = (radius * self.scale).min((x1 - x0) as f32 / 2.0).min((y1 - y0) as f32 / 2.0).max(0.0);
        let (cx0, cy0, cx1, cy1) = self.clip;
        let full = (alpha.clamp(0.0, 1.0) * 256.0) as u32;
        let w = self.width as usize;
        let edge = rad.ceil() as i32;
        let px = self.pixels();
        for y in y0.max(cy0)..y1.min(cy1) {
            let fy = y as f32 + 0.5;
            let dy = (y0 as f32 + rad - fy).max(fy - (y1 as f32 - rad)).max(0.0);
            let row = &mut px[y as usize * w..(y as usize + 1) * w];
            for x in x0.max(cx0)..x1.min(cx1) {
                let mut a = full;
                if dy > 0.0 && (x < x0 + edge || x >= x1 - edge) {
                    let fx = x as f32 + 0.5;
                    let dx = (x0 as f32 + rad - fx).max(fx - (x1 as f32 - rad)).max(0.0);
                    a = (a * cover((dx * dx + dy * dy).sqrt() - rad)) >> 8;
                }
                if a > 0 {
                    let p = &mut row[x as usize];
                    let c = paint(x, y);
                    *p = if a >= 256 { c } else { mix(*p, c, a) };
                }
            }
        }
    }

    /// A card with a border.
    pub fn card(&mut self, r: Rect, radius: f32, fill: u32, border: u32) {
        self.round(r, radius, border);
        let line = 1.0f32.max(self.scale.floor()) / self.scale;
        self.round(r.inset(line), radius - line, fill);
    }

    /// Repairs the lower corners of a card after something was painted over them.
    pub fn corners(&mut self, r: Rect, radius: f32, border: u32, outside: u32) {
        let (x0, _, x1, y1) = self.device(r);
        let (rad, line) = (radius * self.scale, 1.0f32.max(self.scale.floor()));
        let n = rad.ceil() as i32;
        let cy = y1 as f32 - rad;
        for (x, cx) in [(x0, x0 as f32 + rad), (x1 - n, x1 as f32 - rad)] {
            let b = (x, y1 - n, x + n, y1);
            let d = move |x: f32, y: f32| long(x - cx, y - cy) - rad;
            self.shade(b, border, |x, y| (d(x, y) + line / 2.0).abs() - line / 2.0);
            self.shade(b, outside, |x, y| -d(x, y));
        }
    }

    /// A rounded frame.
    pub fn frame(&mut self, r: Rect, radius: f32, thick: f32, color: u32) {
        let (x0, y0, x1, y1) = self.device(r);
        let rad = (radius * self.scale).max(0.0);
        let t = (thick * self.scale).max(1.0);
        let (hx, hy) = ((x1 - x0) as f32 / 2.0, (y1 - y0) as f32 / 2.0);
        let (mx, my) = (x0 as f32 + hx, y0 as f32 + hy);
        self.shade((x0, y0, x1, y1), color, |x, y| {
            let qx = ((x - mx).abs() - hx + rad).max(0.0);
            let qy = ((y - my).abs() - hy + rad).max(0.0);
            let inside = ((x - mx).abs() - hx).max((y - my).abs() - hy).min(0.0);
            let d = if qx > 0.0 && qy > 0.0 { (qx * qx + qy * qy).sqrt() - rad } else { inside };
            (d + t / 2.0).abs() - t / 2.0
        });
    }

    /// Paints where the distance (in pixels) is below zero.
    fn shade(&mut self, b: (i32, i32, i32, i32), color: u32, dist: impl Fn(f32, f32) -> f32) {
        let (cx0, cy0, cx1, cy1) = self.clip;
        let w = self.width as usize;
        let px = self.pixels();
        for y in b.1.max(cy0)..b.3.min(cy1) {
            let row = &mut px[y as usize * w..(y as usize + 1) * w];
            for x in b.0.max(cx0)..b.2.min(cx1) {
                let a = cover(dist(x as f32 + 0.5, y as f32 + 0.5));
                if a > 0 {
                    let p = &mut row[x as usize];
                    *p = mix(*p, color, a);
                }
            }
        }
    }

    pub fn disc(&mut self, cx: f32, cy: f32, r: f32, color: u32) {
        let (cx, cy, r) = (cx * self.scale, cy * self.scale, r * self.scale);
        self.shade(around(cx, cy, r), color, |x, y| long(x - cx, y - cy) - r);
    }

    /// An arc with round ends. Degrees clockwise, 0 is at the top.
    pub fn arc(&mut self, cx: f32, cy: f32, r: f32, thick: f32, from: f32, to: f32, color: u32) {
        if to <= from {
            return;
        }
        let s = self.scale;
        let (cx, cy, r, half) = (cx * s, cy * s, r * s, thick * s / 2.0);
        let end = |deg: f32| {
            let a = deg.to_radians();
            (cx + r * a.sin(), cy - r * a.cos())
        };
        let (a, b) = (end(from), end(to));
        let (sweep, start) = (to - from, from.rem_euclid(360.0));
        self.ring_band(cx, cy, r - half, r + half, |x, y, d| {
            let angle = after(bearing(x - cx, y - cy), start);
            let e = if angle <= sweep {
                (d - r).abs() - half
            } else {
                long(x - a.0, y - a.1).min(long(x - b.0, y - b.1)) - half
            };
            (color, cover(e))
        });
    }

    /// An arc that shines onto what is around it. `paint` gives the colour at an
    /// angle, `reach` is how far the light goes and `strength` how bright it is.
    pub fn glow_arc(
        &mut self,
        cx: f32,
        cy: f32,
        r: f32,
        thick: f32,
        (from, to): (f32, f32),
        reach: f32,
        strength: f32,
        paint: impl Fn(f32) -> u32,
    ) {
        let s = self.scale;
        let (cx, cy, r, half, reach) = (cx * s, cy * s, r * s, thick * s / 2.0, reach * s);
        let end = |deg: f32| {
            let a = deg.to_radians();
            (cx + r * a.sin(), cy - r * a.cos())
        };
        let (a, b) = (end(from), end(to));
        let (sweep, start) = ((to - from).max(0.0), from.rem_euclid(360.0));
        let outer = half + reach;
        self.ring_band(cx, cy, r - outer, r + outer, |x, y, d| {
            let angle = after(bearing(x - cx, y - cy), start);
            let (e, along) = if angle <= sweep {
                ((d - r).abs() - half, angle)
            } else {
                let (first, last) = (long(x - a.0, y - a.1), long(x - b.0, y - b.1));
                (first.min(last) - half, if first < last { 0.0 } else { sweep })
            };
            let light = (1.0 - e.max(0.0) / reach).max(0.0).powi(2) * strength;
            (paint(from + along), cover(e).max((light * 256.0) as u32))
        });
    }

    /// A soft light that fades towards `r`.
    pub fn glow(&mut self, cx: f32, cy: f32, r: f32, color: u32, strength: f32) {
        let s = self.scale;
        let (cx, cy, r) = (cx * s, cy * s, r * s);
        // Further out it is weaker than one step of the colours.
        let seen = r * (1.0 - (1.0 / (strength * 256.0).max(1.0)).sqrt());
        self.ring_band(cx, cy, 0.0, seen, |_, _, d| {
            let k = (1.0 - d / r).max(0.0);
            (color, (k * k * strength * 256.0) as u32)
        });
    }

    /// A piece of a ring around the angle `mid`, `half` to both sides (below 90°).
    pub fn wedge(&mut self, cx: f32, cy: f32, inner: f32, outer: f32, mid: f32, half: f32, color: u32) {
        let s = self.scale;
        let (cx, cy, r0, r1) = (cx * s, cy * s, inner * s, outer * s);
        let (sm, cm) = mid.to_radians().sin_cos();
        let (sh, ch) = half.to_radians().sin_cos();
        self.ring_band(cx, cy, r0, r1, |x, y, d| {
            // The axes of the piece: `along` its middle line, `side` across it.
            let (dx, dy) = (x - cx, y - cy);
            let along = dx * sm - dy * cm;
            let side = (dx * cm + dy * sm).abs();
            (color, cover((d - r1).max(r0 - d).max(side * ch - along * sh)))
        });
    }

    /// Paints the pixels between two radii. Those outside are skipped before the
    /// square root is taken.
    fn ring_band(&mut self, cx: f32, cy: f32, r0: f32, r1: f32, paint: impl Fn(f32, f32, f32) -> (u32, u32)) {
        let (cx0, cy0, cx1, cy1) = self.clip;
        let b = around(cx, cy, r1);
        let (lo, hi) = ((r0 - 1.0).max(0.0).powi(2), (r1 + 1.0).powi(2));
        let w = self.width as usize;
        let px = self.pixels();
        for y in b.1.max(cy0)..b.3.min(cy1) {
            let fy = y as f32 + 0.5;
            let row = &mut px[y as usize * w..(y as usize + 1) * w];
            for x in b.0.max(cx0)..b.2.min(cx1) {
                let fx = x as f32 + 0.5;
                let d2 = (fx - cx).powi(2) + (fy - cy).powi(2);
                if d2 < lo || d2 > hi {
                    continue;
                }
                let (color, a) = paint(fx, fy, d2.sqrt());
                if a > 0 {
                    let p = &mut row[x as usize];
                    *p = mix(*p, color, a);
                }
            }
        }
    }

    /// A line through all points. All pieces share one mask, so that no pixel is
    /// painted twice where they meet.
    pub fn polyline(&mut self, pts: &[(f32, f32)], thick: f32, color: u32) {
        let s = self.scale;
        let half = thick * s / 2.0;
        let p: Vec<(f32, f32)> = pts.iter().map(|&(x, y)| (x * s, y * s)).collect();
        if p.len() < 2 {
            return;
        }
        let (cx0, cy0, cx1, cy1) = self.clip;
        let bound = |pts: &[(f32, f32)]| {
            let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for &(x, y) in pts {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            }
            let m = half + 1.0;
            (
                ((x0 - m) as i32).max(cx0),
                ((y0 - m) as i32).max(cy0),
                ((x1 + m).ceil() as i32).min(cx1),
                ((y1 + m).ceil() as i32).min(cy1),
            )
        };
        let (bx0, by0, bx1, by1) = bound(&p);
        if bx1 <= bx0 || by1 <= by0 {
            return;
        }
        let bw = (bx1 - bx0) as usize;
        let mut mask = vec![0u8; bw * (by1 - by0) as usize];
        for seg in p.windows(2) {
            let (a, b) = (seg[0], seg[1]);
            let (vx, vy) = (b.0 - a.0, b.1 - a.1);
            let len2 = (vx * vx + vy * vy).max(1e-6);
            let (x0, y0, x1, y1) = bound(seg);
            for y in y0..y1 {
                for x in x0..x1 {
                    let (px, py) = (x as f32 + 0.5 - a.0, y as f32 + 0.5 - a.1);
                    let t = ((px * vx + py * vy) / len2).clamp(0.0, 1.0);
                    let c = cover(long(px - t * vx, py - t * vy) - half).min(255) as u8;
                    let m = &mut mask[(y - by0) as usize * bw + (x - bx0) as usize];
                    *m = (*m).max(c);
                }
            }
        }
        let w = self.width as usize;
        let px = self.pixels();
        for y in by0..by1 {
            let src = &mask[(y - by0) as usize * bw..][..bw];
            let dst = &mut px[y as usize * w + bx0 as usize..][..bw];
            for (d, &m) in dst.iter_mut().zip(src) {
                if m > 0 {
                    *d = mix(*d, color, m as u32 + (m >> 7) as u32);
                }
            }
        }
    }

    /// Fills the space below a line with a colour that fades downwards. It fades from
    /// the highest point; if every column faded on its own there would be stripes.
    pub fn area(&mut self, pts: &[(f32, f32)], bottom: f32, color: u32, alpha: f32) {
        let s = self.scale;
        let (cx0, cy0, cx1, cy1) = self.clip;
        let base = (bottom * s).round() as i32;
        let highest = pts.iter().fold(f32::MAX, |a, p| a.min(p.1)) * s;
        let slope = 0.75 / (base as f32 - highest).max(1.0);
        let w = self.width as usize;
        let px = self.pixels();
        for seg in pts.windows(2) {
            let ((ax, ay), (bx, by)) = ((seg[0].0 * s, seg[0].1 * s), (seg[1].0 * s, seg[1].1 * s));
            for x in (ax.round() as i32).max(cx0)..(bx.round() as i32).min(cx1) {
                let t = ((x as f32 + 0.5 - ax) / (bx - ax).max(1e-3)).clamp(0.0, 1.0);
                let top = ay + (by - ay) * t;
                for y in (top as i32).max(cy0)..base.min(cy1) {
                    let k = (0.25 + (base - y) as f32 * slope).min(1.0);
                    let a = (k * alpha * 256.0) as u32;
                    let p = &mut px[y as usize * w + x as usize];
                    *p = mix(*p, color, a);
                }
            }
        }
    }

    /// Paints a shape around a point. `paint` gets the place in units of `r`
    /// and returns the distance to the outline, in the same units, and a colour.
    fn shape(&mut self, cx: f32, cy: f32, r: f32, paint: impl Fn(f32, f32) -> (f32, u32)) {
        let s = self.scale;
        let (cx, cy, r) = (cx * s, cy * s, r * s);
        let (cx0, cy0, cx1, cy1) = self.clip;
        let bounds = around(cx, cy, r);
        let w = self.width as usize;
        let px = self.pixels();
        for y in bounds.1.max(cy0)..bounds.3.min(cy1) {
            for x in bounds.0.max(cx0)..bounds.2.min(cx1) {
                let (d, color) = paint((x as f32 + 0.5 - cx) / r, (y as f32 + 0.5 - cy) / r);
                let c = cover(d * r);
                if c > 0 {
                    let p = &mut px[y as usize * w + x as usize];
                    *p = mix(*p, color, c);
                }
            }
        }
    }

    /// A fan with four blades.
    pub fn propeller(&mut self, cx: f32, cy: f32, r: f32, color: u32) {
        let step = std::f32::consts::FRAC_PI_2;
        self.shape(cx, cy, r, |u, v| {
            let d = long(u, v);
            let t = ((d - 0.12) / 0.85).clamp(0.0, 1.0);
            let half = 0.56 * (1.0 - (2.0 * t - 1.12).powi(2) / 1.28).max(0.0).sqrt() + 0.02;
            let off = (v.atan2(u) - (0.62 * t - 0.25) + step / 2.0).rem_euclid(step) - step / 2.0;
            let blade = ((off.abs() - half) * d).max(d - 0.97).max(0.275 - d);
            (blade.min(d - 0.215), color)
        });
    }

    /// The logo: a fan inside an RGB ring that is open like a G. The same
    /// shapes are in tools/icon.py.
    pub fn logo(&mut self, cx: f32, cy: f32, r: f32, ink: u32) {
        const RING: [u32; 4] = [0xFF_5CA8, 0x8B_5CFF, 0x38_80FF, 0x2D_E2C8];
        const FIRST: f32 = 52.0;
        const LAST: f32 = 352.0;
        let end = |deg: f32| (0.85 * deg.to_radians().cos(), -0.85 * deg.to_radians().sin());
        let ends = [end(FIRST), end(LAST)];
        self.shape(cx, cy, r, |u, v| {
            let deg = (-v).atan2(u).to_degrees().rem_euclid(360.0);
            let middle = (LAST + FIRST + 360.0) / 2.0 - 360.0;
            let (d, along) = if (FIRST..=LAST).contains(&deg) {
                ((long(u, v) - 0.85).abs(), (deg - FIRST) / (LAST - FIRST))
            } else {
                let d = ends.iter().map(|e| long(u - e.0, v - e.1)).fold(f32::MAX, f32::min);
                (d, if deg > LAST || deg < middle { 1.0 } else { 0.0 })
            };
            let at = (along * 3.0).min(2.999);
            (d - 0.145, lerp(RING[at as usize], RING[at as usize + 1], at.fract()))
        });
        self.propeller(cx, cy, r * 0.585, ink);
    }

    // ------------------------------------------------------------ text

    fn select(&self, font: Font) {
        unsafe { SelectObject(self.dc, self.fonts[font as usize]) };
    }

    fn draw_text(&self, r: Rect, s: &str, font: Font, color: u32, flags: u32) {
        if s.is_empty() {
            return;
        }
        let (x0, y0, x1, y1) = self.device(r);
        // Outside of the clip there is no need to ask GDI.
        if x1 <= self.clip.0 || x0 >= self.clip.2 || y1 <= self.clip.1 || y0 >= self.clip.3 {
            return;
        }
        let mut b = RECT { left: x0, top: y0, right: x1, bottom: y1 };
        let u: Vec<u16> = s.encode_utf16().collect();
        self.select(font);
        unsafe {
            SetTextColor(self.dc, color >> 16 & 0xFF | color & 0xFF00 | (color & 0xFF) << 16);
            DrawTextW(self.dc, u.as_ptr(), u.len() as i32, &mut b, flags | DT_NOPREFIX);
        }
        self.gdi_pending.set(true);
    }

    /// One line of text, shortened with three dots if it does not fit.
    pub fn text(&self, r: Rect, s: &str, font: Font, color: u32, align: Align) {
        let a = match align {
            Align::Left => DT_LEFT,
            Align::Center => DT_CENTER,
            Align::Right => DT_RIGHT,
        };
        self.draw_text(r, s, font, color, a | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
    }

    /// Text with line breaks. Returns its height.
    pub fn paragraph(&self, r: Rect, s: &str, font: Font, color: u32) -> f32 {
        let h = self.paragraph_height(r.w, s, font);
        self.draw_text(rect(r.x, r.y, r.w, h.max(r.h)), s, font, color, DT_LEFT | DT_TOP | DT_WORDBREAK);
        h
    }

    pub fn paragraph_height(&self, width: f32, s: &str, font: Font) -> f32 {
        // An empty slice has no valid address, and GDI may read even at length zero.
        if s.is_empty() {
            return 0.0;
        }
        let u: Vec<u16> = s.encode_utf16().collect();
        let mut b = RECT { left: 0, top: 0, right: (width * self.scale).round() as i32, bottom: 0 };
        self.select(font);
        unsafe {
            DrawTextW(self.dc, u.as_ptr(), u.len() as i32, &mut b, DT_LEFT | DT_WORDBREAK | DT_NOPREFIX | DT_CALCRECT)
        };
        b.bottom as f32 / self.scale
    }

    pub fn measure(&self, s: &str, font: Font) -> f32 {
        if s.is_empty() {
            return 0.0;
        }
        let u: Vec<u16> = s.encode_utf16().collect();
        let mut size = SIZE { cx: 0, cy: 0 };
        self.select(font);
        unsafe { GetTextExtentPoint32W(self.dc, u.as_ptr(), u.len() as i32, &mut size) };
        size.cx as f32 / self.scale
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old_font);
            SelectObject(self.dc, self.old_bitmap);
            for f in self.fonts {
                DeleteObject(f);
            }
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

/// Length of a vector. `hypot` guards against overflow and is much slower.
fn long(dx: f32, dy: f32) -> f32 {
    (dx * dx + dy * dy).sqrt()
}

/// Direction in degrees, clockwise from the top. Within 0.02° of `atan2`, at a
/// fraction of the time.
fn bearing(dx: f32, dy: f32) -> f32 {
    let (x, y) = (dx.abs(), dy.abs());
    let k = x.min(y) / x.max(y).max(1e-6);
    let s = k * k;
    let near = (((-0.046_496_475 * s + 0.159_314_22) * s - 0.327_622_76) * s * k + k).to_degrees();
    let steep = if x > y { 90.0 - near } else { near };
    let half = if dy > 0.0 { 180.0 - steep } else { steep };
    if dx < 0.0 { 360.0 - half } else { half }
}

/// How far `deg` lies behind `start`, both from 0 to 360.
fn after(deg: f32, start: f32) -> f32 {
    if deg < start { deg - start + 360.0 } else { deg - start }
}

fn around(cx: f32, cy: f32, r: f32) -> (i32, i32, i32, i32) {
    ((cx - r - 1.0) as i32, (cy - r - 1.0) as i32, (cx + r + 2.0) as i32, (cy + r + 2.0) as i32)
}

/// Segoe Fluent Icons on Windows 11, Segoe MDL2 Assets on Windows 10.
fn icon_face() -> &'static str {
    use std::sync::OnceLock;
    static FACE: OnceLock<&str> = OnceLock::new();
    FACE.get_or_init(|| {
        let key = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts";
        let fluent = crate::win::reg_text(crate::win::Root::Machine, key, "Segoe Fluent Icons (TrueType)", 0);
        if fluent.is_some() { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" }
    })
}

/// Whether the icons that came with Windows 11 are there.
pub fn new_icons() -> bool {
    icon_face() == "Segoe Fluent Icons"
}

/// 0xRRGGBB from hue (0–360), saturation and brightness (0–1).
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
    fn fast_angles_are_good_enough() {
        for i in 0..7200 {
            let deg = i as f32 / 20.0;
            let (s, c) = deg.to_radians().sin_cos();
            for r in [0.3, 62.0, 900.0] {
                let off = (bearing(s * r, -c * r) - deg).abs();
                assert!(off.min(360.0 - off) < 0.02, "{deg}: {off}");
            }
        }
        assert_eq!(
            [bearing(0.0, -1.0), bearing(1.0, 0.0), bearing(0.0, 1.0), bearing(-1.0, 0.0)],
            [0.0, 90.0, 180.0, 270.0]
        );
        assert!(bearing(0.0, 0.0).is_finite());
        assert_eq!((after(10.0, 350.0), after(350.0, 10.0), after(5.0, 5.0)), (20.0, 340.0, 0.0));
    }

    #[test]
    fn mixing_is_exact_at_the_ends() {
        for (a, b) in [(0x000000, 0xFFFFFF), (0x123456, 0xFEDCBA), (0xFFFFFF, 0)] {
            assert_eq!(mix(a, b, 0), a);
            assert_eq!(mix(a, b, 256), b);
        }
    }

    #[test]
    fn hsv_round_trip() {
        for c in [0xFF0000, 0x00FF00, 0x0000FF, 0xFFFFFF, 0x000000, 0x20C8FF, 0x808080, 0xFF5A00] {
            let (h, s, v) = to_hsv(c);
            assert_eq!(hsv(h, s, v), c, "{c:06X}");
        }
        assert_eq!(hsv(360.0, 1.0, 1.0), 0xFF0000);
    }

    #[test]
    fn drawing_outside_the_surface_is_harmless() {
        let mut c = Canvas::new(60, 40, 1.5).unwrap();
        c.clear(0x101010);
        c.round(rect(-50.0, -50.0, 500.0, 500.0), 20.0, 0x202020);
        c.disc(-5.0, 100.0, 30.0, 0xFF0000);
        c.arc(20.0, 10.0, 60.0, 8.0, -130.0, 130.0, 0x00FF00);
        c.glow_arc(20.0, 10.0, 60.0, 8.0, (-130.0, 130.0), 9.0, 0.5, |_| 0x00FF00);
        c.glow_arc(20.0, 10.0, 5.0, 4.0, (-130.0, -130.0), 9.0, 0.5, |_| 0x00FF00);
        c.glow(-5.0, 60.0, 80.0, 0xFF0000, 0.5);
        c.wedge(20.0, 10.0, 5.0, 90.0, 40.0, 30.0, 0x00FF00);
        c.polyline(&[(-100.0, -10.0), (10.0, 10.0), (300.0, 90.0)], 3.0, 0xFFFFFF);
        c.area(&[(-10.0, 5.0), (90.0, 20.0)], 60.0, 0x0000FF, 0.4);
        c.frame(rect(-10.0, 5.0, 90.0, 90.0), 6.0, 2.0, 0xFFFFFF);
        c.logo(20.0, 12.0, 40.0, 0x2DE2C8);
        c.text(rect(-20.0, -5.0, 200.0, 20.0), "Şıkğüö", Font::Heading, 0xFFFFFF, Align::Left);
        c.set_clip(Some(rect(500.0, 500.0, 10.0, 10.0)));
        c.fill(rect(0.0, 0.0, 60.0, 40.0), 0xFFFFFF);
        c.polyline(&[(0.0, 0.0), (50.0, 50.0)], 2.0, 0xFFFFFF);
        assert_eq!(c.pixels().len(), 2400);
    }

    #[test]
    fn empty_text_is_harmless() {
        let c = Canvas::new(60, 40, 1.0).unwrap();
        assert_eq!(c.measure("", Font::Body), 0.0);
        assert_eq!(c.paragraph_height(50.0, "", Font::Body), 0.0);
        c.paragraph(rect(0.0, 0.0, 50.0, 20.0), "", Font::Body, 0);
        c.text(rect(0.0, 0.0, 50.0, 20.0), "", Font::Body, 0, Align::Left);
        assert!(c.measure("a", Font::Body) > 0.0 && c.paragraph_height(50.0, "a", Font::Body) > 0.0);
    }

    #[test]
    fn wedges_point_where_they_should() {
        let mut c = Canvas::new(200, 200, 1.0).unwrap();
        for (mid, x, y) in [(0.0, 100, 30), (90.0, 170, 100), (180.0, 100, 170), (270.0, 30, 100)] {
            c.clear(0);
            c.wedge(100.0, 100.0, 40.0, 90.0, mid, 43.0, 0xFFFFFF);
            c.arc(100.0, 100.0, 95.0, 4.0, mid - 20.0, mid + 20.0, 0xFF0000);
            let lit = |c: &mut Canvas, x: usize, y: usize| c.pixels()[y * 200 + x] == 0xFFFFFF;
            for (ox, oy) in [(100, 30), (170, 100), (100, 170), (30, 100)] {
                assert_eq!(lit(&mut c, ox, oy), (ox, oy) == (x, y), "{mid}° ({ox},{oy})");
            }
            assert!(!lit(&mut c, 100, 100), "ortası boş kalmalı");
        }
    }

    #[test]
    fn solid_fill_covers_every_pixel() {
        let mut c = Canvas::new(20, 10, 1.0).unwrap();
        c.clear(0);
        c.fill(rect(0.0, 0.0, 20.0, 10.0), 0xABCDEF);
        assert!(c.pixels().iter().all(|&p| p == 0xABCDEF));
    }
}
