//! Fan curves of the older controllers.
//!
//! They know one slope from the start point on and up to three temperatures
//! where the slope changes. That is less than the seven points a user can draw,
//! so [`Bent::fit`] looks for the closest curve that is never below the drawn
//! one: a fan may run slightly faster than asked for, but not slower.

use super::curve::{Curve, Point, power};
use super::sio::assemble;

/// Changes of slope a controller can store.
pub(super) const BENDS: usize = 3;
/// The slope fields have seven bits.
const STEEPEST: i32 = 127;

/// Slopes are in 1/8 power steps per degree.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Bent {
    /// Below this temperature the power stays the same
    pub start: Point,
    pub slope: u8,
    /// Temperature and change of slope from there on
    pub bends: Vec<(u8, i32)>,
    /// From this temperature on the fan runs at full speed
    pub full: u8,
}

impl Bent {
    /// Power the controller applies at a temperature.
    pub fn at(&self, t: u8) -> u8 {
        if t >= self.full {
            return 255;
        }
        let part = |from: u8, slope: i32| slope * t.saturating_sub(from) as i32;
        let extra: i32 = self.bends.iter().map(|&(from, change)| part(from, change)).sum();
        ((self.start.pwm as i32 * 8 + part(self.start.t, self.slope as i32) + extra) / 8).clamp(0, 255) as u8
    }

    pub fn curve(&self) -> Curve {
        let mut pts = vec![self.start];
        pts.extend(self.bends.iter().map(|&(t, _)| Point { t, pwm: self.at(t) }));
        // The controller jumps to full speed at the end; show the way up to it.
        if self.full > self.start.t + 1 {
            pts.push(Point { t: self.full - 1, pwm: self.at(self.full - 1) });
        }
        assemble(pts, self.full)
    }

    /// `points` rise in temperature and end where full speed begins.
    pub fn fit(points: &[Point]) -> Bent {
        let mut p = points.to_vec();
        if p.len() > 2 {
            // A jump at the start would be too steep: begin to rise earlier.
            let rise = (p[1].pwm as i32 - p[0].pwm as i32).max(0) * 8;
            let degrees = ((rise + STEEPEST - 1) / STEEPEST) as u8;
            p[0].t = p[0].t.min(p[1].t.saturating_sub(degrees));
        }
        let inner = 1..p.len() - 1;
        let mut best: Option<(u32, Bent)> = None;
        for set in 0u32..1 << inner.len() {
            if set.count_ones() as usize > BENDS {
                continue;
            }
            let corners: Vec<usize> = inner.clone().filter(|i| set & 1 << (i - 1) != 0).collect();
            let b = Bent::through(&p, p[0].pwm, &corners);
            if let Some(e) = b.excess(&p)
                && best.as_ref().is_none_or(|(least, _)| e < *least)
            {
                best = Some((e, b));
            }
        }
        best.map_or_else(|| Bent::above(&p), |(_, b)| b)
    }

    /// Straight lines through the chosen points. Slopes are rounded up, and each
    /// one starts from the power really reached, so rounding does not add up.
    fn through(p: &[Point], start: u8, corners: &[usize]) -> Bent {
        let end = p.len() - 1;
        let mut b = Bent { start: Point { t: p[0].t, pwm: start }, slope: 0, bends: Vec::new(), full: p[end].t };
        let (mut slope, mut t, mut v) = (0, p[0].t, start as i32 * 8);
        for (k, &to) in corners.iter().chain([&end]).enumerate() {
            let dt = (p[to].t - t).max(1) as i32;
            let s = (((p[to].pwm as i32 * 8 - v).max(0) + dt - 1) / dt).min(STEEPEST);
            if k == 0 {
                b.slope = s as u8;
            } else {
                b.bends.push((t, s - slope));
            }
            (slope, v, t) = (s, v + s * dt, p[to].t);
        }
        b
    }

    /// How far the result is above the drawn curve, or `None` if it is below
    /// it anywhere. Past the last inner point full speed is near anyway.
    fn excess(&self, p: &[Point]) -> Option<u32> {
        let mut sum = 0;
        for t in p[0].t..=p[p.len() - 2].t {
            let (have, want) = (self.at(t), power(p, t as f32));
            if have.saturating_add(1) < want {
                return None;
            }
            sum += have.saturating_sub(want) as u32;
        }
        Some(sum)
    }

