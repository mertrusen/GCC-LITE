//! Window, tray icon and message loop.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_RESPECT_QUIET_TIME, NIIF_USER, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NIM_SETVERSION, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

use super::frame::{self, Fit, Icons, Pointer};
use super::gfx::Rect;
use super::kit::Input;
use super::pages::{disks, home::preset_name, lights, memory, wifi};
use super::{Action, App, Page};
use crate::NAME;
use crate::background;
use crate::config::Config;
use crate::disk::{self, Disk};
use crate::hw::curve::Preset;
use crate::hw::rgb::{Effect, Light, Zone};
use crate::net::updates::{self, Report};
use crate::net::wlan::Wlan;
use crate::service;
use crate::startup::{self, Installed};
use crate::system::{Choice, Load, Watch};
use crate::t;
use crate::win::{self, wide};
use crate::worker::{Cmd, Status, Worker};

pub const CLASS: *const u16 = w!("GccLite.Window");

const MSG_STATE: u32 = WM_APP + 1;
const MSG_TRAY: u32 = WM_APP + 2;
const MSG_NET: u32 = WM_APP + 3;
const MSG_START: u32 = WM_APP + 4;
const MSG_SERVICE: u32 = WM_APP + 5;
const MSG_DISKS: u32 = WM_APP + 6;
const MSG_LOAD: u32 = WM_APP + 7;

const T_WIFI: usize = 1;
const T_ANIM: usize = 2;
const T_LIGHT: usize = 3;
const T_TOAST: usize = 4;
const T_HOUR: usize = 5;
const T_BOOST: usize = 6;
const T_CHECK: usize = 7;
const T_RESUME: usize = 8;
const T_DISKS: usize = 9;
const T_MEMORY: usize = 10;
const T_GAME: usize = 11;
const T_GAUGE: usize = 12;

const WIDTH: i32 = 1060;
const HEIGHT: i32 = 700;
const DAY: u64 = 24 * 3600;

/// A second start of the program sends this to the window that is open.
pub fn show_message() -> u32 {
    unsafe { RegisterWindowMessageW(w!("GccLite.Show")) }
}

/// A new process with administrator rights sends this to the old one.
pub fn quit_message() -> u32 {
    unsafe { RegisterWindowMessageW(w!("GccLite.Quit")) }
}

/// Jobs that cannot run while the state of the window is borrowed: they have a
/// message loop of their own and come back into the window.
enum Job {
    Elevate,
    Open(String),
    Url(String),
    Menu,
    Close,
}

type Shared<T> = Arc<Mutex<Option<T>>>;

struct Win {
    hwnd: HWND,
    app: App,
    worker: Worker,
    posted: Arc<AtomicBool>,
    net: Shared<Report>,
    start: Shared<(Installed, Option<String>)>,
    service: Shared<Result<(), u32>>,
    disks: Shared<Vec<Disk>>,
    /// When the drives were last read
    disks_at: u64,
    load: Shared<Load>,
    /// Runs while the system page is open, with what it was asked for
    watch: Option<(Watch, Choice)>,
    jobs: VecDeque<Job>,
    visible: bool,
    /// The surface shows the latest state
    fresh: bool,
    /// The saved settings were sent to the chip in this session
    applied: bool,
    /// Write the settings file when dragging ends
    unsaved: bool,
    pointer: Pointer,
    timers: u32,
    lights_off: bool,
    icons: Icons,
    tip_at: u64,
    gcc_at: u64,
    /// Holds the adapter in its low-latency mode
    game: Option<Wlan>,
    /// Where a click on the last notification leads
    balloon_page: Page,
    msg_show: u32,
    msg_quit: u32,
    msg_taskbar: u32,
}

thread_local! {
    static WIN: RefCell<Option<Win>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Win) -> R) -> Option<R> {
    WIN.with(|w| w.try_borrow_mut().ok()?.as_mut().map(f))
}

pub fn run(cfg: Config, hidden: bool) {
    unsafe {
        let instance = GetModuleHandleW(null());
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: CLASS,
            hIconSm: null_mut(),
        };
        RegisterClassExW(&class);
        let hwnd = CreateWindowExW(
            0,
            CLASS,
            w!("GCC LITE"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            WIDTH,
            HEIGHT,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return;
        }
        frame::center(hwnd, WIDTH, HEIGHT);
        let state = Win::new(hwnd, cfg);
        WIN.set(Some(state));
        with(|w| {
            w.tray(NIM_ADD);
            w.restyle();
            if hidden { w.hidden() } else { w.show() }
        });
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        WIN.set(None);
    }
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let done = with(|w| w.message(msg, wp, lp)).flatten();
    while let Some(job) = with(|w| w.jobs.pop_front()).flatten() {
        run_job(hwnd, job);
    }
    done.unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, wp, lp) })
}

