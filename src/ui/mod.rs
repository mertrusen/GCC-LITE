//! The interface: state, layout and drawing. Everything that belongs to the window
//! is in `window`; this part also runs, and is tested, without one.

mod frame;
pub mod gfx;
pub mod kit;
mod pages;
pub mod setup;
#[cfg(test)]
mod shots;
pub mod theme;
pub mod window;

use crate::config::{Config, Theme};
use crate::hw::HwError;
use crate::hw::board::{self, Board};
use crate::hw::zones::Layout;
use crate::service::Service;
use crate::startup::{Installed, Start};
use crate::t;
use crate::win;
use crate::worker::{Cmd, Notice, State};
use crate::{NAME, VERSION};
use gfx::{Canvas, Font, Rect, rect};
use kit::{Input, Memory, Ui, icon, id};
use theme::Palette;

pub use pages::{disks, fans, lights, memory, system, updates, wifi};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Home,
    System,
    Fans,
    Lights,
    Disks,
    Memory,
    Wifi,
    Updates,
    Settings,
}

impl Page {
    pub const ALL: [Page; 9] = [
        Page::Home,
        Page::System,
        Page::Fans,
        Page::Lights,
        Page::Disks,
        Page::Memory,
        Page::Wifi,
        Page::Updates,
        Page::Settings,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Page::Home => t!("Ana sayfa", "Home"),
            Page::System => t!("Sistem", "System"),
            Page::Fans => t!("Fanlar", "Fans"),
            Page::Lights => t!("Işıklar", "Lighting"),
            Page::Disks => t!("Diskler", "Drives"),
            Page::Memory => t!("Bellek", "Memory"),
            Page::Wifi => "WiFi",
            Page::Updates => t!("Güncellemeler", "Updates"),
            Page::Settings => t!("Ayarlar", "Settings"),
        }
    }
}

/// Jobs the pages ask for. The window does them after drawing.
pub enum Action {
    Hw(Cmd),
    /// Write the settings file
    Save,
    /// Send the lights to the controller after a short delay
    Lights,
    Elevate,
    OpenUrl(String),
    OpenFolder,
    /// Switch the fan service of GCC on or off
    GccService(bool),
    /// Open a part of Windows
    Open(String),
    CheckUpdates,
    /// The gaming mode of the WiFi was switched
    GameMode,
    SetStart(Start),
    /// Open the window that installs the program
    Setup,
    /// Language or theme changed
    Restyle,
}

pub struct Toast {
    pub text: String,
    pub bad: bool,
    pub until: u64,
}

pub struct App {
    pub cfg: Config,
    pub board: Board,
    pub cpu: String,
    pub layout: Layout,
    pub elevated: bool,
    /// State of the fan service of GCC
    pub gcc: Service,
    pub gcc_busy: bool,
    pub windows_dark: bool,
    pub page: Page,
    pub hw: State,
    pub fans: fans::View,
    pub lights: lights::View,
    pub disks: disks::View,
    pub memory: memory::View,
    pub system: system::View,
    pub wifi: wifi::View,
    pub updates: updates::View,
    /// How the program starts with Windows; `None` until that was read
    pub start: Option<Installed>,
    pub toast: Option<Toast>,
    pub actions: Vec<Action>,
    /// Time of the frame, ms
    pub now: u64,
    pub canvas: Option<Canvas>,
    mem: Memory,
}

const SIDE: f32 = 212.0;

impl App {
    pub fn new(mut cfg: Config) -> App {
        let board = board::read();
        cfg.use_on(&board.model);
        let layout = board.zones(None);
        let lights = lights::View::new(&cfg, layout.zones);
        let key = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";
        let cpu = win::reg_text(win::Root::Machine, key, "ProcessorNameString", 0).unwrap_or_default();
        App {
            cfg,
            cpu: short_cpu(&cpu),
            layout,
            board,
            elevated: win::is_elevated(),
            gcc: Service::Missing,
            gcc_busy: false,
            windows_dark: win::dark_mode(),
            page: Page::Home,
            hw: State::default(),
            fans: Default::default(),
            lights,
            disks: Default::default(),
            memory: Default::default(),
            system: Default::default(),
            wifi: Default::default(),
            updates: Default::default(),
            start: None,
            toast: None,
            actions: Vec::new(),
            now: win::tick(),
            canvas: None,
            mem: Memory::default(),
        }
    }

