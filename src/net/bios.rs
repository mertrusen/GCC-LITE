//! BIOS update check.
//!
//! A wrong answer here is worse than none, so nothing is guessed. Two official
//! sources are combined:
//!
//! 1. the version list GIGABYTE publishes for GCC, and
//! 2. the files on GIGABYTE's download server.
//!
//! The list alone is not enough: it can trail the server by weeks. File names
//! follow a fixed scheme, so later versions can be asked for directly. That
//! only means something when the scheme is proven for this board, which is why
//! the listed (or installed) version is looked up first. Whenever a step cannot
//! be completed the verdict is [`Verdict::Unknown`], never "up to date".

use std::cmp::Ordering;

use super::date::Date;
use super::http::{Client, File, NetError};
use crate::hw::board::Board;

const LIST: &str = "/FileList/Swhttp/DriverUpd/BIOS/ver2.ini";
const LIST_LIMIT: usize = 4 << 20;
/// Smallest plausible BIOS package. Anything below is an error page.
const MIN_SIZE: u32 = 1 << 20;
/// How many version numbers may be skipped between two releases.
const LOOK_AHEAD: u32 = 4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    /// A later version is published.
    Newer,
    /// List and server agree: nothing later is published.
    Current,
    /// The list has nothing later, but the server could not be searched.
    ListCurrent,
    Unknown(Why),
}

/// Why there is no verdict.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Why {
    /// GIGABYTE's list does not cover this board.
    NotListed,
    /// The board exists in several revisions and this one could not be told apart.
    Revision,
    /// Installed and published version cannot be put in order.
    Format,
    /// The download server did not give a usable answer.
    Server(NetError),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Version {
    pub name: String,
    pub date: Option<Date>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Finding {
    pub installed: Version,
    /// Latest published version, as far as it is known.
    pub latest: Option<Version>,
    pub verdict: Verdict,
    /// Path of the package on the download server; only set when it exists.
    pub file: Option<String>,
    /// On the server but not in GIGABYTE's list yet.
    pub unlisted: bool,
}

/// The two things the check needs from the outside; replaced in tests.
pub trait Server {
    fn list(&self) -> Result<String, NetError>;
    fn head(&self, path: &str) -> Result<Option<File>, NetError>;
}

impl Server for Client {
    fn list(&self) -> Result<String, NetError> {
        Ok(super::decode(&self.get(LIST, LIST_LIMIT)?))
    }

    fn head(&self, path: &str) -> Result<Option<File>, NetError> {
        Client::head(self, path)
    }
}

/// `None` when Windows does not know the installed version.
pub fn check(server: &impl Server, board: &Board) -> Result<Option<Finding>, NetError> {
    if board.bios.is_empty() || board.model.is_empty() {
        return Ok(None);
    }
    let list = parse_list(&server.list()?);
    if list.len() < 20 {
        // A maintenance page or a new format must not look like "not listed".
        return Err(NetError::BadData);
    }
    let search = Search { server, board };
    let by_tag = board.tag.as_deref().and_then(|t| list.iter().find(|e| e.tag.eq_ignore_ascii_case(t)));
    Ok(Some(match by_tag {
        Some(e) => search.listed(e),
        None => search.unlisted(&list),
    }))
}

struct Search<'a, S> {
    server: &'a S,
    board: &'a Board,
}

