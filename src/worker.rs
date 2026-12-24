//! The only thread that talks to the hardware.
//!
//! A call into the BIOS can take some milliseconds and may have to wait for the locks
//! of other programs, so the interface never touches the hardware itself. Commands
//! come through a channel, results are published in `State`.

use std::collections::{BTreeSet, VecDeque};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::hw::board::{FANS, Labels, TEMPS};
use crate::hw::curve::FanCfg;
use crate::hw::fan::{Hardware, Sample};
use crate::hw::rgb::{Effect, Light, Zone};
use crate::hw::{Hw, HwError};
use crate::lights::{Engine, Job};

/// History shown in the graphs, seconds.
pub const HISTORY: usize = 120;
/// The temperature of the processor in a [`Sample`]
pub use crate::hw::curve::PROCESSOR;
/// How long the Find button lasts. The chip changes speeds slowly (by up to 25 RPM a
/// second), so it takes this long to hear a difference.
pub const BOOST_SECS: u64 = 15;

pub enum Cmd {
    /// Time between two rounds of measurements (ms); 0 stops them
    Poll(u64),
    /// Measure once
    Once,
    /// Measure the memory modules too, while somebody looks at them
    Modules(bool),
    /// New settings for some headers
    Fans(Vec<(usize, Change)>),
    Boost(usize),
    /// Give the fan at full speed its old setting before the time is over
    EndBoost,
    Lights(Vec<(Zone, Light)>),
    /// The computer goes to sleep: only lights that need nobody
    Rest,
    /// Apply saved settings and check for a while that they stay
    Apply(Box<Saved>),
    Quit,
}

/// What happens to one header when the profile changes.
pub enum Change {
    Set(FanCfg),
    /// Back to the registers from before this program
    Restore(Vec<u8>),
}

/// What to apply at the start and after sleep.
#[derive(Clone, Default)]
pub struct Saved {
    pub fans: [Option<FanCfg>; FANS],
    pub lights: Vec<(Zone, Light)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Status {
    #[default]
    Opening,
    Ready,
    Failed(HwError),
}

/// Result of the last command, shown as a short message.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Notice {
    FansApplied,
    FanFailed(HwError),
    LightFailed(HwError),
}

#[derive(Clone, Default)]
pub struct State {
    pub status: Status,
    pub labels: Option<&'static Labels>,
    pub chips: String,
    pub channels: Vec<usize>,
    /// What the BIOS says about the lights, see [`crate::hw::zones`]
    pub light_id: Option<u32>,
    /// Headers of this board that no chip answers for
    pub missing: usize,
    pub sources: [&'static [(u8, usize)]; FANS],
    pub fans: [Option<FanCfg>; FANS],
    /// Registers from the start, read before anything was written
    pub originals: [Option<Vec<u8>>; FANS],
    pub sample: Option<Sample>,
    /// How many samples there were so far
    pub samples: u32,
    /// °C of the warmest memory module
    pub module_temp: Option<f32>,
    pub history: VecDeque<[Option<i16>; TEMPS]>,
    /// The fan at full speed, and until when
    pub boost: Option<(usize, Instant)>,
    pub lights: Status,
    pub light_name: String,
    pub notice: Option<Notice>,
}

pub struct Worker {
    tx: Sender<Cmd>,
    state: Arc<Mutex<State>>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    /// If it is not a `gigabyte` board the hardware is never touched. `changed` is
    /// called after every change of the state.
    pub fn start(gigabyte: bool, elevated: bool, changed: impl Fn() + Send + Sync + 'static) -> Worker {
        let (tx, rx) = channel();
        let state = Arc::new(Mutex::new(State::default()));
        let shared = state.clone();
        let thread = std::thread::Builder::new()
            .name("donanim".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let open = move || match (gigabyte, elevated) {
                    (false, _) => Err(HwError::NoInterface),
                    (_, false) => Err(HwError::AccessDenied),
                    _ => Hardware::open(),
                };
                let mut l = Loop::new(shared, Arc::new(changed), Box::new(open));
                l.has_lights = gigabyte;
                l.run(&rx);
            })
            .ok();
        Worker { tx, state, thread }
    }

