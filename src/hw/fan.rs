//! Presents all chips of a board as one list of fans and sensors.

use std::cell::{OnceCell, RefCell};

use super::board::{self, FANS, Labels, MAIN_FANS, TEMPS, VOLTS};
use super::curve::{Curve, FanCfg, STOP_MAX, STOP_MIN};
use super::dimm::Modules;
use super::ec::{EcChip, StopRegs, hands_off};
use super::main_chip::MainChip;
use super::sio::{FanChip, begun};
use super::wmi::{Gsa, HW_HEALTH, HW_LED, PhysIo};
use super::{Hw, HwError};

/// First header of the second chip and of the light controller.
const SECOND: usize = MAIN_FANS;
const THIRD: usize = 9;

/// One round of measurements.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sample {
    pub temps: [Option<i16>; TEMPS],
    pub rpm: [u16; FANS],
    /// Power applied right now; the main chip does not tell
    pub pwm: [Option<u8>; FANS],
    pub volts: [f32; VOLTS],
}

/// The older chips cannot store every curve exactly. This is what was asked for,
/// and the registers it became.
type Applied = (FanCfg, Vec<u8>);

pub struct Hardware {
    io: Box<dyn PhysIo + Send>,
    main: MainChip,
    second: Option<EcChip>,
    third: Option<EcChip>,
    pub labels: &'static Labels,
    pub led: u32,
    pub tag: Option<String>,
    applied: RefCell<[Option<Applied>; FANS]>,
    /// Memory modules with a thermometer, once somebody asked for them
    modules: OnceCell<Modules>,
}

impl Hardware {
    pub fn open() -> Hw<Hardware> {
        let gsa = Gsa::open()?;
        let sensors = gsa.hw_config(HW_HEALTH).unwrap_or(0);
        let led = gsa.hw_config(HW_LED).unwrap_or(0);
        let tag = gsa.board_tag().ok().filter(|t| !t.is_empty());
        let mut hw = Hardware::with(Box::new(gsa), board::labels(sensors, board::is_intel()))?;
        hw.led = led;
        hw.tag = tag;
        Ok(hw)
    }

    fn with(io: Box<dyn PhysIo + Send>, labels: &'static Labels) -> Hw<Hardware> {
        let main = MainChip::find(&*io)?.ok_or(HwError::NoInterface)?;
        let (second, third) = match EcChip::find(&*io) {
            // Somebody else uses the bus; the next try may go better.
            Err(HwError::Busy) => return Err(HwError::Busy),
            // Without the other chips the headers of the main chip still work.
            found => found.unwrap_or_default(),
        };
        let (applied, modules) = Default::default();
        Ok(Hardware { io, main, second, third, labels, led: 0, tag: None, applied, modules })
    }

    pub fn chip_names(&self) -> String {
        let mut s = format!("IT{:04X}E", self.main.id);
        for chip in [&self.second, &self.third].into_iter().flatten() {
            s.push_str(" + ");
            s.push_str(chip.name());
        }
        s
    }

    /// The chip a header is on, and its number there.
    fn chip(&self, ch: usize) -> Hw<(&dyn FanChip, usize)> {
        let (ec, first) = match ch {
            0..SECOND => return Ok((&self.main, ch)),
            SECOND..THIRD => (&self.second, SECOND),
            _ => (&self.third, THIRD),
        };
        let chip = ec.as_ref().filter(|c| ch - first < c.fans()).ok_or(HwError::NoInterface)?;
        Ok((chip, ch - first))
    }

    /// Fan headers this board has and this program reaches.
    pub fn channels(&self) -> Vec<usize> {
        (0..FANS).filter(|&ch| self.labels.fans[ch].is_some() && self.chip(ch).is_ok()).collect()
    }

    /// Headers the board has according to the table, but no chip answers for.
    pub fn missing(&self) -> usize {
        if !self.labels.known {
            return 0;
        }
        (0..FANS).filter(|&ch| self.labels.fans[ch].is_some() && self.chip(ch).is_err()).count()
    }