    /// For curves too steep to follow: one straight line above every point.
    fn above(all: &[Point]) -> Bent {
        let p = &all[..all.len() - 1];
        let eighths = |i: usize| p[i].pwm as i32 * 8;
        let dt = |i: usize| (p[i].t - p[0].t) as i32;
        let start = (0..p.len()).map(|i| eighths(i) - STEEPEST * dt(i)).max().unwrap_or(0);
        let start = ((start + 7) / 8).clamp(p[0].pwm as i32, 255);
        let slope = (1..p.len()).map(|i| ((eighths(i) - start * 8).max(0) + dt(i) - 1) / dt(i)).max().unwrap_or(0);
        let mut b = Bent::through(all, start as u8, &[]);
        b.slope = b.slope.max(slope.min(STEEPEST) as u8);
        b
    }
}

/// Sign and size, as the registers store a change of slope.
pub(super) fn sign_size(change: i32) -> (bool, u8) {
    (change < 0, change.unsigned_abs().min(STEEPEST as u32) as u8)
}

#[cfg(test)]
mod tests {
    use super::super::curve::{FanCfg, POINTS, Preset, Role, STOP_MAX, STOP_MIN};
    use super::*;

    fn curve(p: [(u8, u8); POINTS]) -> Curve {
        Curve(p.map(|(t, pwm)| Point { t, pwm }))
    }

    /// Never slower than drawn, at any temperature.
    fn check(c: &Curve) -> i32 {
        let b = Bent::fit(&c.0);
        assert!(b.bends.len() <= BENDS);
        assert!(b.bends.iter().all(|&(t, d)| t < b.full && d.abs() <= STEEPEST));
        let mut most = 0;
        for t in 0..c.0[POINTS - 2].t {
            let (have, want) = (b.at(t) as i32, c.at(t as f32) as i32);
            assert!(have + 1 >= want, "{t} °C: {have} < {want} in {c:?}");
            most = most.max(have - want);
        }
        assert_eq!(b.at(c.0[POINTS - 1].t), 255);
        most
    }

    #[test]
    fn presets_stay_close_and_are_never_slower() {
        for role in [Role::Cpu, Role::Pump, Role::Case, Role::Board] {
            for preset in Preset::ALL {
                let most = check(&Curve::preset(preset, role));
                assert!(most <= 13, "{preset:?} {role:?}: {most} steps above");
            }
        }
    }

    #[test]
    fn difficult_curves_are_never_slower() {
        check(&curve([(0, 0), (1, 200), (2, 201), (40, 202), (41, 250), (42, 251), (95, 255)]));
        check(&curve([(30, 0), (31, 1), (32, 2), (33, 3), (34, 4), (35, 240), (36, 255)]));
        check(&curve([(10, 0), (20, 90), (30, 90), (40, 180), (50, 180), (60, 250), (70, 255)]));
        check(&curve([(35, 0), (49, 0), (64, 0), (87, 0), (91, 0), (94, 0), (95, 255)]));
        check(&Curve::full());
        check(&Curve::flat(40));
        // Many shapes from a simple repeatable generator.
        let mut seed = 12345u32;
        let mut next = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) % n
        };
        for _ in 0..3000 {
            let mut c = Curve::full();
            let (mut t, mut pwm) = (next(40), next(120));
            for p in &mut c.0 {
                *p = Point { t: t as u8, pwm: pwm.min(255) as u8 };
                t += 1 + next(9);
                pwm += next(60);
            }
            c.sanitize(0);
            check(&c);
        }
    }

    #[test]
    fn a_fan_can_stand_still_until_it_gets_warm() {
        for preset in Preset::ALL {
            let curve = Curve::preset(preset, Role::Case);
            for limit in STOP_MIN..=STOP_MAX {
                let b = Bent::fit(&FanCfg { source: 0, hyst: 3, curve, stop: Some(limit) }.points());
                assert_eq!(b.at(limit - 17), 0, "{preset:?}, limit {limit}");
                for t in limit..curve.0[POINTS - 2].t {
                    let (have, want) = (b.at(t) as i32, curve.at(t as f32) as i32);
                    assert!((-1..=30).contains(&(have - want)), "{preset:?}, limit {limit}, {t} °C: {have} / {want}");
                }
            }
        }
    }

    #[test]
    fn a_curve_the_controller_can_store_comes_back() {
        let b = Bent { start: Point { t: 30, pwm: 80 }, slope: 8, bends: vec![(50, 8), (70, -4)], full: 85 };
        assert_eq!((b.at(20), b.at(30), b.at(40), b.at(50), b.at(60), b.at(70)), (80, 80, 90, 100, 120, 140));
        assert_eq!(b.at(80), 155);
        let again = Bent::fit(&b.curve().0);
        for t in 0..84 {
            assert!(again.at(t).abs_diff(b.at(t)) <= 1, "{t}");
        }
        assert_eq!(sign_size(-4), (true, 4));
        assert_eq!(sign_size(9), (false, 9));
    }
}
