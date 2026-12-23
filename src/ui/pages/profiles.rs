//! Fan profiles: what choosing and saving one does, and their line at the top of
//! the fan page.

use super::super::gfx::{Font, Rect, rect};
use super::super::kit::{Key, Look, Ui, icon, id};
use super::super::{Action, App, Page};
use crate::config::{NAME_MAX, PROFILES_MAX};
use crate::hw::board::FANS;
use crate::hw::curve::{Curve, Preset, Role};
use crate::lang;
use crate::t;
use crate::worker::{Change, Cmd};

/// A name is being typed.
pub struct Naming {
    text: String,
    /// For a new profile, not for the active one
    new: bool,
    /// The field was not drawn yet
    fresh: bool,
}

impl Naming {
    pub fn new(text: &str) -> Naming {
        Naming { text: text.into(), new: true, fresh: true }
    }
}

/// What the user has to decide before something gets lost.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ask {
    /// Change to this profile although there are changes that are not saved
    Leave(usize),
    Delete,
}

impl App {
    pub fn role(&self, ch: usize) -> Option<Role> {
        let (_, default) = self.hw.labels?.fans[ch]?;
        Some(self.cfg.role(ch, default))
    }

    /// Something is not saved in the active profile, or not even applied.
    pub fn profile_open(&self) -> bool {
        self.cfg.profile_changed() || self.fans.draft.iter().any(Option::is_some)
    }

    /// The ready-made curve all fans have, if there is one.
    pub fn preset_now(&self) -> Option<usize> {
        let all = &self.hw.channels;
        let same = |preset, ch: usize| {
            let (role, fan) = self.role(ch).zip(self.hw.fans[ch])?;
            Some(fan.curve == Curve::preset(preset, role))
        };
        Preset::ALL
            .iter()
            .position(|&preset| !all.is_empty() && all.iter().all(|&ch| same(preset, ch).unwrap_or(false)))
    }

    /// Gives all fans the same ready-made curve.
    pub fn apply_preset(&mut self, preset: Preset) {
        let mut jobs = Vec::new();
        for ch in self.hw.channels.clone() {
            let Some((mut cfg, role)) = self.hw.fans[ch].zip(self.role(ch)) else { continue };
            cfg.curve = Curve::preset(preset, role);
            if preset == Preset::Full {
                cfg.stop = None;
            }
            self.cfg.fans[ch].cfg = Some(cfg);
            jobs.push((ch, Change::Set(cfg)));
        }
        self.fans.draft = [None; FANS];
        self.act(Action::Hw(Cmd::Fans(jobs)));
        self.act(Action::Save);
    }

    /// Changes to a profile, unless the user has to say first what becomes of
    /// changes that are not saved. The question is on the fan page.
    pub fn switch_profile(&mut self, n: usize) {
        if !self.profile_open() || self.preset_now().is_some() {
            return self.use_profile(n);
        }
        self.go(Page::Fans);
        self.fans.naming = None;
        // The same profile again: that page has buttons for both ways out.
        self.fans.ask = (n != self.cfg.profile).then_some(Ask::Leave(n));
    }

    /// Makes a profile the active one and gives its settings to the fans.
    pub fn use_profile(&mut self, n: usize) {
        let Some(profile) = self.cfg.profiles.get(n) else { return };
        let mut fans = profile.fans;
        for (ch, fan) in fans.iter_mut().enumerate() {
            // The header may have been told to drive a pump since.
            *fan = fan.map(|c| self.role(ch).map_or(c, |r| r.secure(c)));
        }
        self.cfg.profiles[n].fans = fans;
        self.cfg.profile = n;
        let mut jobs = Vec::new();
        for (ch, want) in fans.into_iter().enumerate() {
            let fan = &mut self.cfg.fans[ch];
            let had = std::mem::replace(&mut fan.cfg, want);
            if !self.hw.channels.contains(&ch) {
                continue;
            }
            match (want, had, &fan.original) {
                (Some(c), ..) => jobs.push((ch, Change::Set(c))),
                (None, Some(_), Some(raw)) => jobs.push((ch, Change::Restore(raw.clone()))),
                _ => {}
            }
        }
        self.fans.draft = [None; FANS];
        (self.fans.ask, self.fans.naming) = (None, None);
        self.act(Action::Hw(Cmd::Fans(jobs)));
        self.act(Action::Save);
        self.tell(n, t!("profili seçildi.", "is active now."));
    }