impl<S: Server> Search<'_, S> {
    fn finding(&self, verdict: Verdict, latest: Option<Version>, file: Option<String>, unlisted: bool) -> Finding {
        let installed = Version { name: self.board.bios.clone(), date: self.board.bios_date };
        Finding { installed, latest, verdict, file, unlisted }
    }

    fn unknown(&self, why: Why) -> Finding {
        self.finding(Verdict::Unknown(why), None, None, false)
    }

    /// A package on the server. Something far too small is not a BIOS.
    fn package(&self, path: &str) -> Result<Option<File>, NetError> {
        match self.server.head(path)? {
            Some(f) if f.size < MIN_SIZE => Err(NetError::BadData),
            f => Ok(f),
        }
    }

    /// The latest version after `from` that is on the server.
    fn later(&self, scheme: Scheme, from: &str) -> Result<Option<Version>, NetError> {
        let mut best: Option<Version> = None;
        // Each hit moves the window on; the bound only guards against a server
        // that claims to have every file.
        for _ in 0..12 {
            let from = best.as_ref().map_or(from, |b| &b.name).to_string();
            let before = best.clone();
            for name in next_versions(&from) {
                if let Some(f) = self.package(&scheme.path(&name))? {
                    best = Some(Version { name, date: f.modified });
                }
            }
            if best == before {
                return Ok(best);
            }
        }
        Err(NetError::BadData)
    }

    /// The board is on GIGABYTE's list.
    fn listed(&self, e: &Entry) -> Finding {
        let have = &self.board.bios;
        let scheme = Scheme { model: &e.name, tag: Some(&e.tag) };
        let path = scheme.path(&e.version);
        let listed = |date| Version { name: e.version.clone(), date };
        // Without the server, the list alone can only prove "newer".
        let list_only = |otherwise| {
            let newer = compare(&e.version, have) == Some(Ordering::Greater);
            self.finding(if newer { Verdict::Newer } else { otherwise }, Some(listed(None)), None, false)
        };
        let package = match self.package(&path) {
            Ok(Some(f)) => f,
            // The file has a name that cannot be derived.
            Ok(None) => {
                return match compare(&e.version, have) {
                    Some(_) => list_only(Verdict::ListCurrent),
                    None => list_only(Verdict::Unknown(Why::Format)),
                };
            }
            Err(n) => return list_only(Verdict::Unknown(Why::Server(n))),
        };
        let ahead = compare(have, &e.version) == Some(Ordering::Greater);
        match self.later(scheme, if ahead { have } else { &e.version }) {
            Ok(Some(v)) => {
                let path = scheme.path(&v.name);
                self.judge(v, path, true)
            }
            // Installed is ahead of the list. If it is published, it is the latest.
            Ok(None) if ahead => match self.package(&scheme.path(have)) {
                Ok(Some(f)) => self.judge(Version { name: have.clone(), date: f.modified }, scheme.path(have), true),
                _ => self.judge(listed(package.modified), path, false),
            },
            Ok(None) => self.judge(listed(package.modified), path, false),
            Err(n) => {
                let mut f = self.judge(listed(package.modified), path, false);
                if f.verdict != Verdict::Newer {
                    f.verdict = Verdict::Unknown(Why::Server(n));
                }
                f
            }
        }
    }

    /// `latest` is the last version found with a proven naming scheme.
    fn judge(&self, latest: Version, path: String, unlisted: bool) -> Finding {
        let verdict = match compare(&latest.name, &self.board.bios) {
            None => Verdict::Unknown(Why::Format),
            // A package that is older than the installed build cannot be an update.
            Some(Ordering::Greater) if matches!((latest.date, self.board.bios_date), (Some(a), Some(b)) if a < b) => {
                Verdict::Unknown(Why::Format)
            }
            Some(Ordering::Greater) => Verdict::Newer,
            Some(_) => Verdict::Current,
        };
        self.finding(verdict, Some(latest), Some(path), unlisted)
    }

    /// No list entry carries the board's tag. The list may still know the model,
    /// and the server may still have its files.
    fn unlisted(&self, list: &[Entry]) -> Finding {
        let (model, have) = (&self.board.model, &self.board.bios);
        let same_name: Vec<&Entry> = list.iter().filter(|e| same_model(&e.name, model)).collect();
        let tags: Vec<&str> = match &self.board.tag {
            Some(t) => vec![t],
            None => same_name.iter().map(|e| e.tag.as_str()).collect(),
        };
        // Which tag has a package for the installed version? Exactly one must.
        let mut hits = Vec::new();
        for tag in tags {
            let scheme = Scheme { model, tag: Some(tag) };
            match self.package(&scheme.path(have)) {
                Ok(Some(f)) => hits.push((tag, f)),
                Ok(None) => {}
                Err(n) => return self.unknown(Why::Server(n)),
            }
        }
        if let [(tag, f)] = hits[..] {
            if let Some(e) = same_name.iter().find(|e| e.tag == tag) {
                return self.listed(e);
            }
            let scheme = Scheme { model, tag: Some(tag) };
            return match self.later(scheme, have) {
                Ok(Some(v)) => {
                    let path = scheme.path(&v.name);
                    self.judge(v, path, true)
                }
                Ok(None) => self.judge(Version { name: have.clone(), date: f.modified }, scheme.path(have), true),
                Err(n) => self.unknown(Why::Server(n)),
            };
        }
        if !same_name.is_empty() {
            return self.unknown(Why::Revision);
        }
        // Boards from before 2022: their file names had no tag until mid-2023.
        // A hit proves "newer"; no hit proves nothing.
        let scheme = Scheme { model, tag: None };
        match self.later(scheme, have) {
            Ok(Some(v)) => {
                let path = scheme.path(&v.name);
                self.judge(v, path, true)
            }
            Ok(None) => self.unknown(Why::NotListed),
            Err(n) => self.unknown(Why::Server(n)),
        }
    }
}

