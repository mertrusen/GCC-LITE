//! Brings saved settings to the hardware, and the `--apply` mode without a window.

use std::time::Duration;

use crate::config::{Config, FanSetting};
use crate::hw::HwError;
use crate::hw::board::{self, Labels};
use crate::hw::fan::Hardware;
use crate::hw::rgb::Zone;
use crate::win;
use crate::worker::{Cmd, Notice, Saved, State, Status, Worker};

/// Keeps the registers from before this program once, and again after an update
/// of the BIOS. `true` if there is something to save.
pub fn remember(cfg: &mut Config, state: &State, bios: &str) -> bool {
    let new_bios = cfg.bios != bios;
    let mut changed = false;
    for (f, raw) in cfg.fans.iter_mut().zip(&state.originals) {
        if raw.is_some() && (new_bios || f.original.is_none()) {
            f.original = raw.clone();
            changed = true;
        }
    }
    if changed {
        cfg.bios = bios.to_string();
    }
    changed
}

/// What to apply. Every curve is raised to the lowest power its header allows.
pub fn saved(cfg: &Config, labels: Option<&Labels>, zones: &[Zone]) -> Saved {
    let mut s = Saved::default();
    if let Some(labels) = labels {
        for (ch, slot) in s.fans.iter_mut().enumerate() {
            let (Some(fan), Some((_, role))) = (cfg.fans[ch].cfg, labels.fans[ch]) else { continue };
            *slot = Some(cfg.role(ch, role).secure(fan));
        }
    }
    s.lights = zones.iter().filter_map(|z| Some((*z, *cfg.lights.get(&z.key())?))).collect();
    s
}