    /// Applies what was not applied yet and saves everything in the profile.
    pub fn save_profile(&mut self) {
        self.apply_drafts();
        let n = self.cfg.profile;
        self.cfg.profiles[n].fans = self.cfg.fans_now();
        self.act(Action::Save);
        self.tell(n, t!("profiline kaydedildi.", "has been saved."));
    }

    fn add_profile(&mut self, name: &str) {
        self.apply_drafts();
        self.cfg.add_profile(name);
        self.act(Action::Save);
        self.tell(self.cfg.profile, t!("profili oluşturuldu.", "has been created."));
    }

    fn delete_profile(&mut self) {
        let n = self.cfg.profile;
        if n > 0 {
            self.cfg.profiles.remove(n);
            self.use_profile(0);
        }
    }

    fn apply_drafts(&mut self) {
        let mut jobs = Vec::new();
        for ch in 0..FANS {
            let Some(c) = self.fans.draft[ch].take() else { continue };
            let c = self.role(ch).map_or(c, |r| r.secure(c));
            self.cfg.fans[ch].cfg = Some(c);
            jobs.push((ch, Change::Set(c)));
        }
        if !jobs.is_empty() {
            self.act(Action::Hw(Cmd::Fans(jobs)));
        }
    }

    fn tell(&mut self, n: usize, what: &str) {
        let text = format!("{} {what}", quoted(&self.cfg.profile_name(n)));
        self.say(text, false);
    }
}

fn quoted(name: &str) -> String {
    format!("“{name}”")
}

/// The profiles, in one line next to the page title.
pub fn bar(app: &mut App, ui: &mut Ui, mut r: Rect) {
    if app.fans.naming.is_some() {
        return name_line(app, ui, r);
    }
    const SQUARE: f32 = 34.0;
    const GAP: f32 = 8.0;
    let place = |r: &mut Rect, w: f32| {
        let cell = r.take_right(w);
        r.take_right(GAP);
        cell
    };
    let (new, save, back) = (t!("Yeni", "New"), t!("Kaydet", "Save"), t!("Geri al", "Revert"));
    let delete_at = place(&mut r, SQUARE);
    let edit_at = place(&mut r, SQUARE);
    let new_at = place(&mut r, ui.button_width(icon::ADD, new));
    let list_at = place(&mut r, 190.0);
    let active = app.cfg.profile;

    // From left to right, so that the Tab key goes that way too.
    if app.profile_open() {
        let save_at = place(&mut r, ui.button_width(icon::SAVE, save));
        let back_at = place(&mut r, ui.button_width("", back));
        if ui.button(back_at, id("profile undo", 0), "", back, Look::Quiet) {
            app.use_profile(active);
        }
        if ui.button(save_at, id("profile save", 0), icon::SAVE, save, Look::Primary) {
            app.save_profile();
        }
        ui.right(r, t!("kaydedilmedi", "not saved"), Font::Small, ui.p.warn);
    } else {
        ui.right(r, t!("Profil", "Profile"), Font::Body, ui.p.dim);
    }
    if let Some(n) = ui.dropdown(list_at, id("profile", 0), &app.cfg.profile_names(), active) {
        app.switch_profile(n);
    }
    ui.enabled = app.cfg.profiles.len() < PROFILES_MAX;
    if ui.button(new_at, id("profile new", 0), icon::ADD, new, Look::Normal) {
        app.fans.naming = Some(Naming::new(&app.cfg.free_name(t!("Profilim", "My profile"), usize::MAX)));
        app.fans.ask = None;
    }
    // The first profile always stays.
    ui.enabled = active > 0;
    if ui.icon_button(edit_at, id("profile name", 0), icon::EDIT) {
        app.fans.naming = Some(Naming { text: app.cfg.profile_name(active), new: false, fresh: true });
        app.fans.ask = None;
    }
    if ui.icon_button(delete_at, id("profile delete", 0), icon::DELETE) {
        app.fans.ask = Some(Ask::Delete);
    }
    ui.enabled = true;
}

