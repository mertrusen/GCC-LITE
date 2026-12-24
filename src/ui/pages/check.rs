//! What is wrong with this computer, in plain words, and what helps.

use super::super::gfx::{Font, Rect, lerp, rect};
use super::super::kit::{Look, Ui, icon, id};
use super::super::{Action, App, Page, hw_error};
use super::header;
use crate::disk::Verdict;
use crate::events::{self, Crash};
use crate::hw::HwError;
use crate::hw::board::FANS;
use crate::hw::curve::Role;
use crate::lang::{day, fill, pick};
use crate::memory::{self, Hint};
use crate::rivals::{self, Rivals};
use crate::t;
use crate::worker::{PROCESSOR, State, Status};

/// Time between two looks at what else is running, while the window is open, ms
pub const EVERY_MS: u32 = 10_000;
/// The same while it is closed
pub const CLOSED_MS: u32 = 300_000;
/// From here on a processor slows itself down.
const HOT: i16 = 95;
/// So many samples in a row show that a header has a fan. An empty one picks up
/// interference now and then, and seems to turn for a moment.
const STEADY: u8 = 30;
/// So many without a pulse show that the fan has stopped.
const STILL: u8 = 5;

/// What has to be read for this page alone
#[derive(Clone, Default, Debug)]
pub struct Facts {
    pub rivals: Rivals,
    pub crash: Option<Crash>,
}

impl Facts {
    /// Takes some milliseconds, so it runs on a thread of its own.
    pub fn read() -> Facts {
        Facts { rivals: rivals::look(), crash: events::last_crash() }
    }
}

#[derive(Default)]
pub struct View {
    /// `None` until it was read
    pub facts: Option<Facts>,
    fans: [Turning; FANS],
    /// Number of the last sample that was looked at
    samples: u32,
    /// Closing GCC takes a moment
    pub busy: bool,
}

/// Whether there is a fan, and whether it turns
#[derive(Clone, Copy, Default)]
struct Turning {
    /// Samples in a row with the fan turning, up to [`STEADY`]
    on: u8,
    /// Samples in a row without a pulse, up to [`STILL`]
    off: u8,
    there: bool,
}

impl Turning {
    fn see(&mut self, rpm: u16) {
        if rpm > 0 {
            (self.on, self.off) = ((self.on + 1).min(STEADY), 0);
            self.there |= self.on == STEADY;
        } else {
            (self.on, self.off) = (0, (self.off + 1).min(STILL));
        }
    }

    fn has_stopped(self) -> bool {
        self.there && self.off == STILL
    }
}

