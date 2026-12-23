//! A fan curve: power against temperature.
//!
//! It has seven points. Left of the first the fan runs at a constant speed, and at
//! the last it always reaches full power. That is just what the chips can do on
//! their own, so the program does not have to keep running once the curve is
//! written.

/// Number of points of a curve.
pub const POINTS: usize = 7;
/// Full power is reached at this temperature at the latest.
pub const MAX_FULL_TEMP: u8 = 95;
const FULL: u8 = 255;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Point {
    /// Temperature, °C
    pub t: u8,
    /// Power, 0–255
    pub pwm: u8,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Curve(pub [Point; POINTS]);

/// Ready-made curves.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Preset {
    Silent,
    Normal,
    Performance,
    Full,
}

impl Preset {
    pub const ALL: [Preset; 4] = [Preset::Silent, Preset::Normal, Preset::Performance, Preset::Full];
}

/// What a fan is for decides the lowest power it may get.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    /// CPU fan
    Cpu,
    /// Pump, or a header that can have one
    Pump,
    /// Case fan
    Case,
    /// Small fan that cools a part of the board, such as the chipset
    Board,
}

impl Role {
    /// Lowest power a fan with this role may get.
    pub fn floor(self) -> u8 {
        match self {
            Role::Cpu | Role::Board => percent(20),
            Role::Pump => percent(60),
            Role::Case => 0,
        }
    }

    /// The setting, raised to what is safe for this role.
    pub fn secure(self, mut cfg: FanCfg) -> FanCfg {
        cfg.curve.sanitize(self.floor());
        if self != Role::Case {
            cfg.stop = None;
        }
        cfg
    }
}

/// Percent to the scale from 0 to 255.
pub const fn percent(p: u8) -> u8 {
    ((p as u16 * 255 + 50) / 100) as u8
}

/// 0–255 to rounded percent.
pub const fn to_percent(pwm: u8) -> u8 {
    ((pwm as u16 * 100 + 127) / 255) as u8
}

impl Curve {
    /// Full power at any temperature.
    pub fn full() -> Curve {
        let mut c = Curve([Point { t: 0, pwm: FULL }; POINTS]);
        for (i, p) in c.0.iter_mut().enumerate() {
            p.t = 20 + 10 * i as u8;
        }
        c
    }

    /// The same power at any temperature, full power only at the very end.
    pub fn flat(pwm: u8) -> Curve {
        let mut c = Curve::full();
        for p in &mut c.0[..POINTS - 1] {
            p.pwm = pwm;
        }
        c.0[POINTS - 1].t = MAX_FULL_TEMP;
        c
    }

    pub fn preset(preset: Preset, role: Role) -> Curve {
        let table: [(u8, u8); POINTS] = match (preset, role) {
            (Preset::Full, _) => return Curve::full(),
            (Preset::Silent, Role::Pump) => [(30, 65), (40, 65), (50, 70), (60, 75), (70, 85), (78, 95), (85, 100)],
            (Preset::Normal, Role::Pump) => [(30, 80), (40, 80), (50, 85), (60, 90), (68, 95), (75, 100), (80, 100)],
            (Preset::Performance, Role::Pump) => {
                [(30, 100), (40, 100), (50, 100), (55, 100), (60, 100), (65, 100), (70, 100)]
            }
            (Preset::Silent, Role::Cpu) => [(35, 20), (50, 25), (60, 32), (70, 45), (78, 62), (84, 80), (90, 100)],
            (Preset::Normal, Role::Cpu) => [(30, 25), (45, 30), (55, 38), (65, 50), (74, 68), (80, 84), (85, 100)],
            (Preset::Performance, Role::Cpu) => [(30, 40), (40, 48), (50, 58), (60, 70), (68, 82), (74, 92), (80, 100)],
            (Preset::Silent, Role::Case | Role::Board) => {
                [(35, 20), (45, 22), (55, 28), (65, 40), (74, 58), (82, 78), (90, 100)]
            }
            (Preset::Normal, Role::Case | Role::Board) => {
                [(30, 30), (42, 35), (52, 42), (62, 54), (71, 70), (78, 85), (85, 100)]
            }
            (Preset::Performance, Role::Case | Role::Board) => {
                [(30, 50), (40, 56), (48, 64), (56, 74), (64, 84), (71, 93), (78, 100)]
            }
        };
        let mut c = Curve(table.map(|(t, p)| Point { t, pwm: percent(p) }));
        c.sanitize(role.floor());
        c
    }

    /// Makes the curve safe and possible for the hardware: temperatures rise, power
    /// never falls, the lowest power is kept, and the last point is full power.
    pub fn sanitize(&mut self, floor: u8) {
        let last = POINTS - 1;
        for i in 0..POINTS {
            // Leave at least one degree for each point on the right.
            let hi = MAX_FULL_TEMP - (last - i) as u8;
            let lo = if i == 0 { 0 } else { self.0[i - 1].t + 1 };
            self.0[i].t = self.0[i].t.clamp(lo, hi);
            let min = if i == 0 { floor } else { self.0[i - 1].pwm.max(floor) };
            self.0[i].pwm = self.0[i].pwm.max(min);
        }
        self.0[last].pwm = FULL;
    }

