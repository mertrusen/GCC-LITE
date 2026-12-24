//! Fan profiles: what choosing and saving one does, and their line at the top of
//! the fan page.

use super::super::gfx::{Font, Rect, rect};
use super::super::kit::{Key, Look, Ui, icon, id};
use super::super::{Action, App};
use super::home::preset_name;
use crate::config::{NAME_MAX, PROFILES_MAX, Profile};
use crate::hw::board::FANS;
use crate::hw::curve::{FanCfg, Preset, Role};
use crate::lang::fill;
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

/// A change of the active profile that can be taken back
pub struct Step {
    /// The fans before it
    fans: [Option<FanCfg>; FANS],
    /// It began this profile, because the first one stays as it is.
    new: bool,
}

/// More changes than anybody takes back
const STEPS: usize = 100;

impl App {
    pub fn role(&self, ch: usize) -> Option<Role> {
        let (_, default) = self.hw.labels?.fans[ch]?;
        Some(self.cfg.role(ch, default))
    }

    /// The ready-made curve all fans have, if there is one.
    pub fn preset_now(&self) -> Option<usize> {
        let all = &self.hw.channels;
        let same = |preset: Preset, ch: usize| {
            let (role, fan) = self.role(ch).zip(self.hw.fans[ch])?;
            Some(fan.curve == preset.setting(role, self.hw.sources[ch], fan).curve)
        };
        Preset::ALL
            .iter()
            .position(|&preset| !all.is_empty() && all.iter().all(|&ch| same(preset, ch).unwrap_or(false)))
    }

    /// Gives all fans the same ready-made curve. The default one belongs to the first
    /// profile; the others get profiles of their own, so no other settings are lost.
    pub fn apply_preset(&mut self, preset: Preset) {
        self.commit();
        let mut fans = self.cfg.fans_now();
        for &ch in &self.hw.channels {
            if let Some((now, role)) = self.hw.fans[ch].zip(self.role(ch)) {
                fans[ch] = Some(preset.setting(role, self.hw.sources[ch], now));
            }
        }
        if preset == Preset::Stock {
            self.cfg.profiles[0].fans = fans;
            return self.change_to(0);
        }
        // Sensors may have been changed since, so only the curves are compared. At full
        // speed no fan may be allowed to stop.
        let curve = |c: Option<FanCfg>| c.map(|c| (c.curve, c.stop.filter(|_| preset == Preset::Full)));
        let same = |p: &Profile| self.hw.channels.iter().all(|&ch| curve(p.fans[ch]) == curve(fans[ch]));
        if let Some(n) = self.cfg.profiles.iter().position(same) {
            return self.use_profile(n);
        }
        if self.cfg.profiles.len() >= PROFILES_MAX {
            return self.no_room();
        }
        let n = self.cfg.profiles.len();
        self.cfg.add_profile(preset_name(preset));
        self.cfg.profiles[n].fans = fans;
        self.change_to(n);
    }

    fn no_room(&mut self) {
        let text = t!("En çok {0} profil olabilir. Önce birini sil.", "There can be {0} profiles. Delete one first.");
        self.say(fill(text, &[&PROFILES_MAX]), true);
    }

    /// Makes a profile the active one.
    pub fn use_profile(&mut self, n: usize) {
        if n < self.cfg.profiles.len() {
            self.commit();
            self.change_to(n);
        }
    }

    fn change_to(&mut self, n: usize) {
        self.fans.undo.clear();
        self.load(n);
        self.tell(n, t!("{0} profili seçildi.", "{0} is active now."));
    }

    /// Gives the settings of a profile to the fans.
    fn load(&mut self, n: usize) {
        let mut fans = self.cfg.profiles[n].fans;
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
        (self.fans.deleting, self.fans.naming) = (false, None);
        self.act(Action::Hw(Cmd::Fans(jobs)));
        self.act(Action::Save);
    }

    /// Applies what was changed on the page and keeps it in the active profile. The
    /// first one stays as it is: a change to it begins a new profile.
    pub fn commit(&mut self) {
        let n = self.cfg.profile;
        if !self.cfg.profile_changed() && self.fans.draft.iter().all(Option::is_none) {
            return;
        }
        if n == 0 && self.cfg.profiles.len() >= PROFILES_MAX {
            self.fans.draft = [None; FANS];
            return self.no_room();
        }
        let before = self.cfg.profiles[n].fans;
        let mut jobs = Vec::new();
        for ch in 0..FANS {
            let Some(c) = self.fans.draft[ch].take() else { continue };
            let c = self.role(ch).map_or(c, |r| r.secure(c));
            self.cfg.fans[ch].cfg = Some(c);
            jobs.push((ch, Change::Set(c)));
        }
        if n == 0 {
            self.cfg.add_profile(&self.cfg.new_name());
            self.tell(
                self.cfg.profile,
                t!("{0} açıldı, değişikliklerin oraya kaydediliyor.", "{0} was made; your changes are saved there."),
            );
        } else {
            self.cfg.profiles[n].fans = self.cfg.fans_now();
        }
        if self.fans.undo.len() >= STEPS {
            self.fans.undo.remove(0);
        }
        self.fans.undo.push(Step { fans: before, new: n == 0 });
        self.act(Action::Hw(Cmd::Fans(jobs)));
        self.act(Action::Save);
    }

