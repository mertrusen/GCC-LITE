//! The window that installs the program, and the one that removes it.

use std::cell::RefCell;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

use super::frame::{self, Fit, Icons, Pointer};
use super::gfx::{Canvas, Font, Rect, rect};
use super::kit::{Input, Key, Look, Memory, Ui, icon, id};
use super::theme::{self, Palette};
use crate::config::{Config, Theme};
use crate::install::{self, Options};
use crate::service::{self, Service};
use crate::startup::{self, Start};
use crate::t;
use crate::win::{self, wide};
use crate::{NAME, VERSION, instance, legal};

const CLASS: *const u16 = w!("GccLite.Setup");
const MSG_DONE: u32 = WM_APP + 1;
/// Instead of an exit code: the question of Windows was answered with No.
const DECLINED: usize = usize::MAX;

const WIDTH: f32 = 540.0;
const HEAD: f32 = 64.0;
const ROW: f32 = 58.0;
const NOTE: f32 = 80.0;
const BUTTONS: f32 = 36.0;

#[derive(Clone, PartialEq, Debug)]
enum Phase {
    Ask,
    Working,
    /// Only seen after removing; an installed program opens itself
    Done,
    Failed(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Press {
    Go,
    License,
    Close,
}

struct Setup {
    remove: bool,
    /// Version of the installed copy
    have: Option<String>,
    /// How the installed copy starts now
    start: Start,
    tray: bool,
    desktop: bool,
    /// Nobody has set the fans with this program yet: give them the recommended setting?
    stock: Option<bool>,
    /// The fan service of GCC runs, installing switches it off
    gcc_on: bool,
    /// The service was switched off by this program, removing brings it back
    gcc_back: bool,
    delete_settings: bool,
    /// Removed, but the fans did not get their old settings back
    fans_kept: bool,
    phase: Phase,
    palette: &'static Palette,
    canvas: Option<Canvas>,
    mem: Memory,
}

impl Setup {
    fn new(cfg: &Config, remove: bool) -> Setup {
        let have = install::installed();
        let start = startup::status(cfg).start;
        let gcc = service::state();
        let dark = match cfg.theme {
            Theme::Auto => win::dark_mode(),
            Theme::Dark => true,
            Theme::Light => false,
        };
        Setup {
            remove,
            start,
            tray: have.is_none() || start != Start::Off,
            desktop: have.is_some() && install::has_desktop_link(),
            stock: (have.is_none() && cfg.fans.iter().all(|f| f.cfg.is_none())).then_some(true),
            gcc_on: gcc == Service::Running,
            gcc_back: cfg.gcc_off && gcc == Service::Disabled,
            have,
            delete_settings: false,
            fans_kept: false,
            phase: Phase::Ask,
            palette: if dark { &theme::DARK } else { &theme::LIGHT },
            canvas: None,
            mem: Memory::default(),
        }
    }

    /// What the process with administrator rights is started with.
    fn arguments(&self) -> String {
        if self.remove {
            let settings = if self.delete_settings { " --settings" } else { "" };
            return format!("--uninstall --quiet{settings}");
        }
        let start = match (self.tray, self.start) {
            (false, _) => Start::Off,
            (true, Start::Apply) => Start::Apply,
            (true, _) => Start::Tray,
        };
        let o = Options { start, desktop: self.desktop, stock: self.stock == Some(true) };
        format!("--install {}", o.arguments())
    }

    fn rows(&self) -> usize {
        if self.remove { 1 } else { 2 + usize::from(self.stock.is_some()) }
    }

    /// Height of the inside of the window.
    fn height(&self) -> f32 {
        24.0 + HEAD + 16.0 + self.rows() as f32 * ROW + 12.0 + 12.0 + NOTE + 16.0 + BUTTONS + 24.0
    }

    fn frame(&mut self, mut input: Input) -> Option<Press> {
        let mut canvas = self.canvas.take()?;
        let mut mem = std::mem::take(&mut self.mem);
        let mut press = None;
        for _ in 0..4 {
            let mut ui = Ui::begin(&mut canvas, self.palette, &mut mem, input);
            press = press.or(self.draw(&mut ui));
            ui.end();
            if !mem.again {
                break;
            }
            input = Input { x: input.x, y: input.y, down: input.down, ..Input::default() };
        }
        self.mem = mem;
        self.canvas = Some(canvas);
        press
    }

    fn draw(&mut self, ui: &mut Ui) -> Option<Press> {
        let p = ui.p;
        ui.c.clear(p.bg);
        let mut r = rect(28.0, 24.0, WIDTH - 56.0, self.height() - 48.0);
        let mut head = r.top(HEAD);
        ui.c.logo(head.x + 29.0, head.y + 32.0, 28.0, p.text);
        head.left(74.0);
        let (title, sub) = if self.remove {
            (
                t!("GCC LITE'ı kaldır", "Remove GCC LITE").to_string(),
                t!(
                    "Program, kısayolları ve başlangıç görevi silinir.",
                    "Deletes the program, its shortcuts and its startup task."
                ),
            )
        } else {
            (
                format!("{NAME} {VERSION}"),
                t!(
                    "GIGABYTE anakartlar için fan, ışık, disk ve güncelleme aracı",
                    "Fans, lighting, drives and updates for GIGABYTE motherboards"
                ),
            )
        };
        ui.text(rect(head.x, head.y + 6.0, head.w, 30.0), &title, Font::Heading, p.text);
        ui.text(rect(head.x, head.y + 37.0, head.w, 20.0), sub, Font::Small, p.dim);
        r.gap(16.0);

        let card = r.top(self.rows() as f32 * ROW + 12.0);
        ui.card(card);
        if self.phase == Phase::Done {
            let (x, y) = card.center();
            ui.c.disc(x - 100.0, y, 14.0, p.soft);
            ui.center(rect(x - 114.0, y - 14.0, 28.0, 28.0), icon::CHECK, Font::Icon, p.accent);
            ui.text(
                rect(x - 76.0, y - 14.0, 220.0, 28.0),
                t!("GCC LITE kaldırıldı", "GCC LITE was removed"),
                Font::Title,
                p.text,
            );
        } else {
            self.options(ui, card.pad(18.0, 6.0));
        }
        r.gap(12.0);
        self.note(ui, r.top(NOTE));
        r.gap(16.0);
        self.buttons(ui, r.top(BUTTONS))
    }

    fn options(&mut self, ui: &mut Ui, mut b: Rect) {
        ui.enabled = self.phase != Phase::Working;
        if self.remove {
            let name = t!("Ayarlarımı da sil", "Delete my settings too");
            let about = t!("Fan eğrilerin, ışıkların ve tercihlerin.", "Your fan curves, lights and preferences.");
            row(ui, &mut b, name, about, &mut self.delete_settings);
        } else {
            let name = t!("Windows ile başlat", "Start with Windows");
            let about = t!(
                "Tepside bekler, fan ve ışık ayarlarını açılışta uygular.",
                "Waits in the tray and applies your fan and light settings."
            );
            row(ui, &mut b, name, about, &mut self.tray);
            let name = t!("Masaüstüne kısayol koy", "Put a shortcut on the desktop");
            let about = t!("Başlat menüsüne her durumda eklenir.", "The Start menu gets one in any case.");
            row(ui, &mut b, name, about, &mut self.desktop);
            if let Some(stock) = &mut self.stock {
                let name = t!("Önerilen fan ayarını kullan", "Use the recommended fan setting");
                let about = t!(
                    "Boşta sessiz, ısındıkça hızlı. Sonradan değiştirebilirsin.",
                    "Quiet when idle, faster when warm. You can change it later."
                );
                row(ui, &mut b, name, about, stock);
            }
        }
        ui.enabled = true;
    }

    fn note(&self, ui: &mut Ui, r: Rect) {
        let p = ui.p;
        if let Phase::Failed(why) = &self.phase {
            ui.note(r, icon::WARN, why, true, 0.0);
            return;
        }
        let text = if !self.remove {
            let mut lines = vec![
                t!("Ücretsiz ve açık kaynak (MIT), garantisi yoktur.", "Free and open source (MIT), without warranty.")
                    .to_owned(),
                format!("{} {}", t!("Klasör:", "Folder:"), install::folder().display()),
            ];
            lines.extend(self.have.as_ref().map(|v| format!("{} {v}", t!("Kurulu sürüm:", "Installed version:"))));
            if self.gcc_on {
                let gcc = t!(
                    "GCC'nin fan hizmeti kapanır, kaldırınca geri açılır.",
                    "Switches off GCC's fan service; removing switches it on again."
                );
                lines.push(gcc.into());
            }
            lines.join("\n")
        } else {
            let fans = if self.fans_kept {
                t!(
                    "Fanlar eski ayarlarına döndürülemedi. BIOS'taki Smart Fan sayfasından ayarlayabilirsin.",
                    "The fans could not be set back. You can set them in the BIOS, on the Smart Fan page."
                )
            } else {
                t!("Fanlar, bu programdan önceki ayarlarına döner.", "The fans get the settings back they had before.")
            };
            let gcc = t!("GCC'nin fan hizmeti yeniden açılır.", "GCC's fan service is switched on again.");
            if self.gcc_back { format!("{fans} {gcc}") } else { fans.into() }
        };
        ui.c.paragraph(rect(r.x + 4.0, r.y + 4.0, r.w - 8.0, r.h - 4.0), &text, Font::Small, p.dim);
    }

    fn buttons(&mut self, ui: &mut Ui, mut r: Rect) -> Option<Press> {
        let mut press = None;
        let go = match (self.remove, &self.phase) {
            (_, Phase::Done) => t!("Kapat", "Close"),
            (false, Phase::Working) => t!("Kuruluyor…", "Installing…"),
            (true, Phase::Working) => t!("Kaldırılıyor…", "Removing…"),
            (true, _) => t!("Kaldır", "Remove"),
            (false, _) => match self.have.as_deref() {
                None => t!("Kur", "Install"),
                Some(VERSION) => t!("Yeniden kur", "Reinstall"),
                Some(_) => t!("Güncelle", "Update"),
            },
        };
        let working = self.phase == Phase::Working;
        ui.enabled = !working;
        if !self.remove {
            let label = t!("Açık kaynak", "License");
            let c = rect(r.x, r.y, ui.button_width("", label), r.h);
            if ui.button(c, id("license", 0), "", label, Look::Normal) {
                press = Some(Press::License);
            }
        }
        let shield = if self.phase == Phase::Done || working { "" } else { icon::SHIELD };
        let w = ui.button_width(shield, go).max(110.0);
        if ui.button(r.take_right(w), id("go", 0), shield, go, Look::Primary) {
            press = Some(if self.phase == Phase::Done { Press::Close } else { Press::Go });
        }
        r.take_right(10.0);
        if self.phase != Phase::Done {
            let label = t!("Vazgeç", "Cancel");
            let w = ui.button_width("", label).max(96.0);
            if ui.button(r.take_right(w), id("close", 0), "", label, Look::Normal) {
                press = Some(Press::Close);
            }
        }
        ui.enabled = true;
        // Escape has to work while nothing has the focus.
        if ui.i.key == Some(Key::Escape) && !working {
            press = Some(Press::Close);
        }
        press
    }

    /// The other process has ended.
    fn finished(&mut self, code: usize) {
        self.phase = match code {
            0 => Phase::Done,
            code if code == install::FANS_KEPT as usize => {
                self.fans_kept = true;
                Phase::Done
            }
            DECLINED => Phase::Failed(
                t!(
                    "Yönetici izni verilmedi, hiçbir şey değişmedi.",
                    "Administrator rights were not granted; nothing was changed."
                )
                .into(),
            ),
            code => {
                let what = if self.remove {
                    t!("Kaldırılamadı.", "Removing failed.")
                } else {
                    t!("Kurulamadı.", "Installing failed.")
                };
                // Other errors than those of Windows are reported as 1.
                let why =
                    if code > 1 { std::io::Error::from_raw_os_error(code as i32).to_string() } else { String::new() };
                Phase::Failed(format!("{what} {why}"))
            }
        };
    }
}

fn row(ui: &mut Ui, b: &mut Rect, name: &str, about: &str, on: &mut bool) {
    let p = ui.p;
    let mut r = b.top(ROW);
    let c = r.take_right(60.0);
    let mid = r.y + r.h / 2.0;
    ui.text(rect(r.x, mid - 21.0, r.w, 21.0), name, Font::Strong, if ui.enabled { p.text } else { p.dim });
    ui.text(rect(r.x, mid, r.w, 20.0), about, Font::Small, p.dim);
    if ui.toggle(rect(c.x, mid - 18.0, c.w, 36.0), id(name, 0), *on) {
        *on ^= true;
        ui.m.again = true;
    }
}

// ---------------------------------------------------------------- window

struct Win {
    hwnd: HWND,
    setup: Setup,
    pointer: Pointer,
    icons: Icons,
}

thread_local! {
    static WIN: RefCell<Option<Win>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Win) -> R) -> Option<R> {
    WIN.with(|w| w.try_borrow_mut().ok()?.as_mut().map(f))
}

pub fn run(cfg: Config, remove: bool) {
    unsafe {
        let other = FindWindowW(CLASS, null());
        if !other.is_null() {
            SetForegroundWindow(other);
            return;
        }
        let setup = Setup::new(&cfg, remove);
        let instance = GetModuleHandleW(null());
        let mut class: WNDCLASSEXW = std::mem::zeroed();
        class.cbSize = size_of::<WNDCLASSEXW>() as u32;
        class.lpfnWndProc = Some(wndproc);
        class.hInstance = instance;
        class.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        class.lpszClassName = CLASS;
        RegisterClassExW(&class);
        let title = wide(if remove {
            t!("GCC LITE'ı kaldır", "Remove GCC LITE")
        } else {
            t!("GCC LITE kurulumu", "GCC LITE setup")
        });
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let (x, y) = (CW_USEDEFAULT, CW_USEDEFAULT);
        let hwnd =
            CreateWindowExW(0, CLASS, title.as_ptr(), style, x, y, 540, 420, null_mut(), null_mut(), instance, null());
        if hwnd.is_null() {
            return;
        }
        frame::center(hwnd, WIDTH as i32, setup.height().ceil() as i32);
        frame::style(hwnd, setup.palette, setup.palette.bg);
        let icons = Icons::load(hwnd);
        WIN.set(Some(Win { hwnd, setup, pointer: Pointer::default(), icons }));
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        WIN.set(None);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let handled = with(|w| {
            if let Some(input) = w.pointer.read(hwnd, msg, wp, lp) {
                frame::fit(hwnd, &mut w.setup.canvas);
                let press = w.setup.frame(input);
                InvalidateRect(hwnd, null(), 0);
                w.press(press);
                return true;
            }
            match msg {
                WM_PAINT => w.paint(),
                WM_ERASEBKGND => {}
                WM_DPICHANGED => {
                    w.icons = Icons::load(hwnd);
                    frame::center(hwnd, WIDTH as i32, w.setup.height().ceil() as i32);
                }
                MSG_DONE => {
                    w.setup.finished(wp);
                    if w.setup.phase == Phase::Done && !w.setup.remove {
                        PostMessageW(hwnd, WM_CLOSE, 0, 0);
                    }
                    frame::fit(hwnd, &mut w.setup.canvas);
                    let input = w.pointer.still();
                    w.setup.frame(input);
                    InvalidateRect(hwnd, null(), 0);
                }
                // The other process would be left without anybody waiting for it.
                WM_CLOSE if w.setup.phase == Phase::Working => {}
                _ => return false,
            }
            true
        });
        match (handled, msg) {
            (Some(true), WM_ERASEBKGND) => 1,
            (Some(true), _) => 0,
            (_, WM_DESTROY) => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

impl Win {
    fn paint(&mut self) {
        unsafe {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(self.hwnd, &mut ps);
            if frame::fit(self.hwnd, &mut self.setup.canvas) == Fit::New {
                let input = self.pointer.still();
                self.setup.frame(input);
            }
            if let Some(c) = &self.setup.canvas {
                c.present(dc);
            }
            EndPaint(self.hwnd, &ps);
        }
    }

    fn press(&mut self, press: Option<Press>) {
        match press {
            None => {}
            Some(Press::Close) => {
                unsafe { PostMessageW(self.hwnd, WM_CLOSE, 0, 0) };
            }
            Some(Press::License) => {
                // Not on this thread: opening a file can call back into the window.
                let _ = std::thread::Builder::new().name("license".into()).spawn(legal::show);
            }
            Some(Press::Go) => {
                self.setup.phase = Phase::Working;
                let input = self.pointer.still();
                self.setup.frame(input);
                let (args, remove, target) = (self.setup.arguments(), self.setup.remove, self.hwnd as isize);
                let spawned = std::thread::Builder::new().name("setup".into()).spawn(move || {
                    let code = win::run_elevated_and_wait(&args, target as HWND);
                    if code == Some(0) && !remove {
                        // This window is in front, so only this process may put another there.
                        instance::show(8000);
                    }
                    unsafe { PostMessageW(target as HWND, MSG_DONE, code.map_or(DECLINED, |c| c as usize), 0) };
                });
                if spawned.is_err() {
                    self.setup.finished(1);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::{self, Lang};
    use crate::ui::shots::{Dice, save};
    use std::path::PathBuf;

    fn sample(remove: bool) -> Setup {
        let mut s = Setup::new(&Config::new(PathBuf::from("x.ini")), remove);
        (s.have, s.start, s.tray, s.desktop, s.stock) = (None, Start::Off, true, false, Some(true));
        (s.gcc_on, s.gcc_back) = (true, true);
        s
    }

    fn size(s: &mut Setup, scale: f32) {
        s.canvas = Canvas::new((WIDTH * scale) as i32, (s.height() * scale) as i32, scale);
    }

    #[test]
    fn the_choice_reaches_the_other_process() {
        let mut s = sample(false);
        assert_eq!(s.arguments(), "--install --start=tray --stock-fans");
        (s.tray, s.desktop, s.stock) = (false, true, None);
        assert_eq!(s.arguments(), "--install --start=off --desktop");
        (s.tray, s.start) = (true, Start::Apply);
        assert_eq!(s.arguments(), "--install --start=apply --desktop", "the way it starts is kept");
        let mut s = sample(true);
        assert_eq!(s.arguments(), "--uninstall --quiet");
        s.delete_settings = true;
        assert_eq!(s.arguments(), "--uninstall --quiet --settings");
    }

    #[test]
    fn the_license_is_one_click_away() {
        let license = |remove: bool| {
            let mut s = sample(remove);
            size(&mut s, 1.0);
            s.frame(Input::default());
            (0..12).any(|n| {
                let (x, y) = s.mem.spot(n).unwrap();
                s.frame(Input { x, y, down: true, pressed: true, ..Input::default() });
                s.frame(Input { x, y, released: true, ..Input::default() }) == Some(Press::License)
            })
        };
        assert!(license(false) && !license(true));
    }

    #[test]
    fn results_are_explained() {
        let mut s = sample(true);
        s.finished(install::FANS_KEPT as usize);
        assert!(s.phase == Phase::Done && s.fans_kept, "it is gone all the same");
        let mut s = sample(false);
        s.finished(DECLINED);
        assert!(matches!(&s.phase, Phase::Failed(t) if !t.is_empty()));
        s.finished(5);
        assert!(matches!(&s.phase, Phase::Failed(t) if t.contains('5')), "{:?}", s.phase);
        s.finished(1);
        assert!(matches!(&s.phase, Phase::Failed(_)));
        s.finished(0);
        assert_eq!(s.phase, Phase::Done);
    }

    #[test]
    fn random_input() {
        let mut dice = Dice::new(7);
        for remove in [false, true] {
            for phase in [Phase::Ask, Phase::Working, Phase::Done, Phase::Failed("x ".repeat(90))] {
                let mut s = sample(remove);
                size(&mut s, 1.25);
                s.phase = phase.clone();
                for _ in 0..150 {
                    let spot = s.mem.spot(dice.next()).unwrap_or((5.0, 5.0));
                    for (down, pressed, released) in [(true, true, false), (false, false, true)] {
                        let i = Input { x: spot.0, y: spot.1, down, pressed, released, ..Input::default() };
                        let press = s.frame(i);
                        assert!(press.is_none() || s.phase != Phase::Working, "busy buttons do nothing");
                    }
                    s.frame(Input { key: Some(Key::Tab), ..Input::default() });
                }
            }
        }
    }

    #[test]
    #[ignore = "writes pictures"]
    fn pictures() {
        let dir = PathBuf::from(std::env::var("GCC_LITE_SHOTS").expect("GCC_LITE_SHOTS"));
        for lang in Lang::ALL {
            let l = lang.code();
            lang::set(lang);
            let shot = |name: &str, remove: bool, prepare: &dyn Fn(&mut Setup)| {
                let mut s = sample(remove);
                prepare(&mut s);
                size(&mut s, 1.0);
                s.frame(Input::default());
                save(s.canvas.as_mut().unwrap(), &dir, &format!("{name}-{l}"));
            };
            shot("setup-new", false, &|s| s.palette = &theme::DARK);
            shot("setup-update", false, &|s| {
                (s.palette, s.have, s.stock) = (&theme::LIGHT, Some("0.1.0".into()), None);
            });
            shot("setup-failed", false, &|s| {
                s.palette = &theme::DARK;
                s.finished(DECLINED);
            });
            shot("setup-remove", true, &|s| s.palette = &theme::DARK);
            shot("setup-removed", true, &|s| (s.palette, s.phase) = (&theme::LIGHT, Phase::Done));
        }
    }
}