    #[cfg(test)]
    pub fn is_sane(&self, floor: u8) -> bool {
        let mut c = *self;
        c.sanitize(floor);
        c == *self
    }

    /// Moves a point. Others are pushed along where needed; the order never changes.
    pub fn move_point(&mut self, i: usize, t: i32, pwm: i32, floor: u8) {
        let last = POINTS - 1;
        let t = t.clamp(i as i32, MAX_FULL_TEMP as i32 - (last - i) as i32) as u8;
        let pwm = if i == last { FULL } else { pwm.clamp(floor as i32, FULL as i32) as u8 };
        self.0[i] = Point { t, pwm };
        for k in (0..i).rev() {
            self.0[k].t = self.0[k].t.min(self.0[k + 1].t - 1);
            self.0[k].pwm = self.0[k].pwm.min(pwm);
        }
        for k in i + 1..POINTS {
            self.0[k].t = self.0[k].t.max(self.0[k - 1].t + 1);
            self.0[k].pwm = self.0[k].pwm.max(pwm);
        }
        self.sanitize(floor);
    }

    /// Power at a temperature.
    pub fn at(&self, t: f32) -> u8 {
        power(&self.0, t)
    }

    /// Makes a curve of seven points from any number of them. That of the BIOS may
    /// have fewer or more.
    pub fn from_points(points: &[Point]) -> Curve {
        let mut v: Vec<Point> = points.to_vec();
        v.sort_by_key(|p| (p.t, p.pwm));
        v.dedup_by_key(|p| p.t);
        if v.is_empty() {
            return Curve::full();
        }
        while v.len() > POINTS {
            // Leave out the inner point that changes the shape the least.
            let k = (1..v.len() - 1).min_by(|&a, &b| bend(&v, a).total_cmp(&bend(&v, b))).unwrap_or(1);
            v.remove(k);
        }
        while v.len() < POINTS {
            // Add a point on the line, in the middle of the widest gap.
            let widest = (1..v.len()).max_by_key(|&i| v[i].t - v[i - 1].t).filter(|&i| v[i].t - v[i - 1].t >= 2);
            match widest {
                Some(i) => {
                    let (a, b) = (v[i - 1], v[i]);
                    let mid = Point {
                        t: (a.t as u16 + b.t as u16).div_ceil(2) as u8,
                        pwm: ((a.pwm as u16 + b.pwm as u16) / 2) as u8,
                    };
                    v.insert(i, mid);
                }
                None => {
                    let first = v[0];
                    if first.t > 0 {
                        v.insert(0, Point { t: first.t - 1, pwm: first.pwm });
                    } else {
                        let end = *v.last().unwrap();
                        v.push(Point { t: end.t.saturating_add(1), pwm: FULL });
                    }
                }
            }
        }
        let mut c = Curve(v.try_into().unwrap());
        c.sanitize(0);
        c
    }
}

/// Power at a temperature: constant up to the first point, straight lines in
/// between, full from the last one on.
pub fn power(p: &[Point], t: f32) -> u8 {
    if t < p[0].t as f32 || p.len() > 1 && t == p[0].t as f32 {
        return p[0].pwm;
    }
    for w in p.windows(2) {
        let (a, b) = (w[0], w[1]);
        if t < b.t as f32 {
            let k = (t - a.t as f32) / (b.t - a.t).max(1) as f32;
            return (a.pwm as f32 + k * (b.pwm as f32 - a.pwm as f32)).round() as u8;
        }
    }
    FULL
}

/// Distance of a point from the line between its neighbours.
fn bend(v: &[Point], i: usize) -> f32 {
    let (a, p, b) = (v[i - 1], v[i], v[i + 1]);
    let k = (p.t - a.t) as f32 / (b.t - a.t).max(1) as f32;
    (a.pwm as f32 + k * (b.pwm as f32 - a.pwm as f32) - p.pwm as f32).abs()
}

/// All settings of one fan.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FanCfg {
    /// Temperature input the fan follows
    pub source: u8,
    /// How much it has to cool down before the fan slows down, °C
    pub hyst: u8,
    pub curve: Curve,
    /// Below this temperature the fan gets no power, whatever the curve says
    pub stop: Option<u8>,
}

impl FanCfg {
    /// What the chip is given: the curve, or no power up to the limit and the
    /// curve from there on. The firmware of some boards can stop fans by itself,
    /// but it lets go of the fan to do so: many then run at full speed, and it
    /// does not always take them back.
    pub fn points(&self) -> Vec<Point> {
        let p = &self.curve.0;
        let Some(limit) = self.stop else { return p.to_vec() };
        let mut v =
            vec![Point { t: limit.saturating_sub(1), pwm: 0 }, Point { t: limit, pwm: self.curve.at(limit.into()) }];
        v.extend(p.iter().filter(|q| q.t > limit));
        v
    }

    /// Power at a temperature.
    pub fn power(&self, t: f32) -> u8 {
        power(&self.points(), t)
    }
}

