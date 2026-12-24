//! WiFi that says "connected" while nothing gets through any more: connects again.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::cable;
use super::latency::Icmp;
use super::wlan::Wlan;
use crate::events;

const EVERY: Duration = Duration::from_secs(5);
/// So many checks in a row have to fail: 20 seconds.
const FAILS: u32 = 4;
/// If it helps nothing it must not go on for ever.
const TRIES: usize = 3;
const TRIES_WITHIN: u64 = 30 * 60_000;
/// Somebody else keeps the line busy, so it is not dead. Bytes between two checks
const ALIVE: u64 = 32 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Seen {
    /// Not connected, or a cable is plugged in: none of our business
    Away,
    Fine,
    Dead,
}

/// Decides when to connect again. Times in ms
#[derive(Default)]
struct Judge {
    /// It worked since it was connected. Some routers and networks never answer.
    worked: bool,
    fails: u32,
    tries: Vec<u64>,
}

impl Judge {
    fn see(&mut self, now: u64, seen: Seen) -> bool {
        match seen {
            Seen::Away => (self.worked, self.fails) = (false, 0),
            Seen::Fine => (self.worked, self.fails) = (true, 0),
            Seen::Dead if self.worked => self.fails += 1,
            Seen::Dead => {}
        }
        self.tries.retain(|t| now.saturating_sub(*t) < TRIES_WITHIN);
        let go = self.fails >= FAILS && self.tries.len() < TRIES;
        if go {
            self.fails = 0;
            self.tries.push(now);
        }
        go
    }
}

/// When it was done, 100 ns since 1601 in local time, and after how many seconds
/// the internet was back
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Repair {
    pub at: u64,
    pub back: Option<u32>,
}

impl Repair {
    pub fn text(&self) -> String {
        format!("{}/{}", self.at, self.back.map_or("-".into(), |s| s.to_string()))
    }

    pub fn from(s: &str) -> Option<Repair> {
        let (at, back) = s.trim().split_once('/')?;
        Some(Repair { at: at.parse().ok()?, back: back.parse().ok() })
    }
}

/// A thread that watches until this is dropped.
pub struct Keeper {
    stop: Arc<AtomicBool>,
    done: Arc<Mutex<Vec<Repair>>>,
}

impl Keeper {
    pub fn start(tell: impl Fn() + Send + 'static) -> Option<Keeper> {
        let k = Keeper { stop: Default::default(), done: Default::default() };
        let (stop, done) = (k.stop.clone(), k.done.clone());
        std::thread::Builder::new()
            .name("wifi".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let begin = Instant::now();
                let (mut judge, mut before) = (Judge::default(), 0);
                while !stop.load(Ordering::Relaxed) {
                    let (seen, bytes) = look(before);
                    before = bytes;
                    if judge.see(begin.elapsed().as_millis() as u64, seen) {
                        let r = again(&stop);
                        done.lock().unwrap_or_else(|e| e.into_inner()).extend(r);
                        tell();
                    }
                    wait(&stop, EVERY);
                }
            })
            .ok()?;
        Some(k)
    }

    pub fn take(&self) -> Vec<Repair> {
        std::mem::take(&mut self.done.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn wait(stop: &AtomicBool, time: Duration) {
    let end = Instant::now() + time;
    while Instant::now() < end && !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Also returns the bytes received since Windows was started.
fn look(before: u64) -> (Seen, u64) {
    let Some(wlan) = Wlan::open().filter(|w| w.profile().is_some()) else { return (Seen::Away, 0) };
    if cable::ports().iter().any(|p| p.connected) {
        return (Seen::Away, 0);
    }
    let bytes = cable::received(wlan.guid()).unwrap_or(0);
    let busy = before != 0 && bytes.saturating_sub(before) > ALIVE;
    let seen = if busy || answers(&wlan) { Seen::Fine } else { Seen::Dead };
    (seen, bytes)
}

/// Does the router or a server on the internet answer over the WiFi?
fn answers(wlan: &Wlan) -> bool {
    // Connected, but without an address or a router: nothing can get through.
    let Some(route) = super::latency::Route::of(wlan.guid()) else { return false };
    let Some(icmp) = Icmp::open() else { return true };
    (0..2).any(|_| route.places().into_iter().any(|to| icmp.ping(route.own(), to).is_some()))
}

/// Connects to the same network again. `None` if that could not be tried.
pub fn again(stop: &AtomicBool) -> Option<Repair> {
    let wlan = Wlan::open()?;
    let profile = wlan.profile()?;
    let at = events::now();
    wlan.disconnect();
    wait(stop, Duration::from_millis(1500));
    // Windows would do this by itself, but not always. It must happen even at the end
    // of the program: the computer must not stay offline.
    if !wlan.connect(&profile) {
        return Some(Repair { at, back: None });
    }
    let begin = Instant::now();
    while begin.elapsed() < Duration::from_secs(40) && !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(500));
        if wlan.profile().is_some() && super::latency::Route::of(wlan.guid()).is_some() && answers(&wlan) {
            return Some(Repair { at, back: Some(begin.elapsed().as_secs() as u32 + 2) });
        }
    }
    Some(Repair { at, back: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_connection_that_died_is_renewed() {
        let mut j = Judge::default();
        let mut now = 0;
        let mut see = |s, n: u32| {
            (0..n).any(|_| {
                now += 5000;
                j.see(now, s)
            })
        };
        assert!(!see(Seen::Dead, 50), "a network that never answered is left alone");
        assert!(!see(Seen::Fine, 3));
        assert!(!see(Seen::Dead, 3), "a short gap");
        assert!(!see(Seen::Fine, 1));
        assert!(!see(Seen::Dead, 3));
        assert!(see(Seen::Dead, 1));
        // It did not help: twice more, then there is a long pause.
        assert!(see(Seen::Dead, 4) && see(Seen::Dead, 4));
        assert!(!see(Seen::Dead, 200));
        assert!(see(Seen::Dead, 200), "half an hour later");
        assert!(!see(Seen::Away, 1) && !see(Seen::Dead, 500), "turned off by the user");
    }

    #[test]
    fn repairs_are_remembered() {
        for r in [Repair { at: 134_000_000, back: Some(7) }, Repair { at: 1, back: None }] {
            assert_eq!(Repair::from(&r.text()), Some(r));
        }
        assert_eq!((Repair::from(""), Repair::from("x/3")), (None, None));
    }
}