    pub fn sample(&self) -> Hw<Sample> {
        let mut s = Sample::default();
        let a = self.main.sample(&*self.io)?;
        s.temps[..6].copy_from_slice(&a.temps);
        for (o, &input) in s.rpm.iter_mut().zip(&self.labels.tach) {
            *o = a.rpm[usize::from(input)];
        }
        s.volts = a.volts;
        for (chip, first) in [(&self.second, SECOND), (&self.third, THIRD)] {
            let Some(chip) = chip else { continue };
            let b = chip.sample(&*self.io)?;
            if first == SECOND {
                // The first five inputs repeat those of the main chip.
                s.temps[5] = b.temps[5].or(s.temps[5]);
                s.temps[6..].copy_from_slice(&b.temps[6..]);
            }
            let n = chip.fans().min(FANS - first);
            s.rpm[first..first + n].copy_from_slice(&b.rpm[..n]);
            s.pwm[first..first + n].copy_from_slice(&b.pwm[..n]);
        }
        Ok(s)
    }

    /// °C of the warmest memory module. Only DDR5 modules can tell, and only
    /// where the BIOS lets programs ask them.
    pub fn memory_temp(&self) -> Option<f32> {
        let modules = match self.modules.get() {
            Some(m) => m,
            None => {
                let found = match Modules::find(&*self.io) {
                    // Somebody else uses the bus; the next time may go better.
                    Err(HwError::Busy) => return None,
                    found => found.unwrap_or_default(),
                };
                self.modules.get_or_init(|| found)
            }
        };
        if modules.is_empty() { None } else { modules.warmest(&*self.io).ok() }
    }

    /// Temperatures a fan can follow: (input of the chip, index in the sample).
    pub fn sources(&self, ch: usize) -> &'static [(u8, usize)] {
        match ch {
            0..SECOND if self.second.is_none() => &[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4), (5, 5)],
            0..SECOND => &[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4)],
            SECOND..THIRD => &[(0, 0), (2, 2), (4, 4), (5, 5), (6, 6), (7, 7), (8, 8)],
            // GCC only ever uses these two there.
            _ => &[(2, 2), (4, 4)],
        }
    }

    /// The setting in force, read from the chip.
    pub fn config(&self, ch: usize) -> Hw<FanCfg> {
        let raw = self.snapshot(ch)?;
        if let Some((cfg, was)) = &self.applied.borrow()[ch]
            && *was == raw
        {
            return Ok(*cfg);
        }
        let (chip, _) = self.chip(ch)?;
        let (regs, _) = split(chip, &raw)?;
        chip.decode(regs).ok_or(HwError::NoInterface)
    }

    /// The fan stop of the firmware, which this program does not use.
    fn stop(&self, ch: usize) -> Hw<Option<StopRegs>> {
        self.second.as_ref().map_or(Ok(None), |c| c.stop(&*self.io, ch))
    }

    pub fn apply(&self, ch: usize, cfg: &FanCfg) -> Hw<()> {
        if !self.sources(ch).iter().any(|&(input, _)| input == cfg.source) {
            return Err(HwError::NoInterface);
        }
        let mut cfg = *cfg;
        cfg.curve.sanitize(0);
        cfg.stop = cfg.stop.map(|t| t.clamp(STOP_MIN, STOP_MAX));
        let (chip, _) = self.chip(ch)?;
        let old = self.snapshot(ch)?;
        let (regs, stop) = split(chip, &old)?;
        let mut raw = chip.encode(regs, &cfg).ok_or(HwError::NoInterface)?;
        raw.extend(stop.map(hands_off).into_iter().flatten());
        self.restore(ch, &raw)?;
        self.applied.borrow_mut()[ch] = Some((cfg, raw));
        Ok(())
    }

    /// Raw registers; [`Hardware::restore`] puts back exactly these.
    pub fn snapshot(&self, ch: usize) -> Hw<Vec<u8>> {
        let (chip, fan) = self.chip(ch)?;
        let mut raw = chip.read(&*self.io, fan)?;
        if let Some(stop) = self.stop(ch)? {
            raw.extend(stop);
        }
        Ok(raw)
    }

    /// If writing fails halfway or the chip refuses a value, the previous
    /// setting is put back; a fan is never left with half of one.
    pub fn restore(&self, ch: usize, raw: &[u8]) -> Hw<()> {
        let before = self.snapshot(ch)?;
        match self.write(ch, raw) {
            // These errors come before the first byte is written.
            Err(e @ (HwError::Busy | HwError::NoInterface | HwError::AccessDenied)) => Err(e),
            Err(e) => match self.write(ch, &before) {
                Ok(()) => Err(e),
                Err(_) => Err(HwError::Partial),
            },
            Ok(()) => Ok(()),
        }
    }

    fn write(&self, ch: usize, raw: &[u8]) -> Hw<()> {
        let (chip, fan) = self.chip(ch)?;
        let (regs, stop) = split(chip, raw)?;
        chip.write(&*self.io, fan, regs)?;
        match (stop, &self.second) {
            (Some(stop), Some(second)) => begun(second.set_stop(&*self.io, ch, stop)),
            _ => Ok(()),
        }
    }

    /// Full speed until [`Hardware::restore`]. Should the program end before
    /// that, the fan stays at full speed, so cooling never gets worse.
    pub fn boost(&self, ch: usize) -> Hw<()> {
        let cfg = self.config(ch)?;
        self.apply(ch, &FanCfg { curve: Curve::full(), stop: None, ..cfg })
    }
}