    pub fn palette(&self) -> &'static Palette {
        let dark = match self.cfg.theme {
            Theme::Auto => self.windows_dark,
            Theme::Dark => true,
            Theme::Light => false,
        };
        if dark { &theme::DARK } else { &theme::LIGHT }
    }

    pub fn act(&mut self, a: Action) {
        self.actions.push(a);
    }

    pub fn go(&mut self, page: Page) {
        if self.page != page {
            self.page = page;
            self.mem.reset();
        }
    }

    pub fn say(&mut self, text: impl Into<String>, bad: bool) {
        // A message of success must not cover the error before it.
        if !bad && self.toast.as_ref().is_some_and(|t| t.bad && t.until > self.now) {
            return;
        }
        let text = text.into();
        let ms = 2500 + 45 * text.chars().count() as u64;
        self.toast = Some(Toast { text, bad, until: self.now + ms });
    }

    /// Turns results of the worker into messages.
    pub fn announce(&mut self, n: Notice) {
        match n {
            Notice::FanApplied => self.say(
                t!("Uygulandı. Fan yeni hızına yavaş yavaş geçer.", "Applied. The fan eases into its new speed."),
                false,
            ),
            Notice::FanRestored => {
                self.say(t!("Fan ilk ayarına döndü.", "Fan restored to its original settings."), false)
            }
            // What was done was said already; this only covers the rest.
            Notice::FansApplied if self.toast.as_ref().is_some_and(|t| t.until > self.now) => {}
            Notice::FansApplied => self.say(
                t!("Uygulandı. Fanlar yeni hızına yavaş yavaş geçer.", "Applied. The fans ease into their new speed."),
                false,
            ),
            Notice::FanFailed(e) => self.say(hw_error(e), true),
            Notice::LightFailed(HwError::NoInterface) => {
                self.say(t!("Işık denetleyicisi bulunamadı.", "No lighting controller found."), true)
            }
            Notice::LightFailed(e) => self.say(hw_error(e), true),
        }
    }

    /// Moving the mouse draws again only if that changes something.
    pub fn needs_frame_for_move(&self, x: f32, y: f32) -> bool {
        self.mem.active != 0 || self.mem.over(x, y) != self.mem.hot
    }

    /// Handles one event and draws the page.
    pub fn frame(&mut self, mut input: Input) {
        let Some(mut canvas) = self.canvas.take() else { return };
        let mut mem = std::mem::take(&mut self.mem);
        let before = self.page;
        for _ in 0..4 {
            let mut ui = Ui::begin(&mut canvas, self.palette(), &mut mem, input);
            self.draw(&mut ui);
            ui.end();
            if self.page != before {
                self.fans.naming = None;
            }
            if self.page != before && self.mem_reset_needed(&mut mem) {
                continue;
            }
            if !mem.again {
                break;
            }
            // The event must not count twice; only draw the new state.
            input = Input { x: input.x, y: input.y, down: input.down, ..Input::default() };
        }
        self.mem = mem;
        self.canvas = Some(canvas);
    }

    fn mem_reset_needed(&self, mem: &mut Memory) -> bool {
        let had = mem.has_popup();
        if had {
            mem.reset();
        }
        had
    }

    fn draw(&mut self, ui: &mut Ui) {
        let (w, h) = (ui.c.width as f32 / ui.c.scale, ui.c.height as f32 / ui.c.scale);
        ui.c.clear(ui.p.bg);
        self.sidebar(ui, rect(0.0, 0.0, SIDE, h));
        let r = content(ui.c);
        match self.page {
            Page::Home => pages::home::draw(self, ui, r),
            Page::System => pages::system::draw(self, ui, r),
            Page::Fans => pages::fans::draw(self, ui, r),
            Page::Lights => pages::lights::draw(self, ui, r),
            Page::Disks => pages::disks::draw(self, ui, r),
            Page::Memory => pages::memory::draw(self, ui, r),
            Page::Wifi => pages::wifi::draw(self, ui, r),
            Page::Updates => pages::updates::draw(self, ui, r),
            Page::Settings => pages::settings::draw(self, ui, r),
        }
        self.draw_toast(ui, rect(SIDE, 0.0, w - SIDE, h));
    }

    fn sidebar(&mut self, ui: &mut Ui, r: Rect) {
        let p = ui.p;
        ui.c.fill(r, p.side);
        ui.c.logo(36.0, 42.0, 18.0, p.text);
        ui.text(rect(66.0, 24.0, 140.0, 36.0), NAME, Font::Heading, p.text);
        let icons =
            [icon::HOME, icon::PULSE, "", icon::LIGHT, icon::DRIVE, icon::CHIP, icon::WIFI, icon::SYNC, icon::GEAR];
        for (i, page) in Page::ALL.into_iter().enumerate() {
            let cell = rect(12.0, 84.0 + 44.0 * i as f32, r.w - 24.0, 40.0);
            let s = ui.sense(id("page", i), cell);
            let on = self.page == page;
            if on || s.over {
                ui.c.round(cell, 8.0, if on { p.soft } else { gfx::lerp(p.side, p.hover, 0.6) });
            }
            if on {
                ui.c.round(rect(cell.x, cell.y + 11.0, 3.0, 18.0), 1.5, p.accent);
            }
            ui.ring(cell, 8.0, s);
            let ink = if on { p.accent } else { p.dim };
            if page == Page::Fans {
                ui.c.propeller(cell.x + 26.0, cell.y + 20.0, 9.0, ink);
            } else {
                ui.center(rect(cell.x + 14.0, cell.y, 24.0, cell.h), icons[i], Font::Icon, ink);
            }
            let label = rect(cell.x + 50.0, cell.y, cell.w - 56.0, cell.h);
            ui.text(label, page.title(), Font::Strong, if on { p.accent } else { p.text });
            let news = self.updates.newer();
            if page == Page::Updates && news > 0 {
                let b = rect(cell.right() - 32.0, cell.y + 10.0, 20.0, 20.0);
                ui.c.round(b, 10.0, p.fill);
                ui.center(b, &news.to_string(), Font::Small, p.on_fill);
            }
            if s.clicked {
                self.page = page;
            }
        }
        let foot = rect(20.0, r.bottom() - 58.0, r.w - 32.0, 20.0);
        let (dot, mode) = if self.elevated {
            (p.accent, t!("Yönetici olarak açık", "Running as administrator"))
        } else {
            (p.warn, t!("Sınırlı mod", "Limited mode"))
        };
        ui.c.disc(foot.x + 4.0, foot.y + 10.0, 4.0, dot);
        ui.text(rect(foot.x + 16.0, foot.y, foot.w - 16.0, 20.0), mode, Font::Small, p.dim);
        let version = format!("{NAME} {VERSION}");
        ui.text(rect(foot.x, foot.y + 22.0, foot.w, 18.0), &version, Font::Small, p.dim);
    }

    fn draw_toast(&mut self, ui: &mut Ui, r: Rect) {
        let Some(toast) = self.toast.as_ref().filter(|t| t.until > self.now) else {
            self.toast = None;
            return;
        };
        let p = ui.p;
        let w = (ui.c.measure(&toast.text, Font::Body) + 62.0).min(r.w - 40.0);
        let h = (ui.c.paragraph_height(w - 58.0, &toast.text, Font::Body) + 24.0).max(44.0);
        // At the top, because every page has buttons at the bottom.
        let b = rect(r.x + (r.w - w) / 2.0, 14.0, w, h);
        let ink = if toast.bad { p.bad } else { p.accent };
        for (d, a) in [(6.0, 0.10), (3.0, 0.16)] {
            ui.c.round_alpha(rect(b.x - d, b.y - d + 3.0, b.w + 2.0 * d, b.h + 2.0 * d), 10.0 + d, 0, a);
        }
        ui.c.card(b, 10.0, p.card, gfx::lerp(p.border, ink, 0.5));
        let mark = if toast.bad { icon::WARN } else { icon::CHECK };
        ui.center(rect(b.x + 14.0, b.y, 20.0, b.h), mark, Font::Icon, ink);
        let text_h = h - 24.0;
        ui.c.paragraph(
            rect(b.x + 44.0, b.y + (h - text_h) / 2.0 + 1.0, b.w - 56.0, text_h),
            &toast.text,
            Font::Body,
            p.text,
        );
    }
}