fn run_job(hwnd: HWND, job: Job) {
    match job {
        Job::Elevate => {
            // The new process asks this window to close.
            let args = with(|w| w.app.cfg.arguments("--takeover")).unwrap_or_default();
            if !win::run_elevated(&args) {
                with(|w| {
                    w.app.say(
                        t!(
                            "Yönetici izni verilmedi; program olduğu gibi çalışmaya devam ediyor.",
                            "Administrator rights were not granted; the program keeps running as it is."
                        ),
                        true,
                    );
                    w.redraw();
                });
            }
        }
        Job::Open(target) => {
            win::shell_open(&target);
        }
        Job::Url(url) => {
            if !win::open_url(&url) {
                with(|w| {
                    w.app.say(t!("Tarayıcı açılamadı.", "Could not open the browser."), true);
                    w.redraw();
                });
            }
        }
        Job::Menu => tray_menu(hwnd),
        Job::Close => {
            unsafe { DestroyWindow(hwnd) };
        }
    }
}

impl Win {
    fn new(hwnd: HWND, cfg: Config) -> Win {
        let posted = Arc::new(AtomicBool::new(false));
        let (flag, target) = (posted.clone(), hwnd as isize);
        let app = App::new(cfg);
        let worker = Worker::start(app.board.is_gigabyte(), app.elevated, move || {
            // One message on its way is enough.
            if !flag.swap(true, Ordering::AcqRel) {
                unsafe { PostMessageW(target as HWND, MSG_STATE, 0, 0) };
            }
        });
        let mut w = Win {
            hwnd,
            app,
            worker,
            posted,
            net: Default::default(),
            start: Default::default(),
            service: Default::default(),
            disks: Default::default(),
            disks_at: 0,
            load: Default::default(),
            watch: None,
            jobs: VecDeque::new(),
            visible: false,
            fresh: false,
            applied: false,
            unsaved: false,
            pointer: Pointer::default(),
            timers: 0,
            lights_off: false,
            icons: Icons::load(hwnd),
            tip_at: 0,
            gcc_at: 0,
            game: None,
            balloon_page: Page::Home,
            msg_show: show_message(),
            msg_quit: quit_message(),
            msg_taskbar: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
        };
        w.game_mode();
        unsafe {
            // Windows would block these messages from Explorer and from a second start while
            // this one has administrator rights. The one for closing stays blocked on purpose.
            for m in [w.msg_show, w.msg_taskbar, MSG_TRAY] {
                ChangeWindowMessageFilterEx(hwnd, m, MSGFLT_ALLOW, null_mut());
            }
            SetTimer(hwnd, T_HOUR, 3_600_000, None);
        }
        w
    }

    // ------------------------------------------------------------ messages

    fn message(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if let Some(input) = self.pointer.read(self.hwnd, msg, wp, lp) {
            // Moving the mouse only counts where it changes something.
            let idle = msg == WM_MOUSEMOVE && !input.down && !self.app.needs_frame_for_move(input.x, input.y)
                || input.typed.is_some() && self.app.fans.naming.is_none();
            if !idle {
                self.event(input);
            }
            return Some(0);
        }
        match msg {
            WM_PAINT => self.paint(),
            WM_ERASEBKGND => return Some(1),
            WM_SIZE => {
                let visible = wp != SIZE_MINIMIZED as usize && unsafe { IsWindowVisible(self.hwnd) } != 0;
                if visible != self.visible {
                    if visible { self.shown() } else { self.hidden() }
                }
                self.redraw();
            }
            WM_GETMINMAXINFO => unsafe {
                let (x, y) = frame::outer_size(self.hwnd, 1000, 660);
                (*(lp as *mut MINMAXINFO)).ptMinTrackSize = POINT { x, y };
            },
            WM_DPICHANGED => unsafe {
                let r = *(lp as *const RECT);
                self.icons = Icons::load(self.hwnd);
                self.tray(NIM_MODIFY);
                let flags = SWP_NOZORDER | SWP_NOACTIVATE;
                SetWindowPos(self.hwnd, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, flags);
                self.redraw();
            },
            WM_TIMER => self.timer(wp),
            WM_SETTINGCHANGE | WM_THEMECHANGED => {
                let dark = win::dark_mode();
                if dark != self.app.windows_dark {
                    self.app.windows_dark = dark;
                    self.restyle();
                    self.redraw();
                }
                return None;
            }
            WM_POWERBROADCAST => {
                // The BIOS may have reset the chip while the computer slept.
                if wp == PBT_APMRESUMEAUTOMATIC as usize {
                    unsafe { SetTimer(self.hwnd, T_RESUME, 4000, None) };
                }
                return Some(1);
            }
            WM_QUERYENDSESSION => return Some(1),
            WM_ENDSESSION if wp != 0 => {
                self.worker.stop();
                let _ = self.app.cfg.save();
            }
            WM_CLOSE => {
                if self.app.cfg.close_to_tray {
                    self.hide();
                } else {
                    self.jobs.push_back(Job::Close);
                }
            }
            WM_DESTROY => {
                self.tray(NIM_DELETE);
                self.worker.stop();
                unsafe { PostQuitMessage(0) };
            }
            MSG_STATE => self.state_changed(),
            MSG_NET => self.net_done(),
            MSG_START => self.start_done(),
            MSG_SERVICE => self.service_done(wp != 0),
            MSG_DISKS => self.disks_done(),
            MSG_LOAD => self.load_done(),
            MSG_TRAY => self.tray_event((lp & 0xFFFF) as u32),
            m if m == self.msg_show => self.show(),
            m if m == self.msg_quit => self.jobs.push_back(Job::Close),
            m if m == self.msg_taskbar => self.tray(NIM_ADD),
            _ => return None,
        }
        Some(0)
    }

