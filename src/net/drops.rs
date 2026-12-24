//! When the WiFi connection was lost, from the log Windows keeps anyway.

use windows_sys::core::w;

use crate::events::{self, SECOND, data, id, time};
pub use crate::events::{DAY, date};

#[derive(Clone, Debug, PartialEq)]
pub struct Drop {
    /// Local time, 100 ns since 1601
    pub at: u64,
    /// In the words of Windows
    pub reason: String,
    /// Number Windows gives that reason
    pub code: u32,
    pub cause: Cause,
    /// Seconds until it was connected again
    pub away: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cause {
    /// The user, a program or Windows ended it
    Wanted,
    /// The router or the way there was gone
    Lost,
}

/// What the log says about the last 30 days
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Past {
    /// The newest first
    pub drops: Vec<Drop>,
    /// The first entry of the log
    pub since: Option<u64>,
    /// When it was read, in the same units
    pub now: u64,
}

impl Past {
    /// Those that came after a moment
    pub fn after(&self, at: u64) -> &[Drop] {
        &self.drops[..self.drops.partition_point(|d| d.at > at)]
    }
}

/// `None` if there is no such log.
pub fn read() -> Option<Past> {
    let query = w!("*[System[(EventID=8001 or EventID=8003) and TimeCreated[timediff(@SystemTime) <= 2592000000]]]");
    let mut events = Vec::new();
    let there = events::each(w!("Microsoft-Windows-WLAN-AutoConfig/Operational"), query, |xml| {
        events.extend(parse(xml));
        // A connection that is lost all the time fills the log; the newest are enough.
        events.len() < 1000
    });
    there.then(|| Past { drops: pair(&events), since: events.last().map(|e| e.0), now: events::now() })
}

/// One event: when, and why the connection was lost, or `None` if it was made
type Event = (u64, Option<(u32, String)>);

fn parse(xml: &str) -> Option<Event> {
    let (id, at) = (id(xml)?, time(xml)?);
    match id {
        8001 => Some((at, None)),
        8003 => {
            let code = data(xml, "ReasonCode").and_then(|c| c.parse().ok()).unwrap_or(0);
            Some((at, Some((code, data(xml, "Reason").unwrap_or_default()))))
        }
        _ => None,
    }
}

/// Puts together when it was lost and when it came back. The newest comes first.
fn pair(events: &[Event]) -> Vec<Drop> {
    let mut back = None;
    let mut all = Vec::new();
    for (at, lost) in events {
        match lost {
            None => back = Some(*at),
            Some((code, reason)) => {
                let away = back.take().map(|b| b.saturating_sub(*at) / SECOND);
                all.push(Drop { at: *at, reason: reason.clone(), code: *code, cause: cause(*code), away });
            }
        }
    }
    all
}

fn cause(code: u32) -> Cause {
    // 0 comes from the driver. The other small numbers are requests: WiFi was turned
    // off, the computer went to sleep, another network was chosen.
    if (1..=0xFFFF).contains(&code) { Cause::Wanted } else { Cause::Lost }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOST: &str = "<Event xmlns='x'><System><Provider Name='W'/><EventID>8003</EventID><TimeCreated \
        SystemTime='2026-12-23T10:50:12.1234567Z'/></System><EventData><Data Name='SSID'>A &amp; B</Data>\
        <Data Name='Reason'>The driver &quot;x&quot; ended it.\r\n</Data><Data Name='ReasonCode'>0</Data>\
        </EventData></Event>";

    #[test]
    fn events_are_understood() {
        let (at, lost) = parse(LOST).unwrap();
        assert_eq!(lost, Some((0, "The driver \"x\" ended it".into())));
        let later = LOST.replace("8003", "8001").replace("10:50:12", "10:50:31");
        let back = parse(&later).unwrap();
        assert_eq!((back.0 - at, back.1), (19 * SECOND, None));
        assert_eq!(parse(&LOST.replace("<EventID>8003", "<EventID Qualifiers=''>8003")).unwrap().0, at);
        for bad in ["", "<EventID>", &LOST[..90], &LOST.replace("2026-12", "20ab-12"), &LOST.replace("8003", "7")] {
            assert_eq!(parse(bad), None);
        }
    }

    #[test]
    fn a_loss_ends_with_the_next_connection() {
        let lost = |at: u64, code| (at * SECOND, Some((code, String::new())));
        // The newest first: lost now; lost, 5 s; turned off, 100 s
        let events = [lost(900, 0), (505 * SECOND, None), lost(500, 0x3_8002), (200 * SECOND, None), lost(100, 11)];
        let all = pair(&events);
        assert_eq!(all.iter().map(|d| d.away).collect::<Vec<_>>(), [None, Some(5), Some(100)]);
        assert_eq!(all.iter().map(|d| d.cause).collect::<Vec<_>>(), [Cause::Lost, Cause::Lost, Cause::Wanted]);
    }

    #[test]
    fn the_log_can_be_read_here() {
        // Without WiFi there may be no log, but this must never fail.
        if let Some(all) = read() {
            assert!(all.drops.is_sorted_by_key(|d| std::cmp::Reverse(d.at)));
            assert!(all.since.is_none_or(|s| s <= all.now + DAY));
        }
    }
}
