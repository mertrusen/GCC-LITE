//! How fast is the connection? Loads data from Cloudflare's speed test and sends
//! some back, over several connections at once.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::http::{Client, NetError};

pub const SERVER: &str = "speed.cloudflare.com";
const LINES: usize = 6;
/// The time decides when a direction is done. These only stop a line that is far
/// faster than usual.
const DOWN_MAX: u64 = 1_300_000_000;
const UP_MAX: u64 = 700_000_000;
/// Bytes of one request. The server refuses 100 MB and more.
const DOWN_SIZE: u32 = 90_000_000;
const UP_SIZE: u32 = 25_000_000;
/// The connections speed up at first; that does not count, s.
const WARM_UP: f32 = 2.0;
/// Every speed is an average of this time, s
const WINDOW: f32 = 1.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Stage {
    #[default]
    Down,
    Up,
    Done,
}

impl Stage {
    /// How long it is measured, s
    pub fn seconds(self) -> f32 {
        if self == Stage::Down { 10.0 } else { 8.0 }
    }
}

#[derive(Clone, Default, Debug)]
pub struct Progress {
    pub stage: Stage,
    pub down: Option<f32>,
    pub up: Option<f32>,
    /// Seconds and Mbit/s, down and up
    pub curves: [Vec<(f32, f32)>; 2],
    /// 0 to 1 of this direction
    pub part: f32,
    /// Bytes in both directions
    pub used: u64,
    pub error: Option<NetError>,
}

pub struct Test {
    state: Arc<Mutex<Progress>>,
    stop: Arc<AtomicBool>,
}

impl Test {
    pub fn start() -> Test {
        let t = Test { state: Default::default(), stop: Default::default() };
        let (state, stop) = (t.state.clone(), t.stop.clone());
        let set = move |f: &dyn Fn(&mut Progress)| f(&mut state.lock().unwrap_or_else(|e| e.into_inner()));
        let failed = set.clone();
        let spawned = std::thread::Builder::new().name("speed".into()).stack_size(256 * 1024).spawn(move || {
            for stage in [Stage::Down, Stage::Up] {
                set(&|p| (p.stage, p.part) = (stage, 0.0));
                match measure(stage, &stop, &set) {
                    Ok(v) if stage == Stage::Down => set(&|p| p.down = Some(v)),
                    Ok(v) => set(&|p| p.up = Some(v)),
                    Err(e) => {
                        set(&|p| p.error = Some(e));
                        break;
                    }
                }
            }
            set(&|p| p.stage = Stage::Done);
        });
        if spawned.is_err() {
            failed(&|p| (p.stage, p.error) = (Stage::Done, Some(NetError::BadData)));
        }
        t
    }