impl View {
    pub fn watch(&mut self, hw: &State) {
        let Some(sample) = hw.sample else { return };
        // The state also changes for other reasons.
        if std::mem::replace(&mut self.samples, hw.samples) == hw.samples {
            return;
        }
        for (fan, rpm) in self.fans.iter_mut().zip(sample.rpm) {
            fan.see(rpm);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Level {
    Good,
    /// Could be better
    Hint,
    /// Should be changed
    Warn,
    Bad,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fix {
    Nothing,
    CloseGcc,
    Elevate,
    Go(Page),
    /// It was read; do not show it again
    Seen(u64),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Finding {
    pub level: Level,
    pub title: String,
    pub text: String,
    pub fix: Fix,
}

impl Finding {
    fn good(title: impl Into<String>) -> Finding {
        Finding { level: Level::Good, title: title.into(), text: String::new(), fix: Fix::Nothing }
    }

    fn new(level: Level, title: impl Into<String>, text: impl Into<String>, fix: Fix) -> Finding {
        Finding { level, title: title.into(), text: text.into(), fix }
    }
}

impl App {
    /// Everything that was looked at, the worst first.
    pub fn findings(&self) -> Vec<Finding> {
        let mut all = Vec::new();
        self.about_rivals(&mut all);
        self.about_fans(&mut all);
        self.about_memory(&mut all);
        self.about_drives(&mut all);
        self.about_crashes(&mut all);
        self.about_updates(&mut all);
        all.sort_by_key(|f| std::cmp::Reverse(f.level));
        all
    }

    /// Those that should be changed
    pub fn problems(&self) -> usize {
        self.findings().iter().filter(|f| f.level >= Level::Warn).count()
    }

    fn about_rivals(&self, all: &mut Vec<Finding>) {
        let Some(facts) = &self.check.facts else { return };
        let Rivals { gcc, others } = &facts.rivals;
        if *gcc {
            all.push(Finding::new(
                Level::Bad,
                t!("GIGABYTE Control Center arkada açık", "GIGABYTE Control Center is open in the background"),
                t!(
                    "Işıklar yanıp sönebilir. Buradan kapatınca Windows ile de başlamaz.",
                    "The lights can flicker. If you close it here, it no longer starts with Windows."
                ),
                Fix::CloseGcc,
            ));
        }
        for name in others {
            all.push(Finding::new(
                Level::Hint,
                fill(t!("Açık olan başka program: {0}", "Another program is open: {0}"), &[name]),
                t!("Işıklar titriyorsa ikisinden birini kapat.", "If the lights flicker, close one of the two."),
                Fix::Nothing,
            ));
        }
        if !*gcc && others.is_empty() {
            all.push(Finding::good(t!(
                "Işıklara ve fanlara karışan başka program yok",
                "No other program controls the lights or fans"
            )));
        }
    }

    fn about_fans(&self, all: &mut Vec<Finding>) {
        match self.hw.status {
            Status::Ready => {}
            Status::Opening => return,
            Status::Failed(HwError::AccessDenied) => {
                return all.push(Finding::new(
                    Level::Warn,
                    t!("Yönetici izni yok", "No administrator rights"),
                    t!(
                        "Fanlar, sıcaklıklar ve voltajlar bu izin olmadan okunamaz ve ayarlanamaz.",
                        "Fans, temperatures and voltages cannot be read or set without them."
                    ),
                    Fix::Elevate,
                ));
            }
            // A board of another brand is nothing that could be repaired.
            Status::Failed(HwError::NoInterface) => return,
            Status::Failed(e) => {
                return all.push(Finding::new(
                    Level::Warn,
                    t!("Fan çipine ulaşılamıyor", "The fan chip cannot be reached"),
                    hw_error(e),
                    Fix::Nothing,
                ));
            }
        }
        let Some(sample) = self.hw.sample else { return };
        if let Some(t) = sample.temps[PROCESSOR] {
            all.push(if t >= HOT {
                Finding::new(
                    Level::Bad,
                    fill(t!("İşlemci çok sıcak: {0} °C", "The processor is very hot: {0} °C"), &[&t]),
                    t!(
                        "Pompa ve fan dönüyor mu bak, tozunu temizle.",
                        "Check that the pump and the fan spin, and clean off the dust."
                    ),
                    Fix::Go(Page::Fans),
                )
            } else {
                Finding::good(fill(
                    t!("İşlemci sıcaklığı normal: {0} °C", "Processor temperature is normal: {0} °C"),
                    &[&t],
                ))
            });
        }
        // A fan that never moved is just not there.
        let vital = |&ch: &usize| matches!(self.role(ch), Some(Role::Cpu | Role::Pump)) && self.check.fans[ch].there;
        let (on, off): (Vec<usize>, Vec<usize>) =
            self.hw.channels.iter().copied().filter(vital).partition(|&ch| !self.check.fans[ch].has_stopped());
        for ch in off.iter().copied().filter(|&ch| self.hw.fans[ch].is_none_or(|f| f.stop.is_none())) {
            let name = self.hw.labels.and_then(|l| l.fans[ch]).map_or(t!("Fan", "Fan"), |f| pick(f.0));
            all.push(Finding::new(
                Level::Bad,
                fill(t!("Dönmüyor: {0}", "Not spinning: {0}"), &[&name]),
                t!("Bilgisayarı kapatıp kablosuna bak.", "Shut the computer down and check its cable."),
                Fix::Go(Page::Fans),
            ));
        }
        if !on.is_empty() && off.is_empty() {
            all.push(Finding::good(t!("İşlemci soğutucusu dönüyor", "The processor cooler is spinning")));
        }
    }

    fn about_memory(&self, all: &mut Vec<Finding>) {
        let Some(slots) = self.memory.slots.as_deref().filter(|s| !s.is_empty()) else { return };
        let hints = memory::hints(slots);
        for hint in &hints {
            all.push(match hint {
                Hint::Slow(rated, now) => Finding::new(
                    Level::Warn,
                    fill(
                        t!("RAM yavaş çalışıyor: {1} yerine {0} MT/s", "Memory runs at {0} instead of {1} MT/s"),
                        &[now, rated],
                    ),
                    t!("BIOS'ta EXPO ya da XMP profilini aç.", "Turn on the EXPO or XMP profile in the BIOS."),
                    Fix::Go(Page::Memory),
                ),
                Hint::OneChannel(_) => Finding::new(
                    Level::Hint,
                    t!("RAM tek kanalda çalışıyor", "Memory runs in one channel"),
                    t!("Aynı modülden bir tane daha tak.", "Add a second module of the same kind."),
                    Fix::Go(Page::Memory),
                ),
            });
        }
        if !hints.iter().any(|h| matches!(h, Hint::Slow(..))) {
            all.push(Finding::good(t!("RAM tam hızında çalışıyor", "Memory runs at full speed")));
        }
    }

    fn about_drives(&self, all: &mut Vec<Finding>) {
        let Some(list) = &self.disks.list else { return };
        if let Some((d, v)) = self.disks.worst() {
            all.push(Finding::new(
                if v == Verdict::Bad { Level::Bad } else { Level::Warn },
                fill(t!("Bu disk dikkat istiyor: {0}", "This drive needs attention: {0}"), &[&d.model]),
                t!("Önce önemli dosyalarını yedekle.", "Back up your important files first."),
                Fix::Go(Page::Disks),
            ));
        } else if list.iter().any(|d| d.health.is_some()) {
            all.push(Finding::good(t!("Diskler iyi durumda", "Drives in good health")));
        }
    }

    fn about_crashes(&self, all: &mut Vec<Finding>) {
        let Some(facts) = &self.check.facts else { return };
        let Some(crash) = facts.crash.filter(|c| c.at > self.cfg.crash_seen) else {
            return all.push(Finding::good(t!("Son 7 günde ani kapanma yok", "No sudden shutdown in the last 7 days")));
        };
        let (d, m, hour, minute) = events::date(crash.at);
        let when = format!("{} {hour:02}:{minute:02}", day(m, d));
        let (title, text) = if crash.code == 0 {
            (
                t!("Bilgisayar birden kapanmış", "The computer went off suddenly"),
                fill(
                    t!(
                        "Yeniden açılış: {0}. Elektrik kesilmediyse güç kablosuna bak. Tekrarlarsa ilk şüpheli güç kaynağı.",
                        "Started again: {0}. If there was no power cut, check the power cable. If it happens again, suspect the power supply."
                    ),
                    &[&when],
                ),
            )
        } else {
            (
                t!("Windows mavi ekranla çökmüş", "Windows crashed with a blue screen"),
                fill(
                    t!(
                        "Yeniden açılış: {0}. Hata kodu: {1}. Sürücüleri ve BIOS'u güncelle.",
                        "Started again: {0}. Error code: {1}. Update the drivers and the BIOS."
                    ),
                    &[&when, &format!("0x{:X}", crash.code)],
                ),
            )
        };
        all.push(Finding::new(Level::Warn, title, text, Fix::Seen(crash.at)));
    }

    fn about_updates(&self, all: &mut Vec<Finding>) {
        let Some(report) = &self.updates.report else { return };
        if let Some(bios) = report.new_bios() {
            all.push(Finding::new(
                Level::Hint,
                fill(t!("BIOS için yeni sürüm var: {0}", "New BIOS version: {0}"), &[&bios.name]),
                t!(
                    "Güncelleme BIOS ayarlarını sıfırlar, EXPO'yu sonra yeniden aç.",
                    "The update resets the BIOS settings. Turn EXPO on again afterwards."
                ),
                Fix::Go(Page::Updates),
            ));
        } else if report.all_current() {
            all.push(Finding::good(t!("BIOS ve sürücüler güncel", "BIOS and drivers are up to date")));
        }
    }

    pub fn fix(&mut self, fix: Fix) {
        match fix {
            Fix::Nothing => {}
            Fix::CloseGcc => self.act(Action::CloseGcc),
            Fix::Elevate => self.act(Action::Elevate),
            Fix::Go(page) => self.go(page),
            Fix::Seen(at) => {
                self.cfg.crash_seen = at;
                self.act(Action::Save);
            }
        }
    }
}

/// Icon and label of the button for a fix
fn way(fix: Fix) -> Option<(&'static str, &'static str)> {
    Some(match fix {
        Fix::Nothing => return None,
        Fix::CloseGcc => (icon::CHECK, t!("Kapat", "Close it")),
        Fix::Elevate => (icon::SHIELD, t!("Yönetici olarak aç", "Restart as administrator")),
        Fix::Go(page) => (icon::NEXT, page.title()),
        Fix::Seen(_) => (icon::CHECK, t!("Tamam, gizle", "Got it")),
    })
}

/// One finding: what it is on the left, the way out on the right.
fn problem(app: &mut App, ui: &mut Ui, r: Rect, f: &Finding, n: usize) {
    let p = ui.p;
    let ink = match f.level {
        Level::Bad => p.bad,
        Level::Warn => p.warn,
        _ => p.accent,
    };
    ui.c.card(r, 10.0, p.card, lerp(p.border, ink, 0.35));
    ui.c.round(rect(r.x, r.y + 14.0, 3.0, r.h - 28.0), 1.5, ink);
    let mut b = r.pad(18.0, 14.0);
    let mark = if f.level == Level::Hint { icon::INFO } else { icon::WARN };
    ui.center(b.left(22.0).top(24.0), mark, Font::Icon, ink);
    b.left(12.0);
    if let Some((mark, label)) = way(f.fix) {
        let w = ui.button_width(mark, label);
        let side = b.take_right(w);
        b.take_right(18.0);
        ui.enabled = !(f.fix == Fix::CloseGcc && app.check.busy);
        let look = if f.level == Level::Hint { Look::Normal } else { Look::Primary };
        if ui.button(rect(side.x, r.y + (r.h - 34.0) / 2.0, w, 34.0), id("fix", n), mark, label, look) {
            app.fix(f.fix);
        }
        ui.enabled = true;
    }
    ui.text(b.top(24.0), &f.title, Font::Title, p.text);
    b.gap(4.0);
    ui.c.paragraph(b, &f.text, Font::Body, p.dim);
}

fn height(ui: &Ui, w: f32, f: &Finding) -> f32 {
    let side = way(f.fix).map_or(0.0, |(mark, label)| ui.button_width(mark, label) + 18.0);
    let text = ui.c.paragraph_height(w - 36.0 - 34.0 - side, &f.text, Font::Body);
    (text + 28.0 + 28.0).max(66.0)
}

pub fn draw(app: &mut App, ui: &mut Ui, r: Rect) {
    let p = ui.p;
    let all = app.findings();
    let count = all.iter().filter(|f| f.level >= Level::Warn).count();
    let sub = match (count, app.check.facts.is_some()) {
        (_, false) => t!("Bakılıyor…", "Looking…").to_owned(),
        (0, _) => t!("Düzeltilmesi gereken bir şey yok.", "Nothing needs to be fixed.").to_owned(),
        (n, _) => fill(t!("Düzeltilmesi iyi olacak: {0}", "Worth fixing: {0}"), &[&n]),
    };
    let r = header(ui, r, t!("Sorunlar ve çözümler", "Problems and solutions"), &sub);
    let (good, open): (Vec<Finding>, Vec<Finding>) = all.into_iter().partition(|f| f.level == Level::Good);
    const LINE: f32 = 30.0;
    // The scroll bar may take some of the width.
    let heights: Vec<f32> = open.iter().map(|f| height(ui, r.w - 12.0, f)).collect();
    let fine = if good.is_empty() { 0.0 } else { 28.0 + 30.0 + LINE * good.len() as f32 };
    let whole = heights.iter().map(|h| h + 12.0).sum::<f32>() + fine;
    ui.scroll(id("check", 0), r, whole, |ui, mut b| {
        for (i, (f, h)) in open.iter().zip(heights).enumerate() {
            problem(app, ui, b.top(h), f, i);
            b.gap(12.0);
        }
        if good.is_empty() {
            return;
        }
        let c = b.top(fine);
        ui.card(c);
        let mut c = c.pad(18.0, 14.0);
        ui.text(c.top(30.0), t!("Yolunda olanlar", "All good"), Font::Title, p.text);
        for f in &good {
            let mut line = c.top(LINE);
            ui.center(line.left(22.0), icon::CHECK, Font::Icon, p.accent);
            line.left(12.0);
            ui.text(line, &f.title, Font::Body, p.text);
        }
    });
}

/// The worst problem as one line for the first page. `false` if there is none.
pub fn banner(app: &mut App, ui: &mut Ui, r: Rect) -> bool {
    let all = app.findings();
    let open = all.iter().filter(|f| f.level >= Level::Warn).count();
    let Some(f) = all.first().filter(|f| f.level >= Level::Warn) else { return false };
    let p = ui.p;
    let (fill_ink, ink) =
        if f.level == Level::Bad { (lerp(p.card, p.bad, 0.12), p.bad) } else { (p.warn_soft, p.warn) };
    ui.c.card(r, 9.0, fill_ink, lerp(fill_ink, ink, 0.35));
    let mut b = r.pad(14.0, 0.0);
    ui.center(b.left(22.0), icon::WARN, Font::Icon, ink);
    b.left(10.0);
    let label = if open > 1 {
        fill(t!("Hepsini gör ({0})", "See all ({0})"), &[&open])
    } else {
        t!("Çözümü gör", "See the solution").to_owned()
    };
    let w = ui.button_width("", &label);
    let side = b.take_right(w);
    if ui.button(rect(side.x, r.y + (r.h - 30.0) / 2.0, w, 30.0), id("banner", 0), "", &label, Look::Normal) {
        app.go(Page::Check);
    }
    b.take_right(12.0);
    ui.text(b, &f.title, Font::Strong, p.text);
    true
}

#[cfg(test)]
pub mod tests {
    use super::super::super::shots::demo;
    use super::*;

    /// Everything that can be wrong at once
    /// The same values, `times` more
    fn measure(a: &mut App, times: u8) {
        for _ in 0..times {
            a.hw.samples += 1;
            a.check.watch(&a.hw);
        }
    }

    pub fn healthy(a: &mut App) {
        a.check.facts = Some(Facts::default());
        measure(a, STEADY);
    }

    pub fn trouble(a: &mut App) {
        let rivals = Rivals { gcc: true, others: vec!["OpenRGB"] };
        a.check.facts = Some(Facts { rivals, crash: Some(Crash { at: 134_425_325_860_000_000, code: 0 }) });
        measure(a, STEADY);
        let slots = a.memory.slots.as_mut().unwrap();
        slots[3].module = None;
        slots[1].module.as_mut().unwrap().speed = 4800;
    }

    #[test]
    fn a_healthy_computer_has_no_problems() {
        let mut a = demo();
        healthy(&mut a);
        a.cfg.crash_seen = 0;
        assert_eq!(a.problems(), 0, "{:?}", a.findings());
        assert!(a.findings().iter().filter(|f| f.level == Level::Good).count() >= 5);
    }

    #[test]
    fn problems_come_with_a_way_out() {
        let mut a = demo();
        trouble(&mut a);
        let all = a.findings();
        assert_eq!((all[0].level, all[0].fix), (Level::Bad, Fix::CloseGcc));
        assert!(all.is_sorted_by_key(|f| std::cmp::Reverse(f.level)));
        assert!(all.iter().all(|f| (f.level == Level::Good) == f.text.is_empty()));
        assert!(all.iter().any(|f| f.fix == Fix::Go(Page::Memory) && f.level == Level::Warn));
        a.fix(Fix::CloseGcc);
        assert!(matches!(a.actions[..], [Action::CloseGcc]));
        // What was read does not come back.
        let seen = all.iter().find_map(|f| matches!(f.fix, Fix::Seen(_)).then_some(f.fix)).unwrap();
        a.fix(seen);
        assert!(!a.findings().iter().any(|f| matches!(f.fix, Fix::Seen(_))));
    }

    #[test]
    fn a_pump_that_stops_is_noticed() {
        let mut a = demo();
        healthy(&mut a);
        let vital = |a: &App, there| {
            let mut all = a.hw.channels.iter().copied();
            let of = |&c: &usize| matches!(a.role(c), Some(Role::Cpu | Role::Pump)) && a.check.fans[c].there == there;
            all.find(of).unwrap()
        };
        let ch = vital(&a, true);
        let rpm = std::mem::take(&mut a.hw.sample.as_mut().unwrap().rpm[ch]);
        measure(&mut a, STILL - 1);
        assert_eq!(a.problems(), 0, "a pulse can be missed");
        // Something else has changed, this is not a new sample.
        a.check.watch(&a.hw);
        assert_eq!(a.problems(), 0);
        measure(&mut a, 1);
        assert_eq!((a.findings()[0].level, a.problems()), (Level::Bad, 1));
        a.hw.sample.as_mut().unwrap().rpm[ch] = rpm;
        measure(&mut a, 1);
        assert_eq!(a.problems(), 0, "it turns again");
        // Interference on an empty header
        let empty = vital(&a, false);
        for _ in 0..50 {
            a.hw.sample.as_mut().unwrap().rpm[empty] = 1200;
            measure(&mut a, 3);
            a.hw.sample.as_mut().unwrap().rpm[empty] = 0;
            measure(&mut a, STILL);
            assert_eq!(a.problems(), 0);
        }
        a.hw.sample.as_mut().unwrap().temps[PROCESSOR] = Some(97);
        assert_eq!(a.findings()[0].fix, Fix::Go(Page::Fans));
    }
}
