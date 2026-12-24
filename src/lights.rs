//! Keeps the lights going, on a thread of its own.
//!
//! The controllers play most effects by themselves. Two of them live here: the
//! wave is sent picture by picture, and the temperature colour follows the
//! processor. While neither is in use the thread sleeps. When it ends, the
//! controllers get something they can go on with alone.

use std::collections::BTreeSet;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::hw::Hw;
use crate::hw::rgb::{Controller, Effect, Light, Zone, ZoneKind};

/// Time between two pictures of a wave
const FRAME: Duration = Duration::from_millis(40);
/// The least time for others between two pictures: a controller takes a report
/// in three to four milliseconds.
const BREAK: Duration = Duration::from_millis(4);

pub enum Job {
    /// New lights for some zones
    Set(Vec<(Zone, Light)>),
    /// The lights of all zones, after the start or after sleep
    All(Vec<(Zone, Light)>),
    /// °C of the processor
    Warmth(f32),
    /// Something the controllers can go on with alone
    Rest,
}

pub struct Engine {
    tx: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
}

impl Engine {
    /// `report` hears how writing the lights went, and what the controllers are called.
    pub fn start(report: impl Fn(Hw<()>, String) + Send + 'static) -> Engine {
        Engine::with(Controller::open, report)
    }

    fn with(
        open: impl Fn() -> Hw<Controller> + Send + 'static,
        report: impl Fn(Hw<()>, String) + Send + 'static,
    ) -> Engine {
        let (tx, rx) = channel();
        let run = move || Show::new(Box::new(open), Box::new(report)).run(&rx);
        let thread = std::thread::Builder::new().name("lights".into()).stack_size(256 * 1024).spawn(run).ok();
        Engine { tx: Some(tx), thread }
    }

    pub fn send(&self, job: Job) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(job);
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Show {
    open: Box<dyn Fn() -> Hw<Controller>>,
    report: Box<dyn Fn(Hw<()>, String)>,
    controller: Option<Controller>,
    /// What every zone is meant to show
    all: Vec<(Zone, Light)>,
    /// Zones that wait to be written
    changed: BTreeSet<u8>,
    /// °C, smoothed: the processor jumps by ten degrees in a second
    warmth: Option<f32>,
    /// The colour of the zones that follow the temperature
    shown: Option<Light>,
    resting: bool,
    /// Writing failed twice; the next job tries again
    broken: bool,
    begin: Instant,
}

impl Show {
    fn new(open: Box<dyn Fn() -> Hw<Controller>>, report: Box<dyn Fn(Hw<()>, String)>) -> Show {
        Show {
            open,
            report,
            controller: None,
            all: Vec::new(),
            changed: BTreeSet::new(),
            warmth: None,
            shown: None,
            resting: false,
            broken: false,
            begin: Instant::now(),
        }
    }