    pub fn can_undo(&self) -> bool {
        !self.fans.undo.is_empty() || self.fans.draft.iter().any(Option::is_some)
    }

    /// Takes the last change back.
    pub fn undo(&mut self) {
        self.commit();
        let Some(step) = self.fans.undo.pop() else { return };
        let n = self.cfg.profile;
        if step.new {
            // Nothing is left of what the profile was made for.
            self.cfg.profiles.remove(n);
            self.load(0);
            self.tell(0, t!("{0} profiline dönüldü.", "Back to {0}."));
        } else {
            self.cfg.profiles[n].fans = step.fans;
            self.load(n);
        }
    }

    fn add_profile(&mut self, name: &str) {
        // A change that waits belongs to the new profile, not to the old one.
        let drafts = std::mem::replace(&mut self.fans.draft, [None; FANS]);
        self.commit();
        self.cfg.add_profile(name);
        self.fans.undo.clear();
        self.fans.draft = drafts;
        self.commit();
        self.act(Action::Save);
        self.tell(self.cfg.profile, t!("{0} profili oluşturuldu.", "{0} has been created."));
    }

    fn delete_profile(&mut self) {
        let n = self.cfg.profile;
        if n > 0 {
            self.cfg.profiles.remove(n);
            self.change_to(0);
        }
    }

    fn tell(&mut self, n: usize, what: &str) {
        self.say(fill(what, &[&quoted(&self.cfg.profile_name(n))]), false);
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
    let new = t!("Yeni", "New");
    let delete_at = place(&mut r, SQUARE);
    let edit_at = place(&mut r, SQUARE);
    let new_at = place(&mut r, ui.button_width(icon::ADD, new));
    let list_at = place(&mut r, 190.0);
    let active = app.cfg.profile;

    // From left to right, so that the Tab key goes that way too.
    ui.right(r, t!("Profil", "Profile"), Font::Body, ui.p.dim);
    if let Some(n) = ui.dropdown(list_at, id("profile", 0), &app.cfg.profile_names(), active) {
        app.use_profile(n);
    }
    ui.enabled = app.cfg.profiles.len() < PROFILES_MAX;
    if ui.button(new_at, id("profile new", 0), icon::ADD, new, Look::Normal) {
        app.fans.naming = Some(Naming::new(&app.cfg.new_name()));
        app.fans.deleting = false;
    }
    // The first profile always stays.
    ui.enabled = active > 0;
    if ui.icon_button(edit_at, id("profile name", 0), icon::EDIT) {
        app.fans.naming = Some(Naming { text: app.cfg.profile_name(active), new: false, fresh: true });
        app.fans.deleting = false;
    }
    if ui.icon_button(delete_at, id("profile delete", 0), icon::DELETE) {
        app.fans.deleting = true;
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
        // With a name it is there to stay, whatever is taken back.
        app.fans.undo.iter_mut().for_each(|s| s.new = false);
        app.act(Action::Save);
        ui.m.again = true;
    }
}

/// Asks before a profile is deleted.
pub fn question(app: &mut App, ui: &mut Ui, r: &mut Rect) {
    if !app.fans.deleting {
        return;
    }
    let text = fill(
        t!("{0} profili silinsin mi? Fanlar ilk profile döner.", "Delete {0}? The fans go back to the first profile."),
        &[&quoted(&app.cfg.profile_name(app.cfg.profile))],
    );
    let buttons = [(t!("Sil", "Delete"), Look::Primary), (t!("Vazgeç", "Cancel"), Look::Quiet)];
    let widths = buttons.map(|b| ui.button_width("", b.0));
    let side = widths.iter().sum::<f32>() + 8.0 * widths.len() as f32 + 6.0;
    let line = r.top(ui.note_height(r.w, &text, side));
    ui.note(line, icon::WARN, &text, true, side);
    let mut x = line.right() - side + 2.0;
    for (i, ((label, look), w)) in buttons.into_iter().zip(widths).enumerate() {
        if ui.button(rect(x, line.y + (line.h - 32.0) / 2.0, w, 32.0), id("profile question", i), "", label, look) {
            app.fans.deleting = false;
            if i == 0 {
                app.delete_profile();
            }
        }
        x += w + 8.0;
    }
    r.gap(12.0);
}

#[cfg(test)]
mod tests {
    use super::super::super::shots::demo;
    use super::*;
    use crate::hw::curve::Curve;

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
    fn a_change_to_the_first_profile_begins_a_new_one() {
        let mut a = demo();
        let first = a.cfg.profiles[0].fans;
        let night = quiet(&a, 1);
        a.fans.draft[1] = Some(night);
        a.commit();
        assert_eq!(fans(&mut a), [(1, Some(night))]);
        assert_eq!((a.cfg.profile, a.cfg.profile_name(1)), (1, a.cfg.new_name().replace('2', "1")));
        assert_eq!((a.cfg.profiles[0].fans, a.cfg.profiles[1].fans[1]), (first, Some(night)));
        // From then on every change is kept there right away.
        a.fans.draft[2] = Some(quiet(&a, 2));
        a.commit();
        assert_eq!((a.cfg.profiles.len(), a.cfg.profile, a.cfg.profile_changed()), (2, 1, false));
        assert!(a.cfg.profiles[1].fans[2].is_some());
        // Back, step by step, until nothing is left of it
        fans(&mut a);
        a.undo();
        assert_eq!(fans(&mut a), [(1, Some(night)), (2, None)]);
        assert_eq!((a.cfg.profile, a.cfg.profiles[1].fans[2]), (1, None));
        a.undo();
        assert_eq!(fans(&mut a), [(1, None)]);
        assert_eq!((a.cfg.profiles.len(), a.cfg.profile, a.can_undo()), (1, 0, false));
        a.undo();
        assert!(fans(&mut a).is_empty());
    }