pub const MAX_HYST: u8 = 15;
/// Limits for switching a fan off. Nothing gets hot at these temperatures.
pub const STOP_MIN: u8 = 25;
pub const STOP_MAX: u8 = 60;

#[cfg(test)]
mod tests {
    use super::*;

    fn curve(p: [(u8, u8); POINTS]) -> Curve {
        Curve(p.map(|(t, pwm)| Point { t, pwm }))
    }

    #[test]
    fn percent_round_trips() {
        for p in 0..=100 {
            assert_eq!(to_percent(percent(p)), p);
        }
        assert_eq!((percent(0), percent(100)), (0, 255));
    }

    #[test]
    fn presets_are_safe_and_ordered() {
        for role in [Role::Cpu, Role::Pump, Role::Case] {
            for preset in Preset::ALL {
                let c = Curve::preset(preset, role);
                assert!(c.is_sane(role.floor()), "{preset:?} {role:?}");
                assert_eq!(c.0[POINTS - 1].pwm, 255);
            }
            // A stronger preset must not be slower at any temperature.
            for t in 0..=100 {
                let v: Vec<u8> = Preset::ALL.iter().map(|&p| Curve::preset(p, role).at(t as f32)).collect();
                assert!(v.is_sorted(), "{role:?} {t} derece: {v:?}");
            }
        }
    }

    #[test]
    fn a_stopped_fan_follows_the_curve_from_the_limit_on() {
        for preset in Preset::ALL {
            let curve = Curve::preset(preset, Role::Case);
            for limit in STOP_MIN..=STOP_MAX {
                let cfg = FanCfg { source: 0, hyst: 3, curve, stop: Some(limit) };
                let p = cfg.points();
                assert!((2..=9).contains(&p.len()) && p.windows(2).all(|w| w[0].t < w[1].t), "{limit}: {p:?}");
                assert_eq!(p.last().unwrap().pwm, 255);
                for t in 0..=100u8 {
                    let want = if t < limit { 0 } else { curve.at(t.into()) };
                    assert!(cfg.power(t.into()).abs_diff(want) <= 1, "{preset:?}, limit {limit}, {t} °C");
                }
            }
        }
        let c = Curve::flat(80);
        assert_eq!(FanCfg { source: 0, hyst: 3, curve: c, stop: None }.points(), c.0);
    }

    #[test]
    fn sanitize_repairs_anything() {
        // Whatever a damaged settings file contains has to become safe.
        let mut seed = 12345u32;
        for _ in 0..20_000 {
            let mut next = || {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                (seed >> 16) as u8
            };
            let mut c = curve(std::array::from_fn(|_| (next(), next())));
            let floor = next() / 2;
            c.sanitize(floor);
            assert!(c.is_sane(floor));
            assert!(c.0.windows(2).all(|w| w[0].t < w[1].t && w[0].pwm <= w[1].pwm));
            assert!(c.0[0].pwm >= floor);
            assert_eq!(c.0[POINTS - 1].pwm, 255);
            assert!(c.0[POINTS - 1].t <= MAX_FULL_TEMP);
        }
    }

    #[test]
    fn moving_a_point_keeps_order() {
        let base = Curve::preset(Preset::Normal, Role::Case);
        for i in 0..POINTS {
            for t in (-20..140).step_by(7) {
                for pwm in (-30..300).step_by(11) {
                    let mut c = base;
                    c.move_point(i, t, pwm, 0);
                    assert!(c.is_sane(0), "nokta {i} -> {t},{pwm}: {c:?}");
                }
            }
        }
        let mut c = base;
        c.move_point(3, 60, 200, 0);
        assert_eq!(c.0[3], Point { t: 60, pwm: 200 });
    }

    #[test]
    fn interpolates_like_the_chip() {
        let c = curve([(20, 64), (40, 64), (50, 64), (65, 90), (75, 128), (80, 181), (85, 255)]);
        assert_eq!(c.at(-5.0), 64);
        assert_eq!(c.at(47.0), 64);
        assert_eq!(c.at(70.0), 109);
        assert_eq!(c.at(85.0), 255);
        assert_eq!(c.at(110.0), 255);
    }

    #[test]
    fn resamples_to_seven_points() {
        let few = [Point { t: 30, pwm: 60 }, Point { t: 70, pwm: 255 }];
        let c = Curve::from_points(&few);
        assert!(c.is_sane(0));
        assert_eq!((c.0[0].t, c.0[6].t), (30, 70));
        for t in 30..70 {
            let want = 60.0 + (t - 30) as f32 / 40.0 * 195.0;
            assert!((c.at(t as f32) as f32 - want).abs() <= 3.0);
        }
        let many: Vec<Point> = (0..12).map(|i| Point { t: 20 + 6 * i, pwm: 40 + 18 * i }).collect();
        assert!(Curve::from_points(&many).is_sane(0));
        assert!(Curve::from_points(&[]).is_sane(0));
        assert!(Curve::from_points(&[Point { t: 0, pwm: 0 }]).is_sane(0));
        assert!(Curve::from_points(&[Point { t: 255, pwm: 9 }, Point { t: 254, pwm: 3 }]).is_sane(0));
    }
}
