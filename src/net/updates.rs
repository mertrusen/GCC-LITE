//! Everything the updates page shows.

use super::http::{Client, NetError};
use super::{GIGABYTE, app, bios, drivers};
use crate::hw::board::Board;

/// Each part stands on its own: a failure in one neither hides nor colours the
/// others.
#[derive(Clone, PartialEq, Debug)]
pub struct Report {
    /// `None` when there was nothing to compare, as on a board of another brand.
    pub bios: Result<Option<bios::Finding>, NetError>,
    pub drivers: Result<Vec<drivers::Item>, NetError>,
    /// Newer release of this program.
    pub app: Result<Option<String>, NetError>,
}

/// Runs all checks. Uses the network and can take a few seconds.
pub fn check(board: &Board) -> Report {
    // The program's own release is asked from another server; do it meanwhile.
    let own = std::thread::spawn(app::check);
    let (bios, drivers) = if !board.is_gigabyte() {
        (Ok(None), Ok(Vec::new()))
    } else {
        match Client::new(GIGABYTE) {
            Ok(c) => (bios::check(&c, board), drivers::check(&c, board)),
            Err(e) => (Err(e), Err(e)),
        }
    };
    Report { bios, drivers, app: own.join().unwrap_or(Err(NetError::BadData)) }
}

impl Report {
    pub fn new_bios(&self) -> Option<&bios::Version> {
        let f = self.bios.as_ref().ok()?.as_ref()?;
        f.latest.as_ref().filter(|_| f.verdict == bios::Verdict::Newer)
    }

    pub fn new_drivers(&self) -> impl Iterator<Item = &drivers::Item> {
        self.drivers.iter().flatten().filter(|i| i.status == drivers::Status::Newer)
    }

    pub fn new_app(&self) -> Option<&str> {
        self.app.as_ref().ok()?.as_deref()
    }

    /// Number of updates to point out.
    pub fn newer(&self) -> usize {
        usize::from(self.new_bios().is_some()) + self.new_drivers().count() + usize::from(self.new_app().is_some())
    }

    /// Every part was checked and nothing newer exists.
    pub fn all_current(&self) -> bool {
        let bios = match &self.bios {
            Ok(Some(f)) => f.verdict == bios::Verdict::Current,
            Ok(None) | Err(_) => false,
        };
        bios && self.drivers.is_ok() && self.app.is_ok() && self.newer() == 0
    }

    /// Short text that changes with every new version, so the same one is
    /// announced only once.
    pub fn signature(&self) -> String {
        let mut v: Vec<String> = self.new_drivers().map(|i| format!("{}={}", i.name, i.latest)).collect();
        v.extend(self.new_bios().map(|b| format!("BIOS={}", b.name)));
        v.extend(self.new_app().map(|a| format!("GCC LITE={a}")));
        v.sort();
        v.join(";").replace(['\r', '\n'], " ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bios::{Finding, Verdict, Version, Why};

    fn finding(verdict: Verdict) -> Finding {
        let v = |n: &str| Version { name: n.into(), date: None };
        Finding { installed: v("F12"), latest: Some(v("F13")), verdict, file: None, unlisted: true }
    }

    #[test]
    fn only_a_complete_check_is_up_to_date() {
        let ok = Report { bios: Ok(Some(finding(Verdict::Current))), drivers: Ok(vec![]), app: Ok(None) };
        assert!(ok.all_current() && ok.newer() == 0 && ok.signature().is_empty());
        for r in [
            Report { bios: Err(NetError::BadData), ..ok.clone() },
            Report { bios: Ok(None), ..ok.clone() },
            Report { bios: Ok(Some(finding(Verdict::Unknown(Why::NotListed)))), ..ok.clone() },
            Report { bios: Ok(Some(finding(Verdict::ListCurrent))), ..ok.clone() },
            Report { bios: Ok(Some(finding(Verdict::Newer))), ..ok.clone() },
            Report { drivers: Err(NetError::BadData), ..ok.clone() },
            Report { app: Err(NetError::BadData), ..ok.clone() },
            Report { app: Ok(Some("9.0.0".into())), ..ok.clone() },
        ] {
            assert!(!r.all_current(), "{r:?}");
        }
    }

    #[test]
    fn the_signature_names_every_new_version() {
        let r = Report { bios: Ok(Some(finding(Verdict::Newer))), drivers: Ok(vec![]), app: Ok(Some("1.1.0".into())) };
        assert_eq!((r.newer(), r.signature().as_str()), (2, "BIOS=F13;GCC LITE=1.1.0"));
    }

    /// Talks to the real servers: `cargo test live_check -- --ignored --nocapture`
    #[test]
    #[ignore = "needs the network"]
    fn live_check() {
        let board = crate::hw::board::read();
        println!("{board:?}");
        let r = check(&board);
        println!("{:#?}\napp: {:?}", r.bios, r.app);
        for i in r.drivers.unwrap() {
            println!(
                "{:?} {} have={:?} running={:?} latest={}\n    {:?}",
                i.status, i.name, i.installed, i.running, i.latest, i.url
            );
        }
    }

    /// The same check for other boards: `GCC_LITE_BOARDS="model|bios|mm/dd/yyyy|tag;…"`
    #[test]
    #[ignore = "needs the network"]
    fn live_boards() {
        let client = Client::new(GIGABYTE).unwrap();
        for b in std::env::var("GCC_LITE_BOARDS").unwrap_or_default().split(';').filter(|b| !b.is_empty()) {
            let p: Vec<&str> = b.split('|').collect();
            let board = Board {
                maker: "Gigabyte Technology Co., Ltd.".into(),
                model: p[0].into(),
                bios: p[1].into(),
                bios_date: super::super::date::Date::from_smbios(p[2]),
                tag: p.get(3).filter(|t| !t.is_empty()).map(|t| t.to_string()),
                ..Board::default()
            };
            let f = bios::check(&client, &board).unwrap().unwrap();
            println!("{b}: {:?} {:?} unlisted={} {:?}", f.verdict, f.latest, f.unlisted, f.file);
        }
    }
}