    /// Passes an event of the user on to the page.
    fn event(&mut self, input: Input) {
        if self.visible && self.ensure() {
            self.app.now = win::tick();
            self.app.frame(input);
            // The jobs may ask for another frame, so the flag is set before them.
            self.fresh = true;
            self.run_actions();
            if self.unsaved && !self.pointer.down {
                self.save();
            }
            self.sync_timers();
            unsafe { InvalidateRect(self.hwnd, null(), 0) };
        }
    }

    /// Something changed; the page is drawn at the next chance.
    fn redraw(&mut self) {
        self.fresh = false;
        if self.visible {
            unsafe { InvalidateRect(self.hwnd, null(), 0) };
        }
    }

    /// Keeps the surface as large as the window.
    fn ensure(&mut self) -> bool {
        let fit = frame::fit(self.hwnd, &mut self.app.canvas);
        if fit == Fit::New {
            self.fresh = false;
        }
        fit != Fit::Nothing
    }

    fn paint(&mut self) {
        unsafe {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(self.hwnd, &mut ps);
            if self.ensure() {
                if !self.fresh {
                    self.app.now = win::tick();
                    self.app.frame(self.pointer.still());
                    self.fresh = true;
                    self.run_actions();
                    self.sync_timers();
                }
                if let Some(c) = &self.app.canvas {
                    c.present(dc);
                }
            }
            EndPaint(self.hwnd, &ps);
        }
    }

    // ------------------------------------------------------------ visible or not

    fn show(&mut self) {
        unsafe {
            ShowWindow(self.hwnd, if IsIconic(self.hwnd) != 0 { SW_RESTORE } else { SW_SHOW });
            SetForegroundWindow(self.hwnd);
        }
        self.shown();
    }

    fn shown(&mut self) {
        if !self.visible {
            self.visible = true;
            self.worker.send(Cmd::Poll(1000));
            // Not in the first seconds, but once the window is there.
            if self.app.updates.report.is_none() && self.check_due() {
                unsafe { SetTimer(self.hwnd, T_CHECK, 2500, None) };
            }
        }
        self.redraw();
        self.sync_timers();
    }

    fn hide(&mut self) {
        unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        self.hidden();
        if !self.app.cfg.tray_hint {
            self.app.cfg.tray_hint = true;
            self.save();
            self.balloon(
                t!("GCC LITE tepside çalışıyor", "GCC LITE is running in the tray"),
                t!(
                    "Kapatmak için simgeye sağ tıklayıp Çıkış'ı seç.",
                    "Right-click the icon and choose Exit to close it."
                ),
            );
        }
    }

    /// While the window is hidden, the surface, the fonts and the measurements are let go.
    fn hidden(&mut self) {
        self.visible = false;
        self.fresh = false;
        self.pointer.down = false;
        self.app.canvas = None;
        self.app.wifi.close();
        self.app.memory.close();
        self.worker.send(Cmd::Poll(0));
        self.sync_timers();
        win::trim_memory();
    }

    fn restyle(&mut self) {
        let p = self.app.palette();
        frame::style(self.hwnd, p, p.side);
    }

    // ------------------------------------------------------------ timers

    fn set_timer(&mut self, id: usize, ms: u32, on: bool) {
        let bit = 1 << id;
        let was = self.timers & bit != 0;
        if on && !was {
            unsafe { SetTimer(self.hwnd, id, ms, None) };
            self.timers |= bit;
        } else if !on && was {
            unsafe { KillTimer(self.hwnd, id) };
            self.timers &= !bit;
        }
    }