// ---------------------------------------------------------------- list

#[derive(Debug, PartialEq)]
struct Entry {
    tag: String,
    /// Model name without the revision.
    name: String,
    version: String,
}

fn parse_list(text: &str) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    let keep = |e: &Entry| !e.name.is_empty() && !e.version.is_empty();
    for line in text.lines().map(str::trim) {
        if let Some(section) = line.strip_prefix('[') {
            if out.last().is_some_and(|e| !keep(e)) {
                out.pop();
            }
            out.push(Entry { tag: section.trim_end_matches(']').into(), name: String::new(), version: String::new() });
        } else if let (Some(e), Some((key, value))) = (out.last_mut(), line.split_once('=')) {
            match key.trim() {
                "NAME" => e.name = without_revision(value),
                "BIOSVer0" => e.version = value.trim().into(),
                _ => {}
            }
        }
    }
    out.retain(keep);
    out
}

/// `X870 … ICE(rev.1.x)` → `X870 … ICE`
fn without_revision(value: &str) -> String {
    let cut = value.to_ascii_lowercase().find("(rev").unwrap_or(value.len());
    value[..cut].trim().to_string()
}

fn same_model(a: &str, b: &str) -> bool {
    a.split_whitespace().map(str::to_ascii_lowercase).eq(b.split_whitespace().map(str::to_ascii_lowercase))
}

/// How a board's packages are named on the server.
#[derive(Clone, Copy)]
struct Scheme<'a> {
    model: &'a str,
    tag: Option<&'a str>,
}

impl Scheme<'_> {
    fn path(self, version: &str) -> String {
        let model = self.model.split_whitespace().collect::<Vec<_>>().join("-");
        let tag = self.tag.map_or(String::new(), |t| format!("{t}_"));
        // The folder is case sensitive, the file name is always lower case.
        format!("/FileList/BIOS/mb_bios_{}.zip", format!("{model}_{tag}{version}").to_ascii_lowercase())
    }
}

// ---------------------------------------------------------------- versions

/// `F13e`: series `F`, number 13, beta `e`. A few boards count with letters
/// instead (`FA`, `FB`, …, `FM`).
#[derive(Clone, PartialEq, Eq, Debug)]
struct Parts {
    series: String,
    letters: bool,
    number: u32,
    beta: String,
}

fn parse(v: &str) -> Option<Parts> {
    let v = v.trim();
    if !v.is_ascii() {
        return None;
    }
    let digits = v.find(|c: char| c.is_ascii_digit());
    let (series, letters, number, rest) = if let Some(d) = digits {
        let end = v[d..].find(|c: char| !c.is_ascii_digit()).map_or(v.len(), |n| d + n);
        (v[..d].to_ascii_uppercase(), false, v[d..end].parse().ok()?, &v[end..])
    } else {
        // The case matters: `Fa` would be the first beta, not version `FA`.
        let c = *v.as_bytes().get(1)?;
        if !v.starts_with('F') || !c.is_ascii_uppercase() {
            return None;
        }
        ("F".into(), true, u32::from(c), &v[2..])
    };
    let ok = (1..=2).contains(&series.len())
        && series.bytes().all(|c| c.is_ascii_uppercase())
        && rest.len() <= 2
        && rest.bytes().all(|c| c.is_ascii_alphabetic());
    ok.then(|| Parts { series, letters, number, beta: rest.to_ascii_lowercase() })
}

/// Orders two versions of the same board. A beta (`F13e`) comes before the
/// final version with the same number (`F13`). `None` when there is no order.
fn compare(a: &str, b: &str) -> Option<Ordering> {
    if a.trim().eq_ignore_ascii_case(b.trim()) {
        return Some(Ordering::Equal);
    }
    let (a, b) = (parse(a)?, parse(b)?);
    if a.series != b.series || a.letters != b.letters {
        return None;
    }
    let key = |p: &Parts| (p.number, p.beta.is_empty(), p.beta.clone());
    Some(key(&a).cmp(&key(&b)))
}