/// Takes the place of the line above while a name is typed.
fn name_line(app: &mut App, ui: &mut Ui, mut r: Rect) {
    let Some(mut naming) = app.fans.naming.take() else { return };
    let (ok, cancel) = (if naming.new { t!("Oluştur", "Create") } else { t!("Tamam", "OK") }, t!("Vazgeç", "Cancel"));
    let cancel_at = r.take_right(ui.button_width("", cancel));
    r.take_right(8.0);
    let ok_at = r.take_right(ui.button_width(icon::CHECK, ok));
    r.take_right(8.0);
    let field_at = r.take_right(240.0);
    r.take_right(10.0);
    ui.right(r, t!("Profilin adı", "Name of the profile"), Font::Body, ui.p.dim);
    let field = id("profile rename", 0);
    if std::mem::take(&mut naming.fresh) {
        ui.enter(field, &naming.text);
    }
    let entered = ui.field(field_at, field, &mut naming.text, NAME_MAX);
    ui.enabled = !naming.text.trim().is_empty();
    let clicked = ui.button(ok_at, id("profile ok", 0), icon::CHECK, ok, Look::Primary);
    let done = ui.enabled && (entered || clicked);
    ui.enabled = true;
    let escape = ui.i.key == Some(Key::Escape);
    if ui.button(cancel_at, id("profile cancel", 0), "", cancel, Look::Quiet) || escape {
        ui.m.again = true;
    } else if !done {
        app.fans.naming = Some(naming);
    } else if naming.new {
        app.add_profile(&naming.text);
        ui.m.again = true;
    } else {
        app.cfg.rename_profile(app.cfg.profile, &naming.text);
        app.act(Action::Save);
        ui.m.again = true;
    }
}