    /// Only the timers that are needed right now run.
    fn sync_timers(&mut self) {
        let page = self.visible.then_some(self.app.page);
        let on = |p| page == Some(p);
        let (wifi_on, anim) = (on(Page::Wifi), on(Page::Lights) && self.app.lights.animated());
        let toast = self.visible && self.app.toast.is_some();
        let boost = self.visible && self.app.hw.boost.is_some();
        if !wifi_on && self.app.wifi.looked {
            self.app.wifi.close();
        }
        if wifi_on && self.timers & (1 << T_WIFI) == 0 {
            self.app.wifi.sample();
            self.redraw();
        }
        self.set_timer(T_WIFI, wifi::EVERY_MS, wifi_on);
        // These two pages show both in short.
        let brief = on(Page::Home) || on(Page::System);
        let memory_on = on(Page::Memory) || brief;
        if memory_on && self.timers & (1 << T_MEMORY) == 0 {
            self.app.memory.sample();
            self.redraw();
        }
        self.set_timer(T_MEMORY, memory::EVERY_MS, memory_on);
        let disks_on = on(Page::Disks) || brief;
        if disks_on && self.timers & (1 << T_DISKS) == 0 && self.disks_older_than(5000) {
            self.read_disks();
        }
        self.set_timer(T_DISKS, 5000, disks_on);
        self.watch_system(on(Page::System));
        self.set_timer(T_ANIM, 40, anim);
        self.set_timer(T_TOAST, 250, toast);
        self.set_timer(T_BOOST, 250, boost);
        if on(Page::Settings) && self.app.start.is_none() {
            self.app.start = Some(Installed::default());
            self.read_start(None);
        }
        if (on(Page::Fans) || on(Page::Settings)) && win::tick() - self.gcc_at > 3000 {
            self.gcc_at = win::tick();
            self.app.gcc = service::state();
        }
    }

    fn timer(&mut self, id: usize) {
        match id {
            T_WIFI => {
                self.app.wifi.sample();
                self.redraw();
            }
            T_MEMORY => {
                self.app.memory.sample();
                self.redraw();
            }
            // Elsewhere only the state counts, and that changes slowly.
            T_DISKS if self.app.page == Page::Disks || self.disks_older_than(30_000) => self.read_disks(),
            T_GAME => {
                self.game_mode();
            }
            T_ANIM => self.animate(),
            T_BOOST => self.redraw(),
            T_GAUGE => self.ease(),
            T_TOAST => {
                if self.app.toast.as_ref().is_some_and(|t| t.until <= win::tick()) {
                    self.redraw();
                }
            }
            T_LIGHT => {
                unsafe { KillTimer(self.hwnd, T_LIGHT) };
                self.timers &= !(1 << T_LIGHT);
                self.lights_off = false;
                self.send_lights(None);
                // Not written while a colour is dragged, but once at the end.
                if self.pointer.down { self.unsaved = true } else { self.save() }
            }
            T_HOUR => {
                if self.app.cfg.disk_watch && self.disks_older_than(DAY * 1000) {
                    self.read_disks();
                }
                if self.check_due() {
                    self.check_updates();
                }
            }
            T_CHECK => {
                unsafe { KillTimer(self.hwnd, T_CHECK) };
                if self.app.updates.report.is_none() {
                    self.check_updates();
                }
            }
            T_RESUME => {
                unsafe { KillTimer(self.hwnd, T_RESUME) };
                self.apply_saved();
            }
            _ => {}
        }
    }

    /// Preview of the lights: draws only the strip.
    fn animate(&mut self) {
        if !self.fresh || !self.visible {
            return self.redraw();
        }
        let area = self.app.lights.strip;
        if let Some(c) = &mut self.app.canvas {
            c.set_base(Some(area));
        }
        self.app.now = win::tick();
        self.app.frame(self.pointer.still());
        if let Some(c) = &mut self.app.canvas {
            c.set_base(None);
            let r = device_rect(area, c.scale);
            unsafe { InvalidateRect(self.hwnd, &r, 0) };
        }
        self.run_actions();
    }

    // ------------------------------------------------------------ jobs