/// Final versions that may have been released after this one.
fn next_versions(v: &str) -> Vec<String> {
    let Some(p) = parse(v) else { return Vec::new() };
    let first = p.number + u32::from(p.beta.is_empty());
    (first..first + LOOK_AHEAD)
        .filter_map(|n| {
            if !p.letters {
                return Some(format!("{}{n}", p.series));
            }
            char::from_u32(n).filter(char::is_ascii_uppercase).map(|c| format!("{}{c}", p.series))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use Ordering::{Equal, Greater, Less};
    use std::cell::RefCell;

    #[test]
    fn versions_are_ordered() {
        for (a, b, want) in [
            ("F13", "F12", Greater),
            ("F9", "F10", Less),
            ("F13", "F13e", Greater),
            ("F13e", "F13d", Greater),
            ("F13e", "F12", Greater),
            ("FA4", "FA3", Greater),
            ("f12", "F12", Equal),
            ("FN", "FM", Greater),
            ("FM", "FMb", Greater),
            ("FB", "FMb", Less),
            ("1.0", "1.0", Equal),
        ] {
            assert_eq!(compare(a, b), Some(want), "{a} / {b}");
            assert_eq!(compare(b, a), Some(want.reverse()), "{b} / {a}");
        }
    }

    #[test]
    fn versions_without_an_order() {
        for (a, b) in [
            ("FA1", "F40"),
            ("FA", "F12"),
            ("FA", "FA1"),
            ("1.0", "F12"),
            ("", "F12"),
            ("Fa", "F1"),
            ("F12-özel", "F12"),
        ] {
            assert_eq!(compare(a, b), None, "{a} / {b}");
            assert_eq!(compare(b, a), None, "{b} / {a}");
        }
    }

    #[test]
    fn versions_to_look_for() {
        assert_eq!(next_versions("F13e"), ["F13", "F14", "F15", "F16"]);
        assert_eq!(next_versions("F12"), ["F13", "F14", "F15", "F16"]);
        assert_eq!(next_versions("FA4"), ["FA5", "FA6", "FA7", "FA8"]);
        assert_eq!(next_versions("FM"), ["FN", "FO", "FP", "FQ"]);
        assert_eq!(next_versions("FY"), ["FZ"]);
        assert!(next_versions("odd").is_empty());
    }

    const TAG: &str = "8ARPL327";
    const NAME: &str = "X870 AORUS ELITE WIFI7 ICE";

    /// A server with a list and a few files; remembers what it was asked for.
    #[derive(Default)]
    struct Fake {
        list: Option<String>,
        files: Vec<(String, File)>,
        broken: Vec<String>,
        asked: RefCell<Vec<String>>,
    }

    impl Fake {
        fn new(entries: &[(&str, &str, &str)]) -> Fake {
            let mut list = String::new();
            for i in 0..30 {
                list += &format!("[8AAAA{i:03}]\r\nNAME=OTHER {i}(rev.1.x)\r\nBIOSVer0=F3\r\n\r\n");
            }
            for (tag, name, v) in entries {
                list += &format!(
                    "[{tag}]\r\nNAME={name}\r\n0=AMD X870, AMI BIOS , Ver.{v}\r\n; Update time 2026-05-21\r\nBIOSVer0={v}\r\n\r\n"
                );
            }
            Fake { list: Some(list), ..Fake::default() }
        }

        fn file(mut self, model: &str, tag: Option<&str>, v: &str, day: (u16, u8, u8)) -> Fake {
            let f = File { size: 12 << 20, modified: Date::new(day.0, day.1, day.2) };
            self.files.push((Scheme { model, tag }.path(v), f));
            self
        }

        fn broken(mut self, v: &str) -> Fake {
            self.broken.push(Scheme { model: NAME, tag: Some(TAG) }.path(v));
            self
        }
    }

    impl Server for Fake {
        fn list(&self) -> Result<String, NetError> {
            self.list.clone().ok_or(NetError::Offline(12007))
        }

        fn head(&self, path: &str) -> Result<Option<File>, NetError> {
            self.asked.borrow_mut().push(path.into());
            if self.broken.iter().any(|b| b == path) {
                return Err(NetError::Status(503));
            }
            Ok(self.files.iter().find(|f| f.0 == path).map(|f| f.1))
        }
    }

    fn board(bios: &str, tag: Option<&str>) -> Board {
        Board {
            maker: "Gigabyte Technology Co., Ltd.".into(),
            model: NAME.into(),
            bios: bios.into(),
            bios_date: Date::new(2026, 10, 19),
            tag: tag.map(Into::into),
            ..Board::default()
        }
    }

    fn run(s: &Fake, b: &Board) -> Finding {
        check(s, b).unwrap().unwrap()
    }

    fn mine(listed: &str) -> Fake {
        Fake::new(&[(TAG, &format!("{NAME}(rev.1.x)"), listed)]).file(NAME, Some(TAG), listed, (2026, 6, 2))
    }

    /// The real situation of 2026-12-23: the list says F12, F13 is out.
    #[test]
    fn a_release_the_list_does_not_know_yet_is_found() {
        let s = mine("F12").file(NAME, Some(TAG), "F13", (2026, 12, 10));
        for have in ["F12", "F13e", "F11", "F4"] {
            let f = run(&s, &board(have, Some(TAG)));
            assert_eq!((f.verdict, f.unlisted), (Verdict::Newer, true), "{have}");
            assert_eq!(f.latest.unwrap(), Version { name: "F13".into(), date: Date::new(2026, 12, 10) });
            assert_eq!(f.file.unwrap(), "/FileList/BIOS/mb_bios_x870-aorus-elite-wifi7-ice_8arpl327_f13.zip");
        }
        let f = run(&s, &board("F13", Some(TAG)));
        assert_eq!((f.verdict, f.unlisted, f.latest.unwrap().name.as_str()), (Verdict::Current, true, "F13"));
        let f = run(&mine("F12"), &board("F12", Some(TAG)));
        assert_eq!((f.verdict, f.unlisted, f.latest.unwrap().name.as_str()), (Verdict::Current, false, "F12"));
    }

    #[test]
    fn skipped_numbers_do_not_hide_a_release() {
        let s = mine("F9").file(NAME, Some(TAG), "F12", (2026, 11, 1)).file(NAME, Some(TAG), "F15", (2026, 12, 1));
        assert_eq!(run(&s, &board("F9", Some(TAG))).latest.unwrap().name, "F15");
    }

    #[test]
    fn an_installed_beta_beyond_the_list_is_not_called_outdated() {
        let f = run(&mine("F12"), &board("F14b", Some(TAG)));
        assert_eq!((f.verdict, f.latest.unwrap().name.as_str()), (Verdict::Current, "F12"));
    }

    #[test]
    fn a_failed_lookup_is_never_up_to_date() {
        let old = Board { bios_date: Date::new(2026, 3, 1), ..board("F11", Some(TAG)) };
        let s = mine("F12").broken("F14");
        assert_eq!(run(&s, &board("F12", Some(TAG))).verdict, Verdict::Unknown(Why::Server(NetError::Status(503))));
        // Newer than the installed one is still newer.
        assert_eq!(run(&s, &old).verdict, Verdict::Newer);
        let s = mine("F12").broken("F12");
        assert_eq!(run(&s, &board("F12", Some(TAG))).verdict, Verdict::Unknown(Why::Server(NetError::Status(503))));
        assert_eq!(run(&s, &old).verdict, Verdict::Newer);
        assert_eq!(run(&s, &old).file, None, "no link that was not checked");
    }

    #[test]
    fn an_error_page_is_not_a_bios() {
        let mut s = mine("F12").file(NAME, Some(TAG), "F13", (2026, 12, 10));
        s.files[1].1.size = 5000;
        assert_eq!(run(&s, &board("F12", Some(TAG))).verdict, Verdict::Unknown(Why::Server(NetError::BadData)));
        // A server that answers every request with "yes" is not believed.
        struct Yes(Fake);
        impl Server for Yes {
            fn list(&self) -> Result<String, NetError> {
                self.0.list()
            }
            fn head(&self, _: &str) -> Result<Option<File>, NetError> {
                Ok(Some(File { size: 12 << 20, modified: None }))
            }
        }
        let f = check(&Yes(mine("F12")), &board("F12", Some(TAG))).unwrap().unwrap();
        assert_eq!(f.verdict, Verdict::Unknown(Why::Server(NetError::BadData)));
    }

    #[test]
    fn without_a_derivable_file_name_only_the_list_counts() {
        let s = Fake::new(&[(TAG, NAME, "F12")]);
        assert_eq!(run(&s, &board("F12", Some(TAG))).verdict, Verdict::ListCurrent);
        let f = run(&s, &board("F11", Some(TAG)));
        assert_eq!((f.verdict, f.file), (Verdict::Newer, None));
        assert_eq!(run(&s, &board("X1.2", Some(TAG))).verdict, Verdict::Unknown(Why::Format));
    }

    #[test]
    fn versions_that_cannot_be_ordered_are_reported_as_such() {
        let f = run(&mine("FA2"), &board("F12", Some(TAG)));
        assert_eq!((f.verdict, f.latest.unwrap().name.as_str()), (Verdict::Unknown(Why::Format), "FA2"));
        // Higher number, but the package is older than the installed build.
        let s = Fake::new(&[(TAG, NAME, "F12")]).file(NAME, Some(TAG), "F12", (2026, 1, 1));
        assert_eq!(run(&s, &board("F11", Some(TAG))).verdict, Verdict::Unknown(Why::Format));
    }

    #[test]
    fn revisions_are_told_apart_by_tag() {
        let two = [("8ARPL111", format!("{NAME}(rev.1.0x)")), ("8ARPL222", format!("{NAME}(rev.1.2x)"))];
        let s = || {
            Fake::new(&[(two[0].0, &two[0].1, "F42"), (two[1].0, &two[1].1, "FC4")])
                .file(NAME, Some("8ARPL111"), "F42", (2026, 6, 2))
                .file(NAME, Some("8ARPL222"), "FC3", (2026, 5, 2))
                .file(NAME, Some("8ARPL222"), "FC4", (2026, 6, 2))
        };
        let mut b = board("FC3", Some("8ARPL222"));
        b.bios_date = Date::new(2026, 4, 1);
        assert_eq!(run(&s(), &b).latest.unwrap().name, "FC4");
        // No tag, but only one revision has the installed version.
        b.tag = None;
        let f = run(&s(), &b);
        assert_eq!((f.verdict, f.latest.unwrap().name.as_str()), (Verdict::Newer, "FC4"));
        // The installed version fits none (or both).
        b.bios = "F1".into();
        assert_eq!(run(&s(), &b).verdict, Verdict::Unknown(Why::Revision));
        let both = s().file(NAME, Some("8ARPL222"), "F42", (2026, 6, 2));
        b.bios = "F42".into();
        assert_eq!(run(&both, &b).verdict, Verdict::Unknown(Why::Revision));
    }

    #[test]
    fn a_new_board_missing_from_the_list_is_looked_up_by_its_tag() {
        let s = Fake::new(&[]).file(NAME, Some(TAG), "F2", (2026, 11, 1)).file(NAME, Some(TAG), "F3", (2026, 12, 1));
        assert_eq!(run(&s, &board("F2", Some(TAG))).verdict, Verdict::Newer);
        assert_eq!(run(&s, &board("F3", Some(TAG))).verdict, Verdict::Current);
    }

    #[test]
    fn old_boards_can_be_outdated_but_never_up_to_date() {
        let mut b = board("F14", None);
        b.model = "B550M DS3H".into();
        b.bios_date = Date::new(2022, 1, 4);
        let s =
            Fake::new(&[]).file("B550M DS3H", None, "F14", (2022, 1, 20)).file("B550M DS3H", None, "F17", (2023, 6, 1));
        let f = run(&s, &b);
        assert_eq!((f.verdict, f.latest.unwrap().name.as_str()), (Verdict::Newer, "F17"));
        b.bios = "F17".into();
        assert_eq!(run(&s, &b).verdict, Verdict::Unknown(Why::NotListed));
    }

    #[test]
    fn broken_lists_are_errors() {
        let b = board("F12", Some(TAG));
        assert_eq!(check(&Fake::default(), &b), Err(NetError::Offline(12007)));
        for text in ["", "<html>maintenance</html>", "[8ARPL327]\nNAME=X\nBIOSVer0=F1"] {
            let s = Fake { list: Some(text.into()), ..Fake::default() };
            assert_eq!(check(&s, &b), Err(NetError::BadData), "{text}");
        }
        assert_eq!(check(&mine("F12"), &board("", Some(TAG))), Ok(None));
    }

    #[test]
    fn a_check_needs_only_a_few_requests() {
        let s = mine("F12").file(NAME, Some(TAG), "F13", (2026, 12, 10));
        run(&s, &board("F13e", Some(TAG)));
        assert!(s.asked.borrow().len() <= 12, "{}", s.asked.borrow().len());
    }
}
