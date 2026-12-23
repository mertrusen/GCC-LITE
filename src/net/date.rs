//! A calendar day; just enough to compare and show release dates.

use std::fmt;

use crate::lang;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Date {
    year: u16,
    month: u8,
    day: u8,
}

impl Date {
    pub fn new(year: u16, month: u8, day: u8) -> Option<Date> {
        let ok = (1990..2200).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day);
        ok.then_some(Date { year, month, day })
    }

    /// The BIOS stores its date as `10/19/2026` (month first).
    pub fn from_smbios(s: &str) -> Option<Date> {
        let mut p = s.trim().split('/').map(|n| n.parse::<u16>().ok());
        let (m, d, y) = (p.next()??, p.next()??, p.next()??);
        // Very old tables use two digits for the year.
        let year = if y < 100 { 2000 + y } else { y };
        if p.next().is_some() { None } else { Date::new(year, m.try_into().ok()?, d.try_into().ok()?) }
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        if lang::is_turkish() {
            write!(f, "{:02}.{:02}.{}", self.day, self.month, self.year)
        } else {
            write!(f, "{} {} {}", self.day, MONTHS[self.month as usize - 1], self.year)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smbios_dates() {
        assert_eq!(Date::from_smbios("10/19/2026"), Date::new(2026, 10, 19));
        assert_eq!(Date::from_smbios(" 02/05/21 "), Date::new(2021, 2, 5));
        for bad in ["", "2026-10-19", "13/40/2026", "19/10/2026", "10/19", "10/19/2026/1", "a/b/c"] {
            assert_eq!(Date::from_smbios(bad), None, "{bad}");
        }
    }

    #[test]
    fn dates_are_ordered() {
        let d = |y, m, d| Date::new(y, m, d).unwrap();
        assert!(d(2026, 12, 10) > d(2026, 10, 19));
        assert!(d(2027, 1, 1) > d(2026, 12, 31));
        assert!(Date::new(1601, 1, 1).is_none(), "an empty header field is no date");
    }
}