    fn run_actions(&mut self) {
        for a in std::mem::take(&mut self.app.actions) {
            match a {
                Action::Hw(cmd) => self.worker.send(cmd),
                Action::Save => self.save(),
                Action::Lights => self.set_timer(T_LIGHT, 60, true),
                Action::Elevate => self.jobs.push_back(Job::Elevate),
                Action::OpenUrl(u) => self.jobs.push_back(Job::Url(u)),
                Action::OpenFolder => {
                    self.save();
                    let dir = self.app.cfg.dir().to_string_lossy().into_owned();
                    self.jobs.push_back(Job::Open(dir));
                }
                Action::GccService(on) => self.switch_service(on),
                Action::Open(what) => self.jobs.push_back(Job::Open(what)),
                Action::CheckUpdates => self.check_updates(),
                Action::GameMode => {
                    if !self.game_mode() && self.app.cfg.wifi_game {
                        let text = t!(
                            "WiFi kartı bunu şu an kabul etmedi; bağlanınca yeniden denenecek.",
                            "The WiFi adapter did not accept this now; it will be tried again once connected."
                        );
                        self.app.say(text, true);
                    }
                }
                Action::SetStart(s) => self.read_start(Some(s)),
                Action::Setup => {
                    if std::process::Command::new(win::exe_path()).arg("--setup").spawn().is_err() {
                        self.app.say(t!("Kurulum açılamadı.", "The setup could not be opened."), true);
                    }
                }
                Action::Restyle => {
                    self.restyle();
                    self.tray(NIM_MODIFY);
                    self.redraw();
                }
            }
        }
    }

    fn save(&mut self) {
        self.unsaved = false;
        if self.app.cfg.save().is_err() {
            self.app.say(t!("Ayar dosyası yazılamadı.", "The settings file could not be written."), true);
        }
    }

    fn state_changed(&mut self) {
        self.posted.store(false, Ordering::Release);
        let notice = {
            let mut s = self.worker.state();
            let n = s.notice.take();
            self.app.hw = s.clone();
            n
        };
        self.app.now = win::tick();
        self.app.fans.watch(&self.app.hw, self.app.now);
        if self.app.hw.status != Status::Opening && !self.applied {
            self.applied = true;
            if !self.app.layout.exact && self.app.hw.light_id.is_some() {
                self.app.layout = self.app.board.zones(self.app.hw.light_id);
                self.app.lights = lights::View::new(&self.app.cfg, self.app.layout.zones);
            }
            if background::remember(&mut self.app.cfg, &self.app.hw, &self.app.board.bios) {
                self.save();
            }
            self.apply_saved();
        }
        if let Some(n) = notice {
            self.app.announce(n);
        }
        if !self.visible {
            self.tray_tip();
        }
        self.redraw();
        self.sync_timers();
    }

    fn apply_saved(&mut self) {
        let saved = background::saved(&self.app.cfg, self.app.hw.labels, self.app.layout.zones);
        if saved.fans.iter().any(Option::is_some) || !saved.lights.is_empty() {
            self.worker.send(Cmd::Apply(Box::new(saved)));
        }
    }

    /// Sends the saved lights, or one effect for all, to every zone.
    fn send_lights(&mut self, effect: Option<Effect>) {
        let lights: Vec<(Zone, Light)> = self
            .app
            .layout
            .zones
            .iter()
            .filter_map(|z| {
                let saved = self.app.cfg.lights.get(&z.key()).copied();
                match effect {
                    Some(effect) => Some((*z, Light { effect, ..saved.unwrap_or_default() })),
                    None => saved.map(|l| (*z, l)),
                }
            })
            .collect();
        if !lights.is_empty() {
            self.worker.send(Cmd::Lights(lights));
        }
    }

    // ------------------------------------------------------------ updates

    fn check_due(&self) -> bool {
        let old = unix_now().saturating_sub(self.app.cfg.last_check) >= DAY;
        let unseen = self.visible && self.app.updates.report.is_none();
        self.app.cfg.check_updates && (old || unseen)
    }

    fn check_updates(&mut self) {
        if self.app.updates.running {
            return;
        }
        self.app.updates.running = true;
        let (slot, board, target) = (self.net.clone(), self.app.board.clone(), self.hwnd as isize);
        let spawned = std::thread::Builder::new().name("ag".into()).stack_size(512 * 1024).spawn(move || {
            let r = updates::check(&board);
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
            unsafe { PostMessageW(target as HWND, MSG_NET, 0, 0) };
        });
        if spawned.is_err() {
            self.app.updates.running = false;
        }
        self.redraw();
    }

    fn net_done(&mut self) {
        let Some(r) = self.net.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
        self.app.updates.running = false;
        // A failed check is repeated within the hour, a complete one the next day.
        if r.bios.is_ok() && r.drivers.is_ok() {
            self.app.cfg.last_check = unix_now();
        }
        let sign = r.signature();
        self.app.updates.report = Some(r);
        if !sign.is_empty() && sign != self.app.cfg.notified {
            // With the window open the number next to the page name is enough.
            if !self.visible {
                let (text, _) = self.app.updates.summary(self.app.palette());
                self.balloon(t!("Yeni sürüm var", "New version available"), &text);
                self.balloon_page = Page::Updates;
            }
            self.app.cfg.notified = sign;
        }
        self.save();
        self.redraw();
        // A connection brings tens of megabytes of system libraries into memory. It is
        // needed once a day, so they are given back right away.
        win::trim_memory();
    }