/// Registers of the fan and, where the firmware can stop fans, those three bytes.
fn split<'a>(chip: &dyn FanChip, raw: &'a [u8]) -> Hw<(&'a [u8], Option<StopRegs>)> {
    let (regs, stop) = raw.split_at_checked(chip.len()).ok_or(HwError::NoInterface)?;
    match stop {
        [] => Ok((regs, None)),
        &[on, par, limit] => Ok((regs, Some([on, par, limit]))),
        _ => Err(HwError::NoInterface),
    }
}

#[cfg(test)]
impl Hardware {
    fn on(io: super::fake::Fake, sensors: u32) -> Hardware {
        Hardware::with(Box::new(io), board::labels(sensors, false)).unwrap()
    }

    /// Works on the registers of a real board.
    pub fn fake() -> Hardware {
        let io = super::fake::Fake::board();
        // One DDR5 module at 33.5 °C
        io.modules.borrow_mut().insert(1, vec![(0, 0x1851), (5, 3), (26, 0), (49, 0x0218)]);
        Hardware::on(io, 0xA008_090A)
    }

    /// The same chips on a board that is not in the table.
    pub fn fake_unknown() -> Hardware {
        Hardware::on(super::fake::Fake::board(), 0)
    }

    /// A board with fans on all three chips. Its light controller answers only
    /// for the first two of its headers.
    pub fn fake_big() -> Hardware {
        let io = super::fake::Fake::board();
        let table = super::fake::SECOND_BASE + 0xC00;
        let block: Vec<u8> = (0..43).map(|i| io.get(super::fake::SECOND_BASE + 0x950 + i)).collect();
        io.set(table, &[1, 0]);
        io.set(table + 0x30, &block);
        io.set(table + 0x60, &block);
        let mut labels = board::labels(0xA008_090A, false).clone();
        let case = labels.fans[1];
        labels.fans[5] = case;
        labels.fans[9..13].fill(case);
        Hardware::with(Box::new(io), Box::leak(Box::new(labels))).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::super::curve::{Preset, Role};
    use super::super::fake::{Fake, MAIN_BASE, SECOND_BASE};
    use super::*;

    fn cfg(source: u8, preset: Preset) -> FanCfg {
        FanCfg { source, hyst: 5, curve: Curve::preset(preset, Role::Case), stop: None }
    }

    #[test]
    fn lists_the_headers_of_the_board() {
        let hw = Hardware::fake();
        assert_eq!(hw.channels(), [0, 1, 2, 3, 4, 6, 7, 8]);
        assert_eq!(hw.chip_names(), "IT8696E + IT87952E");
        assert!(hw.labels.known);
        assert_eq!(hw.missing(), 0);
    }

    #[test]
    fn headers_without_a_chip_are_counted_not_listed() {
        // This BIOS cannot reach the memory of the second chip, and on this
        // board its firmware does not answer on the ports either.
        let io = Fake::ports_only();
        io.set(SECOND_BASE + 0x900, &[0, 0]);
        let hw = Hardware::on(io, 0xA008_090A);
        assert_eq!(hw.channels(), [0, 1, 2, 3, 4]);
        assert_eq!(hw.missing(), 3);
        assert_eq!(hw.sample().unwrap().rpm[..5], [842, 945, 0, 0, 2884]);
    }

    #[test]
    fn all_three_chips_work_together() {
        let hw = Hardware::fake_big();
        assert_eq!(hw.chip_names(), "IT8696E + IT87952E + RGB");
        assert_eq!(hw.channels(), [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
        assert_eq!(hw.missing(), 2);
        let want = cfg(2, Preset::Normal);
        for ch in hw.channels() {
            hw.apply(ch, &want).unwrap();
            assert_eq!(hw.config(ch).unwrap(), want, "header {ch}");
        }
        assert_eq!(hw.apply(11, &want), Err(HwError::NoInterface));
    }

    #[test]
    fn merges_all_chips_into_one_sample() {
        for io in [Fake::board(), Fake::ports_only()] {
            let s = Hardware::on(io, 0xA008_090A).sample().unwrap();
            assert_eq!(s.temps, [Some(33), Some(40), Some(47), Some(44), Some(39), None, Some(36), None, Some(30)]);
            assert_eq!(s.rpm[..9], [842, 945, 0, 0, 2884, 0, 0, 0, 0]);
            assert_eq!((s.pwm[8], s.pwm[0]), (Some(0x74), None));
        }
    }

    #[test]
    fn the_speed_input_of_a_header_can_be_another_one() {
        let io = Fake::board();
        io.set(MAIN_BASE + 0x80, &[0x03, 0x4B]); // 801 on input 3
        let labels = board::labels(0x3004_0607, true);
        assert_eq!(labels.tach, [0, 1, 2, 4, 4, 5]);
        let hw = Hardware::with(Box::new(io), labels).unwrap();
        assert_eq!(hw.sample().unwrap().rpm[3], 2884);
    }

    #[test]
    fn apply_and_restore_on_every_header() {
        for io in [Fake::board(), Fake::ports_only()] {
            let hw = Hardware::on(io, 0xA008_090A);
            for ch in hw.channels() {
                let before = hw.snapshot(ch).unwrap();
                let want = cfg(hw.sources(ch)[1].0, Preset::Normal);
                hw.apply(ch, &want).unwrap();
                assert_eq!(hw.config(ch).unwrap(), want, "header {ch}");
                hw.restore(ch, &before).unwrap();
                assert_eq!(hw.snapshot(ch).unwrap(), before, "header {ch}");
            }
        }
    }

    #[test]
    fn boost_goes_to_full_and_back() {
        let hw = Hardware::fake();
        for ch in hw.channels() {
            let cool = FanCfg { stop: Some(40), ..hw.config(ch).unwrap() };
            hw.apply(ch, &cool).unwrap();
            let before = hw.snapshot(ch).unwrap();
            hw.boost(ch).unwrap();
            let now = hw.config(ch).unwrap();
            assert_eq!((now.power(20.0), now.stop), (255, None), "a stopped fan has to run too");
            hw.restore(ch, &before).unwrap();
            assert_eq!(hw.snapshot(ch).unwrap(), before);
            assert_eq!(hw.config(ch).unwrap().power(30.0), 0);
        }
    }

    #[test]
    fn fans_can_be_stopped_while_it_is_cool() {
        // Neither an older chip nor missing firmware makes a difference.
        let old = Fake::board();
        old.configure(0, None, 0x21, 0x86);
        let none = Fake::board();
        none.set(SECOND_BASE + 0x9E6, &[0]);
        for io in [Fake::board(), old, none] {
            let hw = Hardware::on(io, 0xA008_090A);
            let first = hw.snapshot(1).unwrap();
            let want = FanCfg { stop: Some(45), ..cfg(2, Preset::Silent) };
            hw.apply(1, &want).unwrap();
            assert_eq!(hw.config(1).unwrap(), want);
            assert_eq!(hw.config(0).unwrap().stop, None, "only this header");
            // The limit stays in its range, whatever a settings file says.
            hw.apply(1, &FanCfg { stop: Some(90), ..want }).unwrap();
            assert_eq!(hw.config(1).unwrap().stop, Some(STOP_MAX));
            hw.apply(1, &FanCfg { stop: None, ..want }).unwrap();
            assert_eq!(hw.config(1).unwrap(), FanCfg { stop: None, ..want });
            hw.restore(1, &first).unwrap();
            assert_eq!(hw.snapshot(1).unwrap(), first);
        }
    }

    #[test]
    fn the_firmware_gives_up_a_fan_it_holds() {
        let io = Fake::board();
        // Header 1 may be held, header 2 was switched off while it was held.
        io.set(SECOND_BASE + 0x9E5, &[0b10]);
        io.set(SECOND_BASE + 0x9EA, &[45, 0x30, 50]);
        let hw = Hardware::on(io, 0xA008_090A);
        let first = [1, 2].map(|ch| hw.snapshot(ch).unwrap());
        for ch in [1, 2] {
            hw.apply(ch, &cfg(0, Preset::Normal)).unwrap();
            assert_eq!(hw.stop(ch).unwrap(), Some([1, 0x30 | if ch == 1 { 2 } else { 0 }, 1]), "header {ch}");
        }
        hw.apply(3, &cfg(0, Preset::Normal)).unwrap();
        assert_eq!(hw.stop(3).unwrap().unwrap()[0], 0, "not in use on this header");
        for (ch, raw) in [1, 2].into_iter().zip(&first) {
            hw.restore(ch, raw).unwrap();
            assert_eq!(hw.snapshot(ch).unwrap(), *raw);
        }
        // Registers saved by the first version have no fan stop.
        hw.restore(1, &first[0][..46]).unwrap();
        assert_eq!(hw.snapshot(1).unwrap(), first[0]);
    }

    #[test]
    fn a_rejected_setting_leaves_the_old_one_in_place() {
        // The last one: the firmware does not take the limit it lets go at.
        for (ch, addr) in [(1, MAIN_BASE + 0x6B), (8, SECOND_BASE + 0x9B4), (1, SECOND_BASE + 0x9EA)] {
            let io = Fake::board();
            io.set(SECOND_BASE + 0x9E5, &[0b10]);
            io.set(SECOND_BASE + 0x9EA, &[45]);
            *io.stuck.borrow_mut() = Some(addr);
            let hw = Hardware::on(io, 0xA008_090A);
            let before = hw.snapshot(ch).unwrap();
            let want = FanCfg { source: 2, hyst: 7, curve: Curve::full(), stop: Some(40) };
            assert_eq!(hw.apply(ch, &want), Err(HwError::Verify), "header {ch}");
            assert_eq!(hw.snapshot(ch).unwrap(), before, "header {ch}");
        }
    }

    #[test]
    fn an_older_chip_shows_the_curve_that_was_asked_for() {
        let io = Fake::board();
        io.configure(0, None, 0x21, 0x86);
        let hw = Hardware::on(io, 0);
        assert_eq!(hw.chip_names(), "IT8686E + IT87952E");
        let want = cfg(2, Preset::Normal);
        hw.apply(1, &want).unwrap();
        assert_eq!(hw.config(1).unwrap(), want);
        // Another program changes it: now the chip's own curve is shown.
        let mut raw = hw.snapshot(1).unwrap();
        raw[3] += 20;
        hw.restore(1, &raw).unwrap();
        assert_ne!(hw.config(1).unwrap(), want);
    }

    /// For a real board, started by hand as administrator. It only makes case fans
    /// faster and checks that the chip is as it was at the end:
    /// `GCC_LITE_LIVE=report.txt GCC_LITE_FANS=1,8 cargo test live -- --ignored`
    #[test]
    #[ignore = "changes real hardware"]
    fn live() {
        use std::io::Write as _;
        use std::time::{Duration, Instant};

        /// Gives the fans their old settings back, even if the test ends halfway.
        struct Undo<'a>(&'a Hardware, Vec<(usize, Vec<u8>)>);
        impl Drop for Undo<'_> {
            fn drop(&mut self) {
                for (ch, raw) in &self.1 {
                    let same = || self.0.snapshot(*ch).is_ok_and(|now| now == *raw);
                    for _ in 0..5 {
                        if same() || self.0.restore(*ch, raw).is_ok() {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(300));
                    }
                }
            }
        }

        let Ok(out) = std::env::var("GCC_LITE_LIVE") else { return };
        let tested: Vec<usize> =
            std::env::var("GCC_LITE_FANS").unwrap_or_default().split(',').filter_map(|s| s.parse().ok()).collect();
        let file = std::cell::RefCell::new(std::fs::File::create(out).unwrap());
        let log = |s: String| writeln!(file.borrow_mut(), "{s}").unwrap();
        let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let ms = |t: Instant| t.elapsed().as_secs_f32() * 1000.0;

        let t = Instant::now();
        let hw = Hardware::open().unwrap();
        log(format!("açılış {:.1} ms: {}, etiket {:?}, led {:#x}", ms(t), hw.chip_names(), hw.tag, hw.led));
        let mut times: Vec<f32> = (0..40)
            .map(|_| {
                let t = Instant::now();
                hw.sample().unwrap();
                ms(t)
            })
            .collect();
        times.sort_by(f32::total_cmp);
        log(format!("bir ölçüm turu: en az {:.2}, orta {:.2}, en çok {:.2} ms", times[0], times[20], times[39]));
        log(format!("{:?}", hw.sample().unwrap()));

        let before: Vec<_> = hw.channels().into_iter().map(|ch| (ch, hw.snapshot(ch).unwrap())).collect();
        for (ch, raw) in &before {
            log(format!("ilk {ch}: {} {:?}", hex(raw), hw.config(*ch).unwrap()));
        }
        let undo = Undo(&hw, before.iter().filter(|(ch, _)| tested.contains(ch)).cloned().collect());
        for (ch, raw) in &undo.1 {
            let ((name, _), role) = hw.labels.fans[*ch].unwrap();
            assert_eq!(role, Role::Case, "only case fans are tried");
            log(format!("== {name}"));
            let old = hw.config(*ch).unwrap();
            let connected = hw.sample().unwrap().rpm[*ch] > 0;
            let watch = |what: &str, secs: u64| {
                let mut rpm = Vec::new();
                for _ in 0..if connected { secs } else { 1 } {
                    std::thread::sleep(Duration::from_secs(1));
                    rpm.push(hw.sample().unwrap().rpm[*ch]);
                }
                let s = hw.sample().unwrap();
                log(format!("{what}: devir {rpm:?}, güç {:?}, işlemci {:?} derece", s.pwm[*ch], s.temps[2]));
            };
            watch("önce", 2);
            let t = Instant::now();
            hw.boost(*ch).unwrap();
            log(format!("tam hız komutu {:.1} ms", ms(t)));
            watch("tam hız", 5);
            hw.restore(*ch, raw).unwrap();
            assert_eq!(hw.snapshot(*ch).unwrap(), *raw);
            watch("geri", 5);

            // A curve with the same temperatures that is nowhere slower than the old one.
            let mut fast = old;
            for p in &mut fast.curve.0 {
                p.pwm = p.pwm.max(204);
            }
            let t = Instant::now();
            hw.apply(*ch, &fast).unwrap();
            log(format!("eğri komutu {:.1} ms", ms(t)));
            assert_eq!(hw.config(*ch).unwrap(), fast);
            watch("hızlı eğri", 5);
            assert_eq!(hw.config(*ch).unwrap(), fast, "another program changed the setting");
            hw.restore(*ch, raw).unwrap();
            assert_eq!(hw.snapshot(*ch).unwrap(), *raw);
            watch("sonra", 2);
        }
        drop(undo);
        for (ch, raw) in &before {
            assert_eq!(hw.snapshot(*ch).unwrap(), *raw, "kanal {ch}");
        }
        log("TAMAM: bütün fan yazmaçları ilk haliyle aynı".into());
    }

    /// Stops a case fan the way the program does it, after making the firmware
    /// let go of it. Takes under a minute and restores the fan:
    /// `GCC_LITE_LIVE=report.txt GCC_LITE_FANS=1 cargo test stop_live -- --ignored`
    #[test]
    #[ignore = "changes real hardware"]
    fn stop_live() {
        use std::io::Write as _;

        struct Undo<'a>(&'a Hardware, usize, Vec<u8>);
        impl Drop for Undo<'_> {
            fn drop(&mut self) {
                for _ in 0..10 {
                    if self.0.restore(self.1, &self.2).is_ok() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(300));
                }
            }
        }

        let Ok(out) = std::env::var("GCC_LITE_LIVE") else { return };
        let ch: usize = std::env::var("GCC_LITE_FANS").unwrap().parse().unwrap();
        let file = std::cell::RefCell::new(std::fs::File::create(out).unwrap());
        let log = |s: String| writeln!(file.borrow_mut(), "{s}").unwrap();
        let hw = Hardware::open().unwrap();
        assert_eq!(hw.labels.fans[ch].unwrap().1, Role::Case, "only case fans are tested");
        let raw = hw.snapshot(ch).unwrap();
        let old = hw.config(ch).unwrap();
        log(format!("before: {old:?} stop {:?}", hw.stop(ch)));
        let watch = |what: &str, seconds: u64| {
            let rpm: Vec<u16> = (0..seconds)
                .map(|_| {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                    hw.sample().unwrap().rpm[ch]
                })
                .collect();
            let s = hw.sample().unwrap();
            log(format!("{what}: rpm {rpm:?}, {:?} °C, stop {:?}", s.temps, hw.stop(ch).unwrap()));
        };
        let undo = Undo(&hw, ch, raw.clone());
        watch("as it is", 2);
        // As if someone had left the function of the firmware behind
        let ec = hw.second.as_ref().unwrap();
        let par = hw.stop(ch).unwrap().unwrap()[1];
        ec.set_stop(&*hw.io, ch, [1, par, LET_GO_TEST]).unwrap();
        watch("the firmware may let go", 8);
        hw.apply(ch, &FanCfg { stop: Some(STOP_MAX), ..old }).unwrap();
        log(format!("{:?} at 30 °C: {}", hw.config(ch).unwrap(), hw.config(ch).unwrap().power(30.0)));
        watch("no power below 60 °C", 24);
        let mut fast = old;
        fast.curve.0.iter_mut().for_each(|p| p.pwm = p.pwm.max(204));
        hw.apply(ch, &fast).unwrap();
        watch("curve at 80 %", 8);
        drop(undo);
        watch("restored", 4);
        assert_eq!(hw.snapshot(ch).unwrap(), raw);
        log("OK: the registers are as before".into());
    }

    const LET_GO_TEST: u8 = 1;

    /// Writes the `original` records of a settings file back to the board:
    /// `GCC_LITE_RESTORE=gcc-lite.ini cargo test write_back -- --ignored`
    #[test]
    #[ignore = "changes real hardware"]
    fn write_back() {
        let Ok(ini) = std::env::var("GCC_LITE_RESTORE") else { return };
        let mut cfg = crate::config::Config::new("".into());
        cfg.parse(&std::fs::read_to_string(ini).unwrap());
        let hw = Hardware::open().unwrap();
        for (ch, f) in cfg.fans.iter().enumerate() {
            let Some(raw) = &f.original else { continue };
            if hw.snapshot(ch).unwrap() != *raw {
                hw.restore(ch, raw).unwrap();
                println!("channel {ch} restored");
            }
            assert_eq!(hw.snapshot(ch).unwrap(), *raw);
        }
    }

    #[test]
    fn rejects_a_source_the_chip_does_not_have() {
        let hw = Hardware::fake();
        let cfg = FanCfg { source: 7, hyst: 3, curve: Curve::full(), stop: None };
        assert_eq!(hw.apply(0, &cfg), Err(HwError::NoInterface));
        assert!(hw.restore(0, &[1, 2, 3]).is_err());
    }
}