/// The open question, if there is one.
pub fn question(app: &mut App, ui: &mut Ui, r: &mut Rect) {
    let Some(ask) = app.fans.ask else { return };
    let name = app.cfg.profile_name(app.cfg.profile);
    let (text, answers) = match ask {
        Ask::Leave(_) => (
            if lang::is_turkish() {
                format!("{} profilindeki değişiklikler kaydedilmedi.", quoted(&name))
            } else {
                format!("The changes to {} are not saved.", quoted(&name))
            },
            [
                (t!("Kaydet ve geç", "Save and switch"), Look::Primary),
                (t!("Kaydetmeden geç", "Switch without saving"), Look::Normal),
            ]
            .to_vec(),
        ),
        Ask::Delete => (
            if lang::is_turkish() {
                format!("{} profili silinsin mi? Fanlar {} profile döner.", quoted(&name), app.cfg.profile_name(0))
            } else {
                format!("Delete {}? The fans go back to the {} profile.", quoted(&name), app.cfg.profile_name(0))
            },
            [(t!("Sil", "Delete"), Look::Primary)].to_vec(),
        ),
    };
    let cancel = t!("Vazgeç", "Cancel");
    let mut buttons = answers;
    buttons.push((cancel, Look::Quiet));
    let widths: Vec<f32> = buttons.iter().map(|b| ui.button_width("", b.0)).collect();
    let side = widths.iter().sum::<f32>() + 8.0 * widths.len() as f32 + 6.0;
    let line = r.top(ui.note_height(r.w, &text, side));
    ui.note(line, icon::WARN, &text, true, side);
    let mut x = line.right() - side + 2.0;
    let mut answer = None;
    for (i, ((label, look), w)) in buttons.into_iter().zip(widths).enumerate() {
        if ui.button(rect(x, line.y + (line.h - 32.0) / 2.0, w, 32.0), id("profile question", i), "", label, look) {
            answer = Some(i);
        }
        x += w + 8.0;
    }
    r.gap(12.0);
    let Some(answer) = answer else { return };
    app.fans.ask = None;
    match (ask, answer) {
        (Ask::Leave(n), 0) => {
            app.save_profile();
            app.use_profile(n);
        }
        (Ask::Leave(n), 1) => app.use_profile(n),
        (Ask::Delete, 0) => app.delete_profile(),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::shots::demo;
    use super::*;
    use crate::hw::curve::FanCfg;

    /// The commands for the fans, carried out the way the worker does it.
    fn fans(a: &mut App) -> Vec<(usize, Option<FanCfg>)> {
        let mut done = Vec::new();
        for action in std::mem::take(&mut a.actions) {
            let Action::Hw(Cmd::Fans(jobs)) = action else { continue };
            for (ch, change) in jobs {
                let cfg = if let Change::Set(c) = change { Some(c) } else { None };
                a.hw.fans[ch] = cfg.or(a.hw.fans[ch]);
                done.push((ch, cfg));
            }
        }
        done
    }

    fn quiet(a: &App, ch: usize) -> FanCfg {
        FanCfg { curve: Curve::preset(Preset::Silent, a.role(ch).unwrap()), stop: Some(45), ..a.hw.fans[ch].unwrap() }
    }

    #[test]
    fn saving_and_changing_profiles() {
        let mut a = demo();
        assert!(!a.profile_open());
        // A change that is only drawn counts as not saved. Saving applies it.
        let night = quiet(&a, 1);
        a.fans.draft[1] = Some(night);
        assert!(a.profile_open());
        a.add_profile("Gece");
        assert_eq!(fans(&mut a), [(1, Some(night))]);
        assert_eq!((a.cfg.profile, a.profile_open()), (1, false));
        // The first profile had no setting for this fan: back to the BIOS's.
        a.switch_profile(0);
        assert_eq!(fans(&mut a), [(1, None)]);
        assert_eq!((a.cfg.profile, a.profile_open(), a.cfg.fans[1].cfg), (0, false, None));
        a.switch_profile(1);
        assert_eq!(fans(&mut a), [(1, Some(night))]);
        assert_eq!(a.cfg.fans[1].cfg, Some(night));
        // A deleted profile takes its settings with it.
        a.delete_profile();
        assert_eq!(fans(&mut a), [(1, None)]);
        assert_eq!((a.cfg.profiles.len(), a.cfg.profile, a.cfg.fans[1].cfg), (1, 0, None));
        a.delete_profile();
        assert_eq!(a.cfg.profiles.len(), 1, "the first one stays");
    }

    #[test]
    fn unsaved_changes_are_not_lost_without_asking() {
        let mut a = demo();
        a.add_profile("Gece");
        a.page = Page::Home;
        a.cfg.fans[2].cfg = Some(quiet(&a, 2));
        a.switch_profile(0);
        assert_eq!((a.fans.ask, a.page, a.cfg.profile), (Some(Ask::Leave(0)), Page::Fans, 1));
        assert!(fans(&mut a).is_empty());
        // The profile in use again: no question, that page shows what to do.
        a.switch_profile(1);
        assert_eq!((a.fans.ask, a.cfg.profile, a.profile_open()), (None, 1, true));
        a.use_profile(1);
        assert_eq!((a.cfg.fans[2].cfg, a.profile_open()), (None, false));
        // A ready-made curve on all fans is nothing that could be lost.
        fans(&mut a);
        a.apply_preset(Preset::Silent);
        fans(&mut a);
        assert!(a.profile_open());
        a.switch_profile(0);
        assert_eq!((a.fans.ask, a.cfg.profile, a.profile_open()), (None, 0, false));
    }

    #[test]
    fn a_profile_cannot_slow_down_a_pump() {
        let mut a = demo();
        a.cfg.fans[4].pump = Some(false);
        let slow = FanCfg { curve: Curve::preset(Preset::Silent, Role::Cpu), ..a.hw.fans[4].unwrap() };
        a.fans.draft[4] = Some(slow);
        a.add_profile("Fan");
        a.use_profile(0);
        fans(&mut a);
        // Now a pump is connected there.
        a.cfg.fans[4].pump = Some(true);
        a.use_profile(1);
        let given = fans(&mut a)[0].1.unwrap();
        assert!(given.curve.is_sane(Role::Pump.floor()) && !slow.curve.is_sane(Role::Pump.floor()));
        assert!(!a.profile_open(), "the profile keeps what the pump got");
    }
}