    pub fn progress(&self) -> Progress {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl Drop for Test {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Takes a change of the progress.
type Report<'a> = dyn Fn(&dyn Fn(&mut Progress)) + 'a;

fn measure(stage: Stage, stop: &AtomicBool, set: &Report) -> Result<f32, NetError> {
    let down = stage == Stage::Down;
    let limit = if down { DOWN_MAX } else { UP_MAX };
    let bytes = Arc::new(AtomicU64::new(0));
    let end = Arc::new(AtomicBool::new(false));
    let error = Arc::new(Mutex::new(None));
    for _ in 0..LINES {
        let (bytes, end, error) = (bytes.clone(), end.clone(), error.clone());
        let _ = std::thread::Builder::new().name("speed".into()).stack_size(256 * 1024).spawn(move || {
            let go = |n: usize| {
                bytes.fetch_add(n as u64, Ordering::Relaxed);
                !end.load(Ordering::Relaxed)
            };
            let run = || {
                let client = Client::new(SERVER)?;
                let mut size = if down { DOWN_SIZE } else { UP_SIZE };
                while go(0) {
                    let sent = if down {
                        client.download(&format!("/__down?bytes={size}"), go)
                    } else {
                        client.upload("/__up", size, go)
                    };
                    if let Err(e) = sent {
                        size = smaller(size, e, bytes.load(Ordering::Relaxed) > 0).ok_or(e)?;
                        std::thread::sleep(Duration::from_millis(200));
                    }
                }
                Ok(())
            };
            if let Err(e) = run() {
                *error.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
            }
        });
    }
    let begin = Instant::now();
    let mut samples = vec![(0.0f32, 0u64)];
    let mut first = None;
    let mut now = 0.0;
    loop {
        std::thread::sleep(Duration::from_millis(50));
        let n = bytes.load(Ordering::Relaxed);
        // The time to connect does not count either.
        let start = *first.get_or_insert_with(Instant::now);
        if n == 0 {
            first = None;
            let failed = *error.lock().unwrap_or_else(|e| e.into_inner());
            if failed.is_some() || begin.elapsed() > Duration::from_secs(12) || stop.load(Ordering::Relaxed) {
                end.store(true, Ordering::Relaxed);
                return Err(failed.unwrap_or(NetError::Offline(12002)));
            }
            continue;
        }
        let t = start.elapsed().as_secs_f32();
        samples.push((t, n));
        // Data arrives in bursts, the line is steadier than that.
        now += (rate(&samples, t - WINDOW) - now) * 0.25;
        let part = (t / stage.seconds()).max(n as f32 / limit as f32).min(1.0);
        set(&|p| {
            p.part = part;
            p.curves[usize::from(!down)].push((t, now));
        });
        if part >= 1.0 || stop.load(Ordering::Relaxed) {
            end.store(true, Ordering::Relaxed);
            set(&|p| p.used += n);
            // A very fast line reaches the limit before it has warmed up.
            return Ok(rate(&samples, WARM_UP.min(t / 2.0)));
        }
    }
}

/// The size to go on with after an error. The server may refuse large requests, or
/// many of them, but still take small ones.
fn smaller(size: u32, e: NetError, worked: bool) -> Option<u32> {
    let refused = matches!(e, NetError::Status(_));
    ((refused || worked) && size >= 1_000_000).then_some(size / 4)
}

/// Mbit/s from a time on until the last sample
fn rate(samples: &[(f32, u64)], from: f32) -> f32 {
    let (Some(last), Some(first)) = (samples.last(), samples.iter().find(|s| s.0 >= from)) else { return 0.0 };
    let first = if first.0 < last.0 { first } else { &samples[samples.len().saturating_sub(2)] };
    let s = last.0 - first.0;
    if s < 0.01 { 0.0 } else { (last.1 - first.1) as f32 * 8.0 / 1e6 / s }
}

/// What holds the speed back
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Limit {
    /// The line of the provider
    Line,
    Wifi,
    Cable,
}

/// `link` is what the adapter reports, Mbit/s. Over the air about 60 percent of
/// that arrive at best, over a cable nearly everything.
pub fn limit(down: f32, link: u32, wired: bool) -> Option<Limit> {
    let link = link as f32;
    match wired {
        _ if link < 1.0 => None,
        true => Some(if down > 0.80 * link { Limit::Cable } else { Limit::Line }),
        false => Some(if down > 0.40 * link { Limit::Wifi } else { Limit::Line }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_from_samples() {
        // 12.5 MB each second are 100 Mbit/s; the slow start is left out.
        let s: Vec<(f32, u64)> =
            (0..=60).map(|i| (i as f32 / 10.0, 1_250_000 * u64::from((i as u32).saturating_sub(10)))).collect();
        assert!((rate(&s, 1.2) - 100.0).abs() < 0.5);
        assert!(rate(&s, 0.0) < 90.0);
        assert!((rate(&s, 6.0) - 100.0).abs() < 0.5, "at least the last two");
        assert_eq!((rate(&[], 0.0), rate(&s[..1], 0.0)), (0.0, 0.0));
    }

    #[test]
    fn a_refused_size_is_not_the_end() {
        let refused = NetError::Status(403);
        let mut sizes = vec![DOWN_SIZE];
        while let Some(s) = smaller(sizes[sizes.len() - 1], refused, false) {
            sizes.push(s);
        }
        assert_eq!(sizes, [90_000_000, 22_500_000, 5_625_000, 1_406_250, 351_562]);
        // Without a connection a smaller size does not help.
        assert_eq!(smaller(DOWN_SIZE, NetError::Offline(12007), false), None);
        assert_eq!(smaller(DOWN_SIZE, NetError::Offline(12030), true), Some(DOWN_SIZE / 4));
    }

    #[test]
    fn what_is_slow() {
        assert_eq!(limit(95.0, 2401, false), Some(Limit::Line));
        assert_eq!(limit(95.0, 144, false), Some(Limit::Wifi));
        assert_eq!(limit(94.0, 100, true), Some(Limit::Cable));
        assert_eq!(limit(94.0, 1000, true), Some(Limit::Line));
        assert_eq!(limit(94.0, 0, false), None);
    }

    /// `cargo test -- --ignored --nocapture speed_here`: uses up to 2 GB
    #[test]
    #[ignore = "uses the internet"]
    fn speed_here() {
        let t = Test::start();
        while t.progress().stage != Stage::Done {
            std::thread::sleep(Duration::from_millis(100));
        }
        let p = t.progress();
        println!("{:?} {:?} {:?} {} MB", p.down, p.up, p.error, p.used / 1_000_000);
        for c in &p.curves {
            let line: Vec<String> = c.iter().step_by(5).map(|(t, v)| format!("{t:.1}:{v:.0}")).collect();
            println!("{} points: {}", c.len(), line.join(" "));
        }
        assert!(p.error.is_none() && p.down.unwrap() > 1.0 && p.up.unwrap() > 1.0);
    }
}