/// Where pages are drawn.
fn content(c: &Canvas) -> Rect {
    let (w, h) = (c.width as f32 / c.scale, c.height as f32 / c.scale);
    rect(SIDE + 28.0, 22.0, (w - SIDE - 56.0).max(0.0), (h - 44.0).max(0.0))
}

/// `AMD Ryzen 7 9700X 8-Core Processor` → `AMD Ryzen 7 9700X`
fn short_cpu(s: &str) -> String {
    let s = s.replace("(R)", "").replace("(TM)", "").replace(" CPU", "");
    let cut = s
        .split_whitespace()
        .take_while(|w| !w.contains("-Core") && *w != "Processor" && *w != "@" && *w != "with")
        .collect::<Vec<_>>();
    cut.join(" ")
}

pub fn hw_error(e: HwError) -> String {
    match e {
        HwError::AccessDenied => t!("Bunun için yönetici izni gerekiyor.", "This needs administrator rights.").into(),
        HwError::NoInterface => {
            t!("Bu kartta gereken donanım bulunamadı.", "The required hardware was not found on this board.").into()
        }
        HwError::Busy => t!(
            "Donanımı şu an başka bir program kullanıyor. Biraz sonra yeniden dene.",
            "Another program is using the hardware right now. Try again in a moment."
        )
        .into(),
        HwError::Verify => t!(
            "Çip bu ayarı kabul etmedi, önceki ayar geri yüklendi.",
            "The chip did not accept this setting, so the previous one was restored."
        )
        .into(),
        HwError::Partial => t!(
            "Fan ayarı yarım kaldı. Bilgisayarı yeniden başlat; BIOS fanı kendi ayarına döndürür.",
            "The fan setting was only partly written. Restart the computer; the BIOS will reset the fan."
        )
        .into(),
        HwError::OutOfWindow => t!("Beklenmeyen bir iç hata oluştu.", "An unexpected internal error occurred.").into(),
        HwError::Win32(c) => format!("{} {c}.", t!("Windows hata verdi: kod", "Windows returned error code")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_names_are_shortened() {
        assert_eq!(short_cpu("AMD Ryzen 7 9700X 8-Core Processor             "), "AMD Ryzen 7 9700X");
        assert_eq!(short_cpu("Intel(R) Core(TM) i7-14700K"), "Intel Core i7-14700K");
        assert_eq!(short_cpu("Intel(R) Core(TM) i5-10400 CPU @ 2.90GHz"), "Intel Core i5-10400");
        assert_eq!(short_cpu("AMD Ryzen 5 5600G with Radeon Graphics"), "AMD Ryzen 5 5600G");
    }
}