/// Applies the settings, checks for a minute that they stay, and ends. `false` if
/// something could not be applied: the Task Scheduler shows it as the last result.
pub fn apply(mut cfg: Config) -> bool {
    let board = board::read();
    cfg.use_on(&board.model);
    let (fans, lights) = (cfg.fans.iter().any(|f| f.cfg.is_some()), !cfg.lights.is_empty());
    if !fans && !lights {
        return true;
    }
    let mut worker = Worker::start(board.is_gigabyte(), win::is_elevated(), || {});
    for _ in 0..150 {
        if worker.state().status != Status::Opening {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let state = worker.state().clone();
    if remember(&mut cfg, &state, &board.bios) {
        let _ = cfg.save();
    }
    let zones = board.zones(state.light_id).zones;
    let mut saved = saved(&cfg, state.labels, zones);
    // Nothing stays behind that could go on with a wave.
    saved.lights.iter_mut().for_each(|(_, l)| *l = l.at_rest());
    worker.send(Cmd::Apply(Box::new(saved)));
    win::trim_memory();
    // The worker checks the settings again after 15 and 60 seconds.
    std::thread::sleep(Duration::from_secs(65));
    let end = worker.state().clone();
    worker.stop();
    let fans_ok = end.status == Status::Ready && !matches!(end.notice, Some(Notice::FanFailed(_)));
    (!fans || fans_ok) && (!lights || end.lights == Status::Ready)
}

/// Gives the fans back what they ran on before this program. `false` if that
/// did not work for all of them.
pub fn restore_fans(mut cfg: Config) -> bool {
    let board = board::read();
    cfg.use_on(&board.model);
    let jobs = changed(&cfg, &board.bios);
    if jobs.is_empty() || !board.is_gigabyte() {
        return true;
    }
    let mut tries = 3;
    let hw = loop {
        match Hardware::open() {
            Err(HwError::Busy) if tries > 0 => {
                tries -= 1;
                std::thread::sleep(Duration::from_secs(1));
            }
            found => break found,
        }
    };
    hw.is_ok_and(|hw| put_back(&hw, &jobs))
}

/// The headers this program changed, and their registers from before. Those of
/// another BIOS version do not count any more.
fn changed(cfg: &Config, bios: &str) -> Vec<(usize, Vec<u8>)> {
    if cfg.bios != bios {
        return Vec::new();
    }
    let one = |(ch, f): (usize, &FanSetting)| f.cfg.and(f.original.clone()).map(|raw| (ch, raw));
    cfg.fans.iter().enumerate().filter_map(one).collect()
}

/// One header that fails does not keep the others from getting theirs.
fn put_back(hw: &Hardware, jobs: &[(usize, Vec<u8>)]) -> bool {
    jobs.iter().filter(|(ch, raw)| hw.restore(*ch, raw).is_err()).count() == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hw::curve::{Curve, FanCfg, Point, Preset, Role};
    use std::path::PathBuf;

    fn cfg() -> Config {
        Config::new(PathBuf::from("x.ini"))
    }

    #[test]
    fn originals_are_kept_until_the_bios_changes() {
        let mut c = cfg();
        let mut s = State::default();
        s.originals[1] = Some(vec![1]);
        assert!(remember(&mut c, &s, "F12"));
        s.originals[1] = Some(vec![2]);
        assert!(!remember(&mut c, &s, "F12"), "programın yazdığı ayar ilk ayar sanılmamalı");
        assert_eq!(c.fans[1].original, Some(vec![1]));
        assert!(remember(&mut c, &s, "F13"));
        assert_eq!(c.fans[1].original, Some(vec![2]));
    }

    #[test]
    fn removing_the_program_brings_the_old_fan_settings_back() {
        let hw = Hardware::fake();
        let mut c = cfg();
        c.bios = "F13".into();
        let before: Vec<_> = (0..9).map(|ch| hw.snapshot(ch).ok()).collect();
        for ch in [0, 1, 7] {
            let fan = FanCfg { source: 0, hyst: 3, curve: Curve::preset(Preset::Performance, Role::Case), stop: None };
            hw.apply(ch, &fan).unwrap();
            assert_ne!(hw.snapshot(ch).ok(), before[ch]);
            (c.fans[ch].cfg, c.fans[ch].original) = (Some(fan), before[ch].clone());
        }
        // Never changed, or changed back already
        c.fans[2].original = before[2].clone();
        assert_eq!(changed(&c, "F12"), [], "another BIOS");
        let jobs = changed(&c, "F13");
        assert_eq!(jobs.iter().map(|j| j.0).collect::<Vec<_>>(), [0, 1, 7]);
        assert!(put_back(&hw, &jobs));
        assert_eq!((0..9).map(|ch| hw.snapshot(ch).ok()).collect::<Vec<_>>(), before);
        // A damaged record is refused, the others are still written.
        hw.apply(7, &c.fans[7].cfg.unwrap()).unwrap();
        assert!(!put_back(&hw, &[(1, vec![1, 2]), jobs[2].clone()]));
        assert_eq!(hw.snapshot(7).ok(), before[7]);
    }

    #[test]
    fn without_hardware_nothing_is_recorded() {
        let mut c = cfg();
        assert!(!remember(&mut c, &State::default(), "F12"));
        assert_eq!(c.bios, "", "without the chip the version is not recorded either");
    }

    #[test]
    fn a_hand_edited_curve_cannot_stop_a_pump_or_the_cpu_fan() {
        let mut c = cfg();
        let mut curve = Curve([Point { t: 0, pwm: 0 }; 7]);
        curve.sanitize(0);
        for ch in [0, 1, 4] {
            c.fans[ch].cfg = Some(FanCfg { source: 2, hyst: 3, curve, stop: Some(40) });
        }
        let labels = board::labels(0xA008_090A, false);
        let s = saved(&c, Some(labels), &[]);
        let lowest = |ch: usize| s.fans[ch].unwrap().curve.at(0.0);
        assert_eq!((lowest(0), lowest(1), lowest(4)), (51, 0, 153));
        assert!(saved(&c, None, &[]).fans.iter().all(Option::is_none));
    }
}
