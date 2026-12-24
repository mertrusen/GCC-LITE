//! Reads the logs Windows keeps anyway.

use std::ptr::null;

use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows_sys::Win32::System::EventLog::{
    EVT_HANDLE, EvtQueryChannelPath, EvtQueryReverseDirection, EvtRenderEventXml,
};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime};
use windows_sys::core::{PCWSTR, w};

use crate::dll::wevtapi::{EvtClose, EvtNext, EvtQuery, EvtRender};
use crate::lang::unescape;
use crate::win::from_wide;

/// 100 ns
pub const SECOND: u64 = 10_000_000;
pub const DAY: u64 = 86_400 * SECOND;

struct Log(EVT_HANDLE);

impl Drop for Log {
    fn drop(&mut self) {
        unsafe { EvtClose(self.0) };
    }
}

/// Hands out events as XML, the newest first, until there are no more or `each`
/// says `false`. The answer is `false` if there is no such log.
pub fn each(log: PCWSTR, query: PCWSTR, mut each: impl FnMut(&str) -> bool) -> bool {
    let flags = EvtQueryChannelPath | EvtQueryReverseDirection;
    let log = Log(unsafe { EvtQuery(0, log, query, flags) });
    if log.0 == 0 {
        return false;
    }
    let mut text = vec![0u16; 4096];
    let mut some = [0isize; 32];
    let mut go = true;
    while go {
        let mut n = 0;
        if unsafe { EvtNext(log.0, some.len() as u32, some.as_mut_ptr(), 1000, 0, &mut n) } == 0 {
            break;
        }
        for event in some[..n as usize].iter().map(|&e| Log(e)) {
            let (mut used, mut parts) = (0, 0);
            let size = (text.len() * 2) as u32;
            let to = text.as_mut_ptr().cast();
            let ok = unsafe { EvtRender(0, event.0, EvtRenderEventXml, size, to, &mut used, &mut parts) } != 0;
            go = go && (!ok || each(&from_wide(&text)));
        }
    }
    true
}

/// The text between two others
pub fn between<'a>(xml: &'a str, from: &str, to: &str) -> Option<&'a str> {
    let rest = &xml[xml.find(from)? + from.len()..];
    Some(&rest[..rest.find(to)?])
}

/// Number of the event
pub fn id(xml: &str) -> Option<u32> {
    // <EventID>, or <EventID Qualifiers=''>
    between(xml, "<EventID", "</EventID>")?.rsplit('>').next()?.parse().ok()
}

/// Local time, 100 ns since 1601
pub fn time(xml: &str) -> Option<u64> {
    local(xml[xml.find("SystemTime=")? + 11..].get(1..20)?)
}

pub fn data(xml: &str, name: &str) -> Option<String> {
    between(xml, &format!("<Data Name='{name}'>"), "</Data>").map(plain)
}

fn plain(s: &str) -> String {
    unescape(s).trim().trim_end_matches('.').to_owned()
}

/// `2026-12-23T10:50:12` in UTC → local time
fn local(s: &str) -> Option<u64> {
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<u16>().ok();
    let t = SYSTEMTIME {
        wYear: n(0..4)?,
        wMonth: n(5..7)?,
        wDay: n(8..10)?,
        wHour: n(11..13)?,
        wMinute: n(14..16)?,
        wSecond: n(17..19)?,
        wDayOfWeek: 0,
        wMilliseconds: 0,
    };
    let mut here = t;
    (unsafe { SystemTimeToTzSpecificLocalTime(null(), &t, &mut here) } != 0).then(|| ticks(&here))?
}

fn ticks(t: &SYSTEMTIME) -> Option<u64> {
    let mut f = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let ok = unsafe { SystemTimeToFileTime(t, &mut f) } != 0;
    ok.then_some(u64::from(f.dwHighDateTime) << 32 | u64::from(f.dwLowDateTime))
}

/// The present in the same units
pub fn now() -> u64 {
    let mut now = unsafe { std::mem::zeroed::<SYSTEMTIME>() };
    unsafe { GetLocalTime(&mut now) };
    ticks(&now).unwrap_or(0)
}

/// Day, month, hour and minute
pub fn date(at: u64) -> (u16, u16, u16, u16) {
    let t = FILETIME { dwLowDateTime: at as u32, dwHighDateTime: (at >> 32) as u32 };
    let mut s = unsafe { std::mem::zeroed::<SYSTEMTIME>() };
    unsafe { FileTimeToSystemTime(&t, &mut s) };
    (s.wDay, s.wMonth, s.wHour, s.wMinute)
}

// ---------------------------------------------------------------- sudden ends

/// Windows ended without being shut down.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Crash {
    /// When it was started again
    pub at: u64,
    /// Number of the blue screen; 0 if the power was suddenly gone or nothing answered
    pub code: u32,
}

/// The last one of the last seven days
pub fn last_crash() -> Option<Crash> {
    let query = w!("*[System[Provider[@Name='Microsoft-Windows-Kernel-Power'] and EventID=41 \
        and TimeCreated[timediff(@SystemTime) <= 604800000]]]");
    let mut found = None;
    each(w!("System"), query, |xml| {
        found = crash(xml);
        found.is_none()
    });
    found
}

fn crash(xml: &str) -> Option<Crash> {
    let number = |name| data(xml, name).and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    // Whoever holds down the power button knows about it.
    let wanted = number("PowerButtonTimestamp") != 0
        || data(xml, "LongPowerButtonPressDetected").is_some_and(|s| s.eq_ignore_ascii_case("true"));
    let known = id(xml) == Some(41) && !wanted;
    known.then_some(())?;
    Some(Crash { at: time(xml)?, code: number("BugcheckCode") as u32 })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENDED: &str = "<Event xmlns='x'><System><Provider Name='Microsoft-Windows-Kernel-Power'/>\
        <EventID>41</EventID><TimeCreated SystemTime='2026-12-24T09:49:46.1234567Z'/></System><EventData>\
        <Data Name='BugcheckCode'>0</Data><Data Name='PowerButtonTimestamp'>0</Data>\
        <Data Name='LongPowerButtonPressDetected'>false</Data></EventData></Event>";

    #[test]
    fn sudden_ends_are_told_apart() {
        let c = crash(ENDED).unwrap();
        assert_eq!((c.code, date(c.at).3), (0, 49));
        assert_eq!(crash(&ENDED.replace("BugcheckCode'>0", "BugcheckCode'>278")).unwrap().code, 278);
        assert_eq!(crash(&ENDED.replace("Timestamp'>0", "Timestamp'>133")), None);
        assert_eq!(crash(&ENDED.replace("false", "true")), None);
        for bad in ["", &ENDED[..120], &ENDED.replace("41<", "42<"), &ENDED.replace("2026-12", "20ab-12")] {
            assert_eq!(crash(bad), None);
        }
    }

    #[test]
    fn the_logs_can_be_read_here() {
        assert!(!each(w!("There is no such log"), w!("*"), |_| true));
        let mut n = 0;
        assert!(each(w!("System"), w!("*"), |xml| {
            assert!(id(xml).is_some() && time(xml).is_some_and(|t| t <= now() + DAY), "{xml}");
            n += 1;
            n < 40
        }));
        assert!(n > 0);
        last_crash();
    }
}