    // ------------------------------------------------------------ WiFi

    /// Turns the gaming mode on or off as set, and on again if it was lost: the
    /// adapter may appear late or connect to another network.
    fn game_mode(&mut self) -> bool {
        let on = self.app.cfg.wifi_game;
        self.set_timer(T_GAME, 60_000, on);
        if !on {
            self.game = None;
        } else if !self.game.as_ref().is_some_and(Wlan::has_low_latency) {
            self.game = Wlan::open().filter(Wlan::low_latency);
        }
        self.game.is_some()
    }

    // ------------------------------------------------------------ drives

    fn disks_older_than(&self, ms: u64) -> bool {
        self.disks_at == 0 || win::tick() - self.disks_at >= ms
    }

    fn read_disks(&mut self) {
        // A broken drive can take long to answer; it is never asked twice at once.
        if std::mem::replace(&mut self.app.disks.busy, true) {
            return;
        }
        let (slot, target) = (self.disks.clone(), self.hwnd as isize);
        let spawned = std::thread::Builder::new().name("drives".into()).stack_size(256 * 1024).spawn(move || {
            let list = disk::all();
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(list);
            unsafe { PostMessageW(target as HWND, MSG_DISKS, 0, 0) };
        });
        if spawned.is_err() {
            self.app.disks.busy = false;
        }
    }

    fn disks_done(&mut self) {
        let Some(list) = self.disks.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
        self.app.disks.busy = false;
        self.app.disks.list = Some(list);
        self.disks_at = win::tick();
        let sign = self.app.disks.signature();
        if sign != self.app.cfg.disk_alert {
            let worst = self.app.disks.worst().and_then(|(d, _)| Some((d, *d.health.as_ref()?.problems.first()?)));
            if let Some((d, problem)) = worst.filter(|_| !sign.is_empty() && !self.visible) {
                let title = format!("{}: {}", t!("Disk uyarısı", "Drive warning"), d.model);
                self.balloon(&title, &disks::problem_text(problem));
                self.balloon_page = Page::Disks;
            }
            self.app.cfg.disk_alert = sign;
            self.save();
        }
        self.redraw();
    }

    // ------------------------------------------------------------ system page

    /// Measures only while the page is open.
    fn watch_system(&mut self, on: bool) {
        if !on {
            if self.watch.take().is_some() {
                self.app.system.close();
                self.worker.send(Cmd::Modules(false));
            }
            return self.set_timer(T_GAUGE, 25, false);
        }
        let choice = self.app.system.choice(&self.app.disks);
        match &mut self.watch {
            Some((watch, was)) if *was != choice => {
                watch.choose(choice);
                *was = choice;
            }
            Some(_) => {}
            None => {
                let (slot, target) = (self.load.clone(), self.hwnd as isize);
                let watch = Watch::start(choice, move |load| {
                    *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(load);
                    unsafe { PostMessageW(target as HWND, MSG_LOAD, 0, 0) };
                });
                self.watch = watch.map(|w| (w, choice));
                self.worker.send(Cmd::Modules(true));
            }
        }
        self.set_timer(T_GAUGE, 25, self.app.system.moving(win::tick()));
    }

    /// The gauges on their way to a new value: only they are drawn again.
    fn ease(&mut self) {
        if !self.fresh || !self.visible || self.app.toast.is_some() {
            return self.redraw();
        }
        self.app.now = win::tick();
        let scale = self.app.canvas.as_ref().map_or(1.0, |c| c.scale);
        for area in self.app.ease() {
            let r = device_rect(area, scale);
            unsafe { InvalidateRect(self.hwnd, &r, 0) };
        }
        self.set_timer(T_GAUGE, 25, self.app.system.moving(self.app.now));
    }

    fn load_done(&mut self) {
        let Some(load) = self.load.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
        // The last one may arrive after the page was closed.
        if self.watch.is_some() {
            self.app.now = win::tick();
            self.app.measured(load);
            self.redraw();
            self.sync_timers();
        }
    }

    // ------------------------------------------------------------ GCC's fan service

    fn switch_service(&mut self, on: bool) {
        if std::mem::replace(&mut self.app.gcc_busy, true) {
            return;
        }
        let (slot, target) = (self.service.clone(), self.hwnd as isize);
        let spawned = std::thread::Builder::new().name("service".into()).stack_size(256 * 1024).spawn(move || {
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(service::switch(on));
            unsafe { PostMessageW(target as HWND, MSG_SERVICE, usize::from(on), 0) };
        });
        if spawned.is_err() {
            self.app.gcc_busy = false;
        }
        self.redraw();
    }