    #[test]
    fn a_change_that_waits_is_the_first_to_go() {
        let mut a = demo();
        a.add_profile("Gece");
        a.fans.draft[1] = Some(quiet(&a, 1));
        assert!(a.can_undo());
        a.undo();
        assert_eq!((a.fans.draft[1], a.cfg.fans[1].cfg, a.cfg.profile), (None, None, 1));
        // A profile that got a name stays when all changes are taken back.
        a.use_profile(0);
        a.fans.draft[1] = Some(quiet(&a, 1));
        a.commit();
        a.fans.undo.iter_mut().for_each(|s| s.new = false);
        a.undo();
        assert_eq!((a.cfg.profiles.len(), a.cfg.profile, a.cfg.fans[1].cfg), (3, 2, None));
    }

    #[test]
    fn changing_and_deleting_profiles() {
        let mut a = demo();
        let night = quiet(&a, 1);
        a.fans.draft[1] = Some(night);
        a.add_profile("Gece");
        assert_eq!(fans(&mut a), [(1, Some(night))]);
        assert_eq!((a.cfg.profile, a.cfg.profile_name(1).as_str()), (1, "Gece"));
        // The first profile had no setting for this fan: back to the BIOS's.
        a.use_profile(0);
        assert_eq!(fans(&mut a), [(1, None)]);
        assert_eq!((a.cfg.profile, a.cfg.fans[1].cfg, a.can_undo()), (0, None, false));
        a.use_profile(1);
        assert_eq!(fans(&mut a), [(1, Some(night))]);
        // A deleted profile takes its settings with it.
        a.delete_profile();
        assert_eq!(fans(&mut a), [(1, None)]);
        assert_eq!((a.cfg.profiles.len(), a.cfg.profile, a.cfg.fans[1].cfg), (1, 0, None));
        a.delete_profile();
        assert_eq!(a.cfg.profiles.len(), 1, "the first one stays");
    }

    #[test]
    fn ready_made_curves_overwrite_nothing() {
        let mut a = demo();
        a.apply_preset(Preset::Stock);
        fans(&mut a);
        assert_eq!((a.cfg.profiles.len(), a.cfg.profile, a.preset_now()), (1, 0, Some(0)));
        let own = quiet(&a, 2);
        a.fans.draft[2] = Some(own);
        a.commit();
        fans(&mut a);
        a.apply_preset(Preset::Silent);
        fans(&mut a);
        assert_eq!((a.cfg.profile, a.preset_now()), (2, Some(1)));
        assert_eq!(a.cfg.profile_name(2), preset_name(Preset::Silent));
        a.apply_preset(Preset::Full);
        fans(&mut a);
        a.apply_preset(Preset::Silent);
        fans(&mut a);
        assert_eq!((a.cfg.profiles.len(), a.cfg.profile), (4, 2), "the same one again");
        assert_eq!(a.cfg.profiles[1].fans[2], Some(own));
        a.apply_preset(Preset::Stock);
        fans(&mut a);
        assert_eq!((a.cfg.profile, a.preset_now()), (0, Some(0)));
    }

    #[test]
    fn a_full_list_keeps_the_first_profile() {
        let mut a = demo();
        while a.cfg.profiles.len() < PROFILES_MAX {
            a.cfg.add_profile("x");
        }
        a.use_profile(0);
        fans(&mut a);
        let first = a.cfg.profiles[0].fans;
        a.fans.draft[1] = Some(quiet(&a, 1));
        a.commit();
        a.apply_preset(Preset::Full);
        assert!(fans(&mut a).is_empty() && a.toast.as_ref().is_some_and(|t| t.bad));
        assert_eq!((a.cfg.profile, a.cfg.profiles[0].fans, a.fans.draft[1]), (0, first, None));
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
        assert!(!a.cfg.profile_changed(), "the profile keeps what the pump got");
    }
}