    fn run(mut self, rx: &Receiver<Job>) {
        let mut next = Instant::now();
        loop {
            let job = if self.flows() {
                let wait = next.saturating_duration_since(Instant::now()).max(BREAK);
                rx.recv_timeout(wait)
            } else {
                rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            match job {
                Ok(job) => {
                    // While a colour is dragged only the last one counts.
                    let mut loud = self.take(job);
                    for job in rx.try_iter() {
                        loud |= self.take(job);
                    }
                    self.write(loud);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            if self.flows() && Instant::now() >= next {
                next = Instant::now() + FRAME;
                self.picture();
            }
        }
        if self.all.iter().any(|(_, l)| l.at_rest() != *l) {
            self.take(Job::Rest);
            self.write(false);
        }
    }

    /// Does a wave run right now?
    fn flows(&self) -> bool {
        let wave = |(z, l): &(Zone, Light)| z.kind == ZoneKind::Argb && l.effect == Effect::Wave;
        !self.resting && !self.broken && self.all.iter().any(wave)
    }

    /// Notes what has to be done. `true` if somebody waits for the result.
    fn take(&mut self, job: Job) -> bool {
        match job {
            Job::Set(lights) => {
                (self.resting, self.broken) = (false, false);
                for (zone, light) in lights {
                    self.all.retain(|(z, _)| z.key() != zone.key());
                    self.all.push((zone, light));
                    self.changed.insert(zone.key());
                }
                true
            }
            Job::All(lights) => {
                (self.resting, self.broken) = (false, false);
                // It may have been restarted, or another program had it.
                self.controller = None;
                self.changed = lights.iter().map(|(z, _)| z.key()).collect();
                self.all = lights;
                true
            }
            Job::Warmth(t) => {
                let t = self.warmth.map_or(t, |old| old + (t - old) * 0.4);
                self.warmth = Some(t);
                if !self.resting
                    && !self.broken
                    && self.shown.is_some_and(|s| s.color != Light::default().warm(t).color)
                {
                    let warm = self.all.iter().filter(|(_, l)| l.effect == Effect::Heat);
                    self.changed.extend(warm.map(|(z, _)| z.key()));
                }
                false
            }
            Job::Rest => {
                self.resting = true;
                let live = self.all.iter().filter(|(_, l)| l.at_rest() != *l);
                self.changed.extend(live.map(|(z, _)| z.key()));
                false
            }
        }
    }

    /// The lights as the controllers understand them right now.
    fn now(&self) -> Vec<(Zone, Light)> {
        let one = |(z, l): &(Zone, Light)| {
            let l = match (l.effect, self.warmth) {
                _ if self.resting => l.at_rest(),
                (Effect::Heat, Some(t)) => l.warm(t),
                (Effect::Heat, None) => l.at_rest(),
                _ => l.on(z),
            };
            (*z, l)
        };
        self.all.iter().map(one).collect()
    }

    fn write(&mut self, loud: bool) {
        if self.changed.is_empty() {
            return;
        }
        let all = self.now();
        let part: Vec<_> = all.iter().filter(|(z, _)| self.changed.contains(&z.key())).copied().collect();
        self.changed.clear();
        let warm = self.all.iter().any(|(_, l)| l.effect == Effect::Heat);
        self.shown = warm.then(|| Light::default().warm(self.warmth.unwrap_or(crate::hw::rgb::HEAT.0)));
        let r = self.twice(|c| c.apply(&part, &all), &all);
        if loud || r.is_err() {
            self.tell(r);
        }
    }

    fn picture(&mut self) {
        let all = self.now();
        let ms = self.begin.elapsed().as_millis() as u64;
        let r = self.twice(|c| c.frame(&all, ms), &all);
        if r.is_err() {
            self.tell(r);
        }
    }

    /// After sleep a controller may have connected anew: it is opened once more
    /// and gets all its lights again.
    fn twice(&mut self, f: impl Fn(&mut Controller) -> Hw<()>, all: &[(Zone, Light)]) -> Hw<()> {
        if let Some(c) = &mut self.controller
            && f(c).is_ok()
        {
            return Ok(());
        }
        self.controller = None;
        let r = (self.open)().and_then(|mut c| c.apply(all, all).map(|()| c));
        self.broken = r.is_err();
        self.controller = Some(r?);
        Ok(())
    }

    fn tell(&self, r: Hw<()>) {
        (self.report)(r, self.controller.as_ref().map(Controller::name).unwrap_or_default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hw::HwError;
    use crate::hw::rgb::{Chip, tests::recorded};
    use std::cell::RefCell;
    use std::rc::Rc;

    const BOARD: Zone = Zone { mcu: 0, div: 2, kind: ZoneKind::Onboard, name: ("", "") };
    const FANS: Zone = Zone { mcu: 0, div: 5, kind: ZoneKind::Argb, name: ("", "") };

    fn light(effect: Effect) -> Light {
        Light { effect, ..Light::default() }
    }

    struct Bench {
        show: Show,
        sent: Rc<RefCell<Vec<Vec<u8>>>>,
        told: Rc<RefCell<Vec<Hw<()>>>>,
        opened: Rc<RefCell<u32>>,
    }

    fn bench() -> Bench {
        let sent: Rc<RefCell<Vec<Vec<u8>>>> = Rc::default();
        let told: Rc<RefCell<Vec<Hw<()>>>> = Rc::default();
        let opened: Rc<RefCell<u32>> = Rc::default();
        let (all, list, count) = (sent.clone(), told.clone(), opened.clone());
        let open = move || {
            *count.borrow_mut() += 1;
            Ok(recorded(&[Chip::It5711], &all))
        };
        let report = move |r, _| list.borrow_mut().push(r);
        Bench { show: Show::new(Box::new(open), Box::new(report)), sent, told, opened }
    }

    impl Bench {
        fn job(&mut self, job: Job) {
            let loud = self.show.take(job);
            self.show.write(loud);
        }

        /// The commands since the last time; effects with their mode and colour
        fn commands(&self) -> Vec<(u8, u8, u32)> {
            let list = std::mem::take(&mut *self.sent.borrow_mut());
            let of = |p: &Vec<u8>| match p[0] {
                n @ 0x20..0x28 => (n, p[10], u32::from_le_bytes([p[13], p[14], p[15], 0])),
                n => (n, p[1], 0),
            };
            list.iter().map(of).filter(|c| c.0 != 0).collect()
        }
    }

    #[test]
    fn a_wave_runs_until_something_else_is_chosen() {
        let mut b = bench();
        b.job(Job::Set(vec![(BOARD, light(Effect::Wave)), (FANS, light(Effect::Static))]));
        assert!(!b.show.flows(), "the board itself has no LEDs in a row");
        assert_eq!(b.commands(), [(0x32, 0, 0), (0x22, 4, 0x20C8FF), (0x25, 1, 0x20C8FF), (0x28, 0x24, 0)]);
        b.job(Job::Set(vec![(FANS, light(Effect::Wave))]));
        assert!(b.show.flows());
        assert_eq!(b.commands(), [(0x34, 0x11, 0), (0x32, 1, 0)]);
        b.show.picture();
        assert_eq!(b.commands().iter().map(|c| c.0).collect::<Vec<_>>(), [0x58; 4]);
        b.job(Job::Rest);
        assert!(!b.show.flows());
        assert_eq!(b.commands(), [(0x32, 0, 0), (0x22, 4, 0x20C8FF), (0x25, 4, 0x20C8FF), (0x28, 0x24, 0)]);
        assert_eq!((b.told.borrow().len(), *b.opened.borrow()), (2, 1));
    }

    #[test]
    fn the_colour_follows_the_temperature() {
        let mut b = bench();
        b.job(Job::Warmth(60.0));
        assert_eq!(b.commands(), [], "nobody asked for it");
        b.show.warmth = None;
        b.job(Job::Set(vec![(BOARD, light(Effect::Heat)), (FANS, light(Effect::Static))]));
        assert_eq!(b.commands()[1], (0x22, 1, 0x00_80FF), "cool as long as nothing was measured");
        b.job(Job::Warmth(85.0));
        assert_eq!(b.commands(), [(0x22, 1, 0xFF_0000), (0x28, 4, 0)]);
        b.job(Job::Warmth(85.0));
        assert_eq!(b.commands(), []);
        // One jump does not change it all at once.
        b.job(Job::Warmth(45.0));
        let first = b.commands()[0].2;
        assert!(first != 0xFF_0000 && first != crate::hw::rgb::heat(45.0));
        b.job(Job::Rest);
        assert_eq!(b.commands(), [(0x22, 1, 0x00_80FF), (0x28, 4, 0)]);
        b.job(Job::Warmth(80.0));
        assert_eq!(b.commands(), [], "asleep");
    }

    #[test]
    fn all_lights_are_written_anew_after_sleep() {
        let mut b = bench();
        let all = vec![(BOARD, light(Effect::Breath)), (FANS, light(Effect::Wave))];
        b.job(Job::All(all.clone()));
        b.job(Job::Rest);
        b.commands();
        b.job(Job::All(all));
        assert!(b.show.flows() && *b.opened.borrow() == 2);
        let list = b.commands();
        assert!(list.contains(&(0x32, 1, 0)) && list.contains(&(0x28, 4, 0)), "{list:x?}");
    }

    #[test]
    fn without_a_controller_it_tells_once_and_waits() {
        let (tx, rx) = channel();
        let e = Engine::with(|| Err(HwError::NoInterface), move |r, name| drop(tx.send((r, name))));
        e.send(Job::Set(vec![(FANS, light(Effect::Wave))]));
        assert_eq!(rx.recv().unwrap(), (Err(HwError::NoInterface), String::new()));
        std::thread::sleep(FRAME * 3);
        assert!(rx.try_recv().is_err());
        drop(e);
    }
}
