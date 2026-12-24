//! The antenna compass measures the signal while the antenna is turned in four
//! directions, and finds the best one. The time comes from outside, so it can be tested without a clock.

/// How long it measures in each direction, ms.
pub const DIR_MS: u64 = 10_000;
/// The first values after a turn do not count: the driver reports them late.
const SETTLE_MS: u64 = 2_500;
/// A smaller difference between two directions is noise, dB.
pub const NOTICEABLE_DB: f32 = 2.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reading {
    pub sum: i64,
    pub n: u32,
    pub min: i32,
    pub max: i32,
}

impl Reading {
    fn add(&mut self, dbm: i32) {
        if self.n == 0 {
            (self.min, self.max) = (dbm, dbm);
        }
        self.min = self.min.min(dbm);
        self.max = self.max.max(dbm);
        self.sum += dbm as i64;
        self.n += 1;
    }

    pub fn average(&self) -> Option<f32> {
        (self.n > 0).then_some(self.sum as f32 / self.n as f32)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Stage {
    #[default]
    Idle,
    /// Waiting for the user to turn the antenna this way
    Turn(usize),
    /// Measuring this direction, since when
    Measure(usize, u64),
    Done,
}

/// Clockwise: front, right, back, left.
#[derive(Clone, Debug, Default)]
pub struct Compass {
    pub stage: Stage,
    pub dirs: [Reading; 4],
}

impl Compass {
    pub fn start(&mut self) {
        *self = Compass { stage: Stage::Turn(0), dirs: Default::default() };
    }

    pub fn cancel(&mut self) {
        *self = Compass::default();
    }

    /// The user turned the antenna; start measuring.
    pub fn ready(&mut self, now: u64) {
        if let Stage::Turn(d) = self.stage {
            self.dirs[d] = Reading::default();
            self.stage = Stage::Measure(d, now);
        }
    }

    /// A new value. `true` if this changed the stage.
    pub fn feed(&mut self, now: u64, dbm: Option<i32>) -> bool {
        let Stage::Measure(d, since) = self.stage else { return false };
        let passed = now.saturating_sub(since);
        if let Some(v) = dbm
            && passed >= SETTLE_MS
        {
            self.dirs[d].add(v);
        }
        // If the connection is gone, wait for at least one value.
        if passed < DIR_MS || self.dirs[d].n == 0 {
            return false;
        }
        self.stage = if d < 3 { Stage::Turn(d + 1) } else { Stage::Done };
        true
    }

    pub fn progress(&self, now: u64) -> f32 {
        match self.stage {
            Stage::Measure(_, since) => (now.saturating_sub(since) as f32 / DIR_MS as f32).min(1.0),
            _ => 0.0,
        }
    }

    /// The best direction, and how much better it is than the worst (dB).
    pub fn best(&self) -> Option<(usize, f32)> {
        let avg: Vec<(usize, f32)> =
            self.dirs.iter().enumerate().filter_map(|(i, r)| Some((i, r.average()?))).collect();
        let best = avg.iter().copied().reduce(|a, b| if b.1 > a.1 { b } else { a })?;
        let worst = avg.iter().map(|a| a.1).fold(f32::INFINITY, f32::min);
        Some((best.0, best.1 - worst))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quality {
    Excellent,
    Good,
    Fair,
    Weak,
    Bad,
}

pub fn quality(dbm: f32) -> Quality {
    match dbm {
        v if v > -50.0 => Quality::Excellent,
        v if v > -60.0 => Quality::Good,
        v if v > -70.0 => Quality::Fair,
        v if v > -80.0 => Quality::Weak,
        _ => Quality::Bad,
    }
}

/// How full the gauge is: empty at -90 dBm, full at -30 dBm.
pub fn fill(dbm: f32) -> f32 {
    ((dbm + 90.0) / 60.0).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_run_finds_the_best_direction() {
        let mut c = Compass::default();
        assert!(!c.feed(0, Some(-50)), "başlamadan ölçüm sayılmaz");
        c.start();
        let signal = [-60, -48, -55, -71];
        let mut now = 1000;
        for (d, dbm) in signal.into_iter().enumerate() {
            assert_eq!(c.stage, Stage::Turn(d));
            assert!(!c.feed(now, Some(-10)), "çevirirken ölçülmez");
            c.ready(now);
            // The misleading value from right after the turn must not count.
            assert!(!c.feed(now + 100, Some(-20)));
            let mut t = now + SETTLE_MS;
            while !c.feed(t, Some(dbm)) {
                t += 250;
            }
            assert_eq!(t, now + DIR_MS);
            now = t + 3000;
        }
        assert_eq!(c.stage, Stage::Done);
        let (best, gain) = c.best().unwrap();
        assert_eq!((best, gain), (1, 23.0));
        assert_eq!(c.dirs[1].average(), Some(-48.0));
        assert_eq!((c.dirs[3].min, c.dirs[3].max), (-71, -71));
    }

    #[test]
    fn waits_when_the_link_drops() {
        let mut c = Compass::default();
        c.start();
        c.ready(0);
        assert!(!c.feed(DIR_MS + 5000, None));
        assert_eq!(c.stage, Stage::Measure(0, 0));
        assert!(c.feed(DIR_MS + 6000, Some(-70)));
        c.cancel();
        assert_eq!((c.stage, c.best()), (Stage::Idle, None));
    }

    #[test]
    fn quality_bands() {
        assert_eq!(quality(-40.0), Quality::Excellent);
        assert_eq!(quality(-55.0), Quality::Good);
        assert_eq!(quality(-65.0), Quality::Fair);
        assert_eq!(quality(-75.0), Quality::Weak);
        assert_eq!(quality(-88.0), Quality::Bad);
        assert_eq!((fill(-100.0), fill(-60.0), fill(-10.0)), (0.0, 0.5, 1.0));
    }
}