    pub fn send(&self, cmd: Cmd) {
        // Without a thread the command is dropped; the state already shows the error.
        let _ = self.tx.send(cmd);
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Gives the fan at full speed its old setting back and ends the thread.
    pub fn stop(&mut self) {
        let _ = self.tx.send(Cmd::Quit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Boost {
    ch: usize,
    raw: Vec<u8>,
    until: Instant,
}

/// Called after every change, by the thread for the lights too.
type Changed = dyn Fn() + Send + Sync;

struct Loop {
    state: Arc<Mutex<State>>,
    changed: Arc<Changed>,
    open: Box<dyn Fn() -> Hw<Hardware>>,
    hw: Option<Hardware>,
    /// Started with the first light
    lights: Option<Engine>,
    has_lights: bool,
    /// Zones whose colour follows the processor
    warm: BTreeSet<u8>,
    poll: Option<Duration>,
    next_poll: Instant,
    modules: bool,
    next_modules: Instant,
    boost: Option<Boost>,
    saved: [Option<FanCfg>; FANS],
    /// When the saved settings are checked again
    checks: Vec<Instant>,
    /// If the hardware was busy: when to try again, and how often
    retry: Option<(Instant, u8)>,
}

impl Loop {
    fn new(state: Arc<Mutex<State>>, changed: Arc<Changed>, open: Box<dyn Fn() -> Hw<Hardware>>) -> Loop {
        Loop {
            state,
            changed,
            open,
            hw: None,
            lights: None,
            has_lights: true,
            warm: BTreeSet::new(),
            poll: None,
            next_poll: Instant::now(),
            modules: false,
            next_modules: Instant::now(),
            boost: None,
            saved: [None; FANS],
            checks: Vec::new(),
            retry: None,
        }
    }

    fn update(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.state.lock().unwrap_or_else(|e| e.into_inner()));
        (self.changed)();
    }

    fn run(mut self, rx: &Receiver<Cmd>) {
        self.open_hardware(5);
        loop {
            let deadline = [
                self.poll.map(|_| self.next_poll),
                self.boost.as_ref().map(|b| b.until),
                self.checks.iter().min().copied(),
                self.retry.map(|r| r.0),
            ]
            .into_iter()
            .flatten()
            .min();
            let cmd = match deadline {
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(d) => rx.recv_timeout(d.saturating_duration_since(Instant::now())),
            };
            match cmd {
                Ok(Cmd::Quit) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(cmd) => self.handle(cmd),
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.tick();
        }
        self.end_boost();
    }

    fn open_hardware(&mut self, tries: u8) {
        match (self.open)() {
            Ok(hw) => {
                let channels = hw.channels();
                let mut fans = [None; FANS];
                let mut originals: [Option<Vec<u8>>; FANS] = Default::default();
                let mut sources: [&'static [(u8, usize)]; FANS] = [&[]; FANS];
                for &ch in &channels {
                    fans[ch] = hw.config(ch).ok();
                    originals[ch] = hw.snapshot(ch).ok();
                    sources[ch] = hw.sources(ch);
                }
                let sample = hw.sample().ok();
                self.update(|s| {
                    s.missing = hw.missing();
                    s.light_id = Some(hw.led).filter(|&id| id != 0);
                    s.status = Status::Ready;
                    s.labels = Some(hw.labels);
                    s.chips = hw.chip_names();
                    s.channels = channels;
                    s.sources = sources;
                    s.fans = fans;
                    s.originals = originals;
                    s.history.extend(sample.map(|x| x.temps));
                    s.sample = sample;
                });
                self.hw = Some(hw);
                self.retry = None;
            }
            Err(HwError::Busy) if tries > 0 => {
                self.retry = Some((Instant::now() + Duration::from_secs(2), tries - 1));
            }
            Err(e) => {
                self.retry = None;
                self.update(|s| s.status = Status::Failed(e));
            }
        }
    }

    fn handle(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Poll(0) => self.poll = None,
            Cmd::Poll(ms) => {
                self.poll = Some(Duration::from_millis(ms));
                self.next_poll = Instant::now();
            }
            Cmd::Once => self.measure(),
            Cmd::Modules(on) => {
                self.modules = on;
                self.next_modules = Instant::now();
            }
            Cmd::Fans(jobs) => {
                self.end_boost();
                for (ch, change) in jobs {
                    // One header that fails does not keep the others from changing.
                    let r = match change {
                        Change::Set(cfg) => {
                            self.saved[ch] = Some(cfg);
                            self.write(|hw| hw.apply(ch, &cfg))
                        }
                        Change::Restore(raw) => {
                            self.saved[ch] = None;
                            self.write(|hw| hw.restore(ch, &raw))
                        }
                    };
                    self.report(ch, r, Notice::FansApplied);
                }
            }
            Cmd::Boost(ch) => self.start_boost(ch),
            Cmd::EndBoost => self.end_boost(),
            Cmd::Lights(lights) => {
                self.note_warm(&lights);
                self.light(Job::Set(lights));
            }
            Cmd::Rest => {
                if self.lights.is_some() {
                    self.light(Job::Rest);
                }
            }
            Cmd::Apply(saved) => {
                self.saved = saved.fans;
                self.enforce();
                if !saved.lights.is_empty() {
                    self.warm.clear();
                    self.note_warm(&saved.lights);
                    self.light(Job::All(saved.lights));
                }
                // The service of GCC may write its own profile some seconds later.
                let now = Instant::now();
                self.checks = [15, 60, 180].map(|s| now + Duration::from_secs(s)).to_vec();
            }
            Cmd::Quit => {}
        }
    }

    fn tick(&mut self) {
        let now = Instant::now();
        if let Some((at, tries)) = self.retry
            && now >= at
        {
            self.open_hardware(tries);
            if self.hw.is_some() {
                self.enforce();
            }
        }
        if self.boost.as_ref().is_some_and(|b| now >= b.until) {
            self.end_boost();
        }
        if self.checks.iter().any(|&c| now >= c) {
            self.checks.retain(|&c| now < c);
            self.enforce();
        }
        if let Some(every) = self.poll
            && now >= self.next_poll
        {
            self.next_poll = now + every;
            self.measure();
        }
    }

    fn measure(&mut self) {
        let Some(hw) = &self.hw else { return };
        // If the lock is taken, skip this round; the next one will do.
        let Ok(sample) = hw.sample() else { return };
        // They warm up slowly, and other programs use their bus too.
        let now = Instant::now();
        let memory = (self.modules && now >= self.next_modules).then(|| hw.memory_temp());
        if memory.is_some() {
            self.next_modules = now + Duration::from_secs(3);
        }
        self.update(|s| {
            s.sample = Some(sample);
            s.samples = s.samples.wrapping_add(1);
            s.module_temp = memory.unwrap_or(s.module_temp);
            if s.history.len() >= HISTORY {
                s.history.pop_front();
            }
            s.history.push_back(sample.temps);
        });
        if let Some(t) = sample.temps[PROCESSOR].filter(|_| !self.warm.is_empty()) {
            self.light(Job::Warmth(f32::from(t)));
        }
    }

    fn write(&self, f: impl FnOnce(&Hardware) -> Hw<()>) -> Hw<()> {
        f(self.hw.as_ref().ok_or(HwError::NoInterface)?)
    }

    fn report(&self, ch: usize, r: Hw<()>, ok: Notice) {
        // What is shown is always what was read back from the chip.
        let now = self.hw.as_ref().and_then(|hw| hw.config(ch).ok());
        self.update(|s| {
            if now.is_some() {
                s.fans[ch] = now;
            }
            // When several fans are written, the success of one must not hide the error of another.
            if r.is_err() || !matches!(s.notice, Some(Notice::FanFailed(_))) {
                s.notice = Some(r.map_or_else(Notice::FanFailed, |_| ok));
            }
        });
    }

    /// Writes saved fan settings again where the chip has something else.
    fn enforce(&mut self) {
        let Some(hw) = &self.hw else { return };
        let boosted = self.boost.as_ref().map(|b| b.ch);
        let mut fans = [None; FANS];
        let mut failed = None;
        for ch in hw.channels() {
            if boosted == Some(ch) {
                continue;
            }
            if let Some(want) = self.saved[ch]
                && hw.config(ch).ok() != Some(want)
                && let Err(e) = hw.apply(ch, &want)
            {
                failed = Some(e);
            }
            fans[ch] = hw.config(ch).ok();
        }
        self.update(|s| {
            for (ch, f) in fans.into_iter().enumerate().filter(|(_, f)| f.is_some()) {
                s.fans[ch] = f;
            }
            if let Some(e) = failed {
                s.notice = Some(Notice::FanFailed(e));
            }
        });
    }

    fn start_boost(&mut self, ch: usize) {
        self.end_boost();
        let Some(hw) = &self.hw else { return };
        match hw.snapshot(ch).and_then(|raw| hw.boost(ch).map(|()| raw)) {
            Ok(raw) => {
                let until = Instant::now() + Duration::from_secs(BOOST_SECS);
                self.boost = Some(Boost { ch, raw, until });
                self.update(|s| s.boost = Some((ch, until)));
            }
            Err(e) => self.update(|s| s.notice = Some(Notice::FanFailed(e))),
        }
    }

    fn end_boost(&mut self) {
        let (Some(b), Some(hw)) = (self.boost.take(), &self.hw) else { return };
        let mut r = hw.restore(b.ch, &b.raw);
        for _ in 0..3 {
            if r.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
            r = hw.restore(b.ch, &b.raw);
        }
        self.update(|s| {
            s.boost = None;
            if let Err(e) = r {
                s.notice = Some(Notice::FanFailed(e));
            }
        });
    }

    fn note_warm(&mut self, lights: &[(Zone, Light)]) {
        for (zone, light) in lights {
            if light.effect == Effect::Heat {
                self.warm.insert(zone.key())
            } else {
                self.warm.remove(&zone.key())
            };
        }
    }

    fn light(&mut self, job: Job) {
        if !self.has_lights {
            lights_done(&self.state, Err(HwError::NoInterface), String::new());
            return (self.changed)();
        }
        let start = || {
            let (state, changed) = (self.state.clone(), self.changed.clone());
            Engine::start(move |r, name| {
                lights_done(&state, r, name);
                changed();
            })
        };
        self.lights.get_or_insert_with(start).send(job);
    }
}

/// What the thread for the lights says about its work.
fn lights_done(state: &Mutex<State>, r: Hw<()>, name: String) {
    let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
    s.lights = r.map_or_else(Status::Failed, |()| Status::Ready);
    s.light_name = name;
    if let Err(e) = r {
        s.notice = Some(Notice::LightFailed(e));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hw::curve::{Curve, Preset, Role};
    use crate::hw::rgb::ZoneKind;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn start() -> (Worker, Arc<AtomicU32>) {
        let (tx, rx) = channel();
        let state = Arc::new(Mutex::new(State::default()));
        let (shared, count) = (state.clone(), Arc::new(AtomicU32::new(0)));
        let c = count.clone();
        let thread = std::thread::spawn(move || {
            let changed = move || {
                c.fetch_add(1, Ordering::Relaxed);
            };
            Loop::new(shared, Arc::new(changed), Box::new(|| Ok(Hardware::fake()))).run(&rx);
        });
        let w = Worker { tx, state, thread: Some(thread) };
        wait(&w, |s| s.status == Status::Ready);
        (w, count)
    }

    fn wait(w: &Worker, f: impl Fn(&State) -> bool) {
        for _ in 0..400 {
            if f(&w.state()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("beklenen durum gelmedi");
    }

    fn set(ch: usize, cfg: FanCfg) -> Cmd {
        Cmd::Fans(vec![(ch, Change::Set(cfg))])
    }

    fn quiet(source: u8) -> FanCfg {
        FanCfg { source, hyst: 3, curve: Curve::preset(Preset::Silent, Role::Case), stop: None }
    }

    #[test]
    fn reads_everything_on_start_and_writes_nothing() {
        let (mut w, _) = start();
        let s = w.state().clone();
        assert_eq!(s.channels, [0, 1, 2, 3, 4, 6, 7, 8]);
        assert!(s.channels.iter().all(|&c| s.fans[c].is_some() && s.originals[c].is_some()));
        assert_eq!(s.sample.unwrap().rpm[1], 945);
        w.stop();
    }

    #[test]
    fn applies_then_restores_a_fan() {
        let (mut w, _) = start();
        let raw = w.state().originals[1].clone().unwrap();
        let before = w.state().fans[1];
        w.send(set(1, quiet(2)));
        wait(&w, |s| s.notice == Some(Notice::FansApplied));
        assert_eq!(w.state().fans[1], Some(quiet(2)));
        w.state().notice = None;
        w.send(Cmd::Fans(vec![(1, Change::Restore(raw))]));
        wait(&w, |s| s.notice == Some(Notice::FansApplied));
        assert_eq!(w.state().fans[1], before);
        w.stop();
    }

    #[test]
    fn a_profile_changes_several_fans() {
        let (mut w, _) = start();
        let raw = w.state().originals[1].clone().unwrap();
        let before = w.state().fans[1];
        w.send(set(1, quiet(2)));
        wait(&w, |s| s.notice == Some(Notice::FansApplied));
        w.state().notice = None;
        // Header 0 does not take its setting; the others change anyway.
        let bad = FanCfg { source: 99, ..quiet(2) };
        let jobs = vec![(0, Change::Set(bad)), (1, Change::Restore(raw)), (8, Change::Set(quiet(6)))];
        w.send(Cmd::Fans(jobs));
        wait(&w, |s| s.fans[8] == Some(quiet(6)));
        assert_eq!(w.state().fans[1], before);
        assert_eq!(w.state().notice, Some(Notice::FanFailed(HwError::NoInterface)));
        w.stop();
    }

    #[test]
    fn a_boost_can_be_ended_early() {
        let (mut w, _) = start();
        let before = w.state().fans[8];
        w.send(Cmd::Boost(8));
        wait(&w, |s| s.boost.is_some());
        w.send(Cmd::EndBoost);
        wait(&w, |s| s.boost.is_none());
        let raw = w.state().originals[8].clone().unwrap();
        w.send(Cmd::Fans(vec![(8, Change::Restore(raw))]));
        wait(&w, |s| s.notice == Some(Notice::FansApplied));
        assert_eq!(w.state().fans[8], before);
        w.stop();
    }

    #[test]
    fn quitting_during_a_boost_restores_the_fan() {
        let (mut w, _) = start();
        w.send(Cmd::Boost(1));
        wait(&w, |s| s.boost.is_some_and(|b| b.0 == 1));
        w.stop();
        let s = w.state();
        assert!(s.boost.is_none() && s.notice.is_none());
    }

    #[test]
    fn polling_fills_a_bounded_history() {
        let (mut w, count) = start();
        w.send(Cmd::Poll(1));
        wait(&w, |s| s.history.len() == HISTORY);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(w.state().history.len(), HISTORY);
        w.send(Cmd::Poll(0));
        std::thread::sleep(Duration::from_millis(20));
        let n = count.load(Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(count.load(Ordering::Relaxed), n, "the thread sleeps when nothing is measured");
        w.stop();
    }

    #[test]
    fn memory_modules_are_read_only_while_wanted() {
        let (mut w, count) = start();
        w.send(Cmd::Poll(1));
        wait(&w, |s| s.history.len() > 5);
        assert_eq!(w.state().module_temp, None);
        w.send(Cmd::Modules(true));
        wait(&w, |s| s.module_temp == Some(33.5));
        w.send(Cmd::Modules(false));
        assert!(count.load(Ordering::Relaxed) > 0);
        w.stop();
    }

    #[test]
    fn saved_settings_are_applied_on_request() {
        let (mut w, _) = start();
        let mut saved = Saved::default();
        saved.fans[8] = Some(quiet(6));
        w.send(Cmd::Apply(Box::new(saved)));
        wait(&w, |s| s.fans[8] == Some(quiet(6)));
        assert_eq!(w.state().notice, None, "applying at the start is silent");
        w.stop();
    }

    #[test]
    fn without_elevation_it_reports_and_stays_alive() {
        let mut w = Worker::start(true, false, || {});
        wait(&w, |s| s.status == Status::Failed(HwError::AccessDenied));
        w.send(set(1, quiet(2)));
        wait(&w, |s| s.notice == Some(Notice::FanFailed(HwError::NoInterface)));
        w.stop();
    }

    #[test]
    fn other_brands_are_never_touched() {
        let mut w = Worker::start(false, true, || {});
        wait(&w, |s| s.status == Status::Failed(HwError::NoInterface));
        let zone = Zone { mcu: 0, div: 5, kind: ZoneKind::Argb, name: ("", "") };
        w.send(Cmd::Lights(vec![(zone, Light::default())]));
        wait(&w, |s| s.lights == Status::Failed(HwError::NoInterface));
        w.stop();
    }

    #[test]
    fn a_failure_is_not_hidden_by_the_next_success() {
        let (mut w, _) = start();
        let bad = FanCfg { source: 99, ..quiet(2) };
        w.send(set(0, bad));
        w.send(set(1, quiet(2)));
        wait(&w, |s| s.fans[1] == Some(quiet(2)));
        assert_eq!(w.state().notice, Some(Notice::FanFailed(HwError::NoInterface)));
        w.stop();
    }
}