    fn service_done(&mut self, on: bool) {
        let Some(result) = self.service.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
        self.app.gcc_busy = false;
        self.app.gcc = service::state();
        if result.is_ok() {
            self.app.cfg.gcc_off = !on;
            self.save();
        }
        match (result, on) {
            (Ok(()), false) => {
                self.app.say(t!("GCC'nin fan hizmeti kapatıldı.", "GCC's fan service is off now."), false);
                // It may have written its own settings until a moment ago.
                self.apply_saved();
            }
            (Ok(()), true) => {
                self.app.say(t!("GCC'nin fan hizmeti yeniden açık.", "GCC's fan service is on again."), false)
            }
            (Err(e), _) => {
                let text = t!("GCC'nin fan hizmeti değiştirilemedi", "GCC's fan service could not be changed");
                self.app.say(format!("{text} ({e})."), true);
            }
        }
        self.redraw();
    }

    // ------------------------------------------------------------ start with Windows

    fn read_start(&mut self, set: Option<startup::Start>) {
        let (slot, target, cfg) = (self.start.clone(), self.hwnd as isize, self.app.cfg.clone());
        let _ = std::thread::Builder::new().name("gorev".into()).stack_size(256 * 1024).spawn(move || {
            let error = set.and_then(|s| startup::set(s, &cfg).err()).map(|e| e.to_string());
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some((startup::status(&cfg), error));
            unsafe { PostMessageW(target as HWND, MSG_START, 0, 0) };
        });
    }

    fn start_done(&mut self) {
        let Some((now, error)) = self.start.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
        self.app.start = Some(now);
        if let Some(e) = error {
            let text =
                format!("{} ({e})", t!("Başlangıç görevi değiştirilemedi.", "The startup task could not be changed."));
            self.app.say(text, true);
        }
        self.redraw();
        self.sync_timers();
    }

    // ------------------------------------------------------------ tray

    fn tray_data(&self) -> NOTIFYICONDATAW {
        let mut d: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        d.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        d.hWnd = self.hwnd;
        d.uID = 1;
        d
    }

    fn tray(&mut self, what: u32) {
        let mut d = self.tray_data();
        d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        d.uCallbackMessage = MSG_TRAY;
        d.hIcon = self.icons.small;
        copy(&mut d.szTip, NAME);
        unsafe {
            if Shell_NotifyIconW(what, &d) == 0 && what == NIM_ADD {
                // Right after signing in the taskbar may not be ready yet;
                // TaskbarCreated arrives when it is.
                return;
            }
            if what == NIM_ADD {
                d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                Shell_NotifyIconW(NIM_SETVERSION, &d);
            }
        }
    }

    fn tray_tip(&mut self) {
        let (Some(s), Some(l)) = (self.app.hw.sample, self.app.hw.labels) else { return };
        let mut text = String::from(NAME);
        if let (Some(t), Some(name)) = (s.temps[2], l.temps[2]) {
            text.push_str(&format!("\n{}: {t} °C", crate::lang::pick(name)));
        }
        if let Some((name, _)) = l.fans[0].filter(|_| s.rpm[0] > 0) {
            text.push_str(&format!("\n{}: {} {}", crate::lang::pick(name), s.rpm[0], t!("d/dk", "RPM")));
        }
        let mut d = self.tray_data();
        d.uFlags = NIF_TIP | NIF_SHOWTIP;
        copy(&mut d.szTip, &text);
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &d) };
    }

    fn balloon(&self, title: &str, text: &str) {
        let mut d = self.tray_data();
        d.uFlags = NIF_INFO;
        d.dwInfoFlags = NIIF_USER | NIIF_RESPECT_QUIET_TIME;
        copy(&mut d.szInfoTitle, title);
        copy(&mut d.szInfo, text);
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &d) };
    }

    fn tray_event(&mut self, event: u32) {
        const NIN_SELECT: u32 = WM_USER;
        const NIN_KEYSELECT: u32 = WM_USER + 1;
        const NIN_BALLOONUSERCLICK: u32 = WM_USER + 5;
        match event {
            NIN_SELECT | NIN_KEYSELECT => self.show(),
            WM_CONTEXTMENU => self.jobs.push_back(Job::Menu),
            NIN_BALLOONUSERCLICK => {
                self.app.go(self.balloon_page);
                self.show();
            }
            WM_MOUSEMOVE => {
                // The temperature in the tip is read only while the mouse is over the icon.
                let now = win::tick();
                if !self.visible && now - self.tip_at > 2000 {
                    self.tip_at = now;
                    self.worker.send(Cmd::Once);
                }
            }
            _ => {}
        }
    }
}

const M_OPEN: u32 = 1;
const M_LIGHTS: u32 = 2;
const M_CHECK: u32 = 3;
const M_EXIT: u32 = 4;
const M_PRESET: u32 = 10;
const M_PROFILE: u32 = 100;

fn tray_menu(hwnd: HWND) {
    let ask = |w: &mut Win| {
        let app = &w.app;
        // A check mark only while the fans really run with the saved settings
        let active = (!app.profile_open()).then_some(app.cfg.profile);
        let fans = (app.hw.status == Status::Ready).then(|| (app.cfg.profile_names(), active, app.preset_now()));
        (fans, !app.cfg.lights.is_empty(), w.lights_off)
    };
    let Some((fans, has_lights, off)) = with(ask) else { return };
    let choice = unsafe {
        let menu = CreatePopupMenu();
        let add = |m, id: u32, text: &str| {
            let text = wide(text);
            AppendMenuW(m, MF_STRING, id as usize, text.as_ptr());
        };
        add(menu, M_OPEN, t!("GCC LITE'ı aç", "Open GCC LITE"));
        SetMenuDefaultItem(menu, M_OPEN, 0);
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        if let Some((profiles, active, preset)) = fans {
            let sub = CreatePopupMenu();
            let check = |id: u32, on: bool| CheckMenuItem(sub, id, if on { MF_CHECKED } else { MF_UNCHECKED });
            for (i, name) in profiles.iter().enumerate() {
                // A single & would underline the next letter.
                add(sub, M_PROFILE + i as u32, &name.replace('&', "&&"));
                check(M_PROFILE + i as u32, active == Some(i));
            }
            AppendMenuW(sub, MF_SEPARATOR, 0, null());
            for (i, p) in Preset::ALL.into_iter().enumerate() {
                add(sub, M_PRESET + i as u32, preset_name(p));
                check(M_PRESET + i as u32, preset == Some(i));
            }
            let text = wide(t!("Fan profili", "Fan profile"));
            AppendMenuW(menu, MF_POPUP, sub as usize, text.as_ptr());
        }
        if has_lights {
            let text =
                if off { t!("Işıkları aç", "Turn lights on") } else { t!("Işıkları kapat", "Turn lights off") };
            add(menu, M_LIGHTS, text);
        }
        add(menu, M_CHECK, t!("Güncellemeleri denetle", "Check for updates"));
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        add(menu, M_EXIT, t!("Çıkış", "Exit"));
        let mut at = POINT { x: 0, y: 0 };
        GetCursorPos(&mut at);
        // The menu closes on a click elsewhere only if the window is in front.
        SetForegroundWindow(hwnd);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN;
        let r = TrackPopupMenu(menu, flags, at.x, at.y, 0, hwnd, null());
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        r as u32
    };
    with(|w| match choice {
        M_OPEN => w.show(),
        M_LIGHTS => {
            w.lights_off ^= true;
            let effect = w.lights_off.then_some(Effect::Off);
            w.send_lights(effect);
        }
        M_CHECK => {
            w.app.go(Page::Updates);
            w.show();
            w.check_updates();
        }
        M_EXIT => w.jobs.push_back(Job::Close),
        n if (M_PRESET..M_PRESET + 4).contains(&n) => {
            w.app.apply_preset(Preset::ALL[(n - M_PRESET) as usize]);
            w.run_actions();
        }
        n if n >= M_PROFILE => {
            w.app.switch_profile((n - M_PROFILE) as usize);
            w.run_actions();
            // Something is not saved: the fan page asks what to do with it.
            if w.app.profile_open() {
                w.show();
            }
        }
        _ => {}
    });
}

fn device_rect(r: Rect, s: f32) -> RECT {
    RECT {
        left: (r.x * s).floor() as i32,
        top: (r.y * s).floor() as i32,
        right: (r.right() * s).ceil() as i32,
        bottom: (r.bottom() * s).ceil() as i32,
    }
}

/// Copies text into a field of fixed length and cuts off what does not fit.
fn copy(to: &mut [u16], s: &str) {
    let mut n = 0;
    for c in s.chars() {
        let mut b = [0u16; 2];
        let u = c.encode_utf16(&mut b);
        if n + u.len() >= to.len() {
            break;
        }
        to[n..n + u.len()].copy_from_slice(u);
        n += u.len();
    }
    to[n] = 0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_tips_are_cut_on_a_character_boundary() {
        let mut b = [7u16; 5];
        copy(&mut b, "abc😀");
        assert_eq!(b[..4], ['a' as u16, 'b' as u16, 'c' as u16, 0]);
        copy(&mut b, "Işık");
        assert_eq!(win::from_wide(&b), "Işık");
    }
}
