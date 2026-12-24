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

use super::frame::{self, Fit, Icons, Number, Pointer};
use super::gfx::Rect;
use super::kit::Input;
use super::pages::check::{self, Facts};
use super::pages::wifi::Tab;
use super::pages::{disks, home::preset_name, lights, memory, wifi};
use super::{Action, App, BACKGROUND, Page};
use crate::NAME;
use crate::background;
use crate::config::{Config, REPAIRS_MAX, Tray};
use crate::disk::{self, Disk};
use crate::events;
use crate::hw::curve::Preset;
use crate::hw::rgb::{Effect, Light, Zone};
use crate::install;
use crate::lang::fill;
use crate::legal;
use crate::net::devices::{self, Search};
use crate::net::repair::{self, Keeper, Repair};
use crate::net::updates::{self, Report};
use crate::net::wlan::Wlan;
use crate::rivals;
use crate::service::{self, Service};
use crate::startup::{self, Installed};
use crate::system::{Load, Order, Watch};
use crate::t;
use crate::update;
use crate::win::{self, wide};
use crate::worker::{Cmd, PROCESSOR, Status, Worker};

pub const CLASS: *const u16 = w!("GccLite.Window");

const MSG_STATE: u32 = WM_APP + 1;
const MSG_TRAY: u32 = WM_APP + 2;
const MSG_NET: u32 = WM_APP + 3;
const MSG_START: u32 = WM_APP + 4;
const MSG_SERVICE: u32 = WM_APP + 5;
const MSG_DISKS: u32 = WM_APP + 6;
const MSG_LOAD: u32 = WM_APP + 7;
const MSG_CHECK: u32 = WM_APP + 8;
const MSG_GCC: u32 = WM_APP + 9;
const MSG_REPAIR: u32 = WM_APP + 10;
const MSG_DEVICES: u32 = WM_APP + 11;
const MSG_UPDATED: u32 = WM_APP + 12;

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
const T_LOOK: usize = 13;
const T_LOOK_CLOSED: usize = 14;
const T_DEVICES: usize = 15;
const T_SETTLE: usize = 16;
const T_SPEED: usize = 17;
/// Time between two looks for new devices, ms
const DEVICES_MS: u32 = 300_000;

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
    License,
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
    facts: Shared<Facts>,
    looking: bool,
    /// How closing GCC ended: 0, an error, or `None` if it was declined
    gcc: Shared<Option<u32>>,
    /// The same for the update of this program
    updated: Shared<Option<u32>>,
    /// Connects again when the WiFi is stuck
    keeper: Option<Keeper>,
    /// How the reconnection the user asked for ended
    mended: Shared<Option<Repair>>,
    devices: Option<Search>,
    /// Said once that GCC is open too
    warned: bool,
    disks: Shared<Vec<Disk>>,
    /// When the drives were last read
    disks_at: u64,
    load: Shared<Load>,
    /// Runs while the system page is open, with what it was asked for
    watch: Option<(Watch, Order)>,
    /// The worker reads the memory modules
    modules: bool,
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
    /// The icon is next to the clock
    in_tray: bool,
    /// The temperature it shows, if it is meant to
    number: Option<Number>,
    /// How often the worker was asked to measure, ms
    polled: u64,
    tip_at: u64,
    gcc_at: u64,
    service_busy: bool,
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
        let mut cfg = cfg;
        if cfg.crash_seen == 0 {
            // What happened before the first start is not the business of this program.
            cfg.crash_seen = events::now();
            let _ = cfg.save();
        }
        let state = Win::new(hwnd, cfg);
        WIN.set(Some(state));
        with(|w| {
            w.tray(NIM_ADD);
            w.restyle();
            w.poll();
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
        Job::License => {
            legal::show();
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
        let mut app = App::new(cfg);
        app.updates.installed = install::is_this();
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
            facts: Default::default(),
            looking: false,
            gcc: Default::default(),
            updated: Default::default(),
            keeper: None,
            mended: Default::default(),
            devices: None,
            warned: false,
            disks: Default::default(),
            disks_at: 0,
            load: Default::default(),
            watch: None,
            modules: false,
            jobs: VecDeque::new(),
            visible: false,
            fresh: false,
            applied: false,
            unsaved: false,
            pointer: Pointer::default(),
            timers: 0,
            lights_off: false,
            icons: Icons::load(hwnd),
            in_tray: false,
            number: None,
            polled: 0,
            tip_at: 0,
            gcc_at: 0,
            service_busy: false,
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
            } else if msg == WM_MOUSEMOVE
                && let Some(area) = self.app.follows_mouse(input.x, input.y)
            {
                self.draw_part(area, input);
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
                self.number = None;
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
                self.tray_number();
                return None;
            }
            WM_POWERBROADCAST => {
                if wp == PBT_APMSUSPEND as usize {
                    self.worker.send(Cmd::Rest);
                }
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
            MSG_SERVICE => self.service_done(),
            MSG_DISKS => self.disks_done(),
            MSG_CHECK => self.looked(),
            MSG_GCC => self.gcc_closed(),
            MSG_UPDATED => self.update_ended(),
            MSG_REPAIR => self.repaired(),
            MSG_DEVICES => self.devices_found(),
            MSG_LOAD => self.load_done(),
            MSG_TRAY => self.tray_event((lp & 0xFFFF) as u32),
            m if m == self.msg_show => self.show(),
            m if m == self.msg_quit => self.jobs.push_back(Job::Close),
            m if m == self.msg_taskbar => {
                // A new taskbar knows nothing of the old icons.
                self.in_tray = false;
                self.tray(NIM_ADD);
            }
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
            self.poll();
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
        self.app.commit();
        self.run_actions();
        self.app.wifi.close();
        self.app.memory.close();
        self.poll();
        self.sync_timers();
        win::trim_memory();
    }

    /// Measures while the window is open. Without it only a number in the tray or
    /// lights that follow the temperature need that, and less often.
    fn poll(&mut self) {
        let cfg = &self.app.cfg;
        let warm = cfg.tray == Tray::Heat || cfg.lights.values().any(|l| l.effect == Effect::Heat);
        let ms = match (self.visible, warm || cfg.history) {
            (true, _) => u64::from(cfg.refresh.min(1000)),
            (false, true) => {
                if warm {
                    2500
                } else {
                    u64::from(BACKGROUND)
                }
            }
            _ => 0,
        };
        if std::mem::replace(&mut self.polled, ms) != ms {
            self.worker.send(Cmd::Poll(ms));
        }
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
        let wifi_on = on(Page::Wifi);
        let anim = on(Page::Lights) && self.app.lights_move() || self.radar_on();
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
        if on(Page::Processor) != self.app.processor.open {
            if on(Page::Processor) {
                self.app.processor.sample();
                self.redraw();
            } else {
                self.app.processor.close();
            }
        }
        let disks_on = on(Page::Disks) || brief;
        if disks_on && self.timers & (1 << T_DISKS) == 0 && self.disks_older_than(5000) {
            self.read_disks();
        }
        self.set_timer(T_DISKS, 5000, disks_on);
        self.watch_system();
        if self.visible && self.app.check.facts.is_none() {
            self.look();
        }
        // One of the two, because they run at a different pace.
        self.set_timer(T_LOOK, check::EVERY_MS, self.visible);
        self.set_timer(T_LOOK_CLOSED, check::CLOSED_MS, !self.visible);
        self.watch_network();
        self.set_timer(T_ANIM, 40, anim);
        self.set_timer(T_SPEED, 30, self.speed_moves());
        self.set_timer(T_TOAST, 250, toast);
        self.set_timer(T_BOOST, 250, boost);
        if on(Page::Settings) && self.app.start.is_none() {
            self.app.start = Some(Installed::default());
            self.read_start(None);
        }
        self.quiet_gcc();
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
            T_LOOK | T_LOOK_CLOSED => self.look(),
            T_DEVICES => self.find_devices(),
            T_SETTLE => {
                self.set_timer(T_SETTLE, 0, false);
                self.app.commit();
                self.run_actions();
                self.redraw();
            }
            T_ANIM => self.animate(),
            T_SPEED => self.animate_speed(),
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
                self.poll();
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
        let area = if self.radar_on() { self.app.wifi.radar } else { self.app.lights.strip };
        self.draw_part(area, self.pointer.still());
    }

    fn speed_moves(&self) -> bool {
        self.visible && self.app.page == Page::Wifi && self.app.wifi.tab == Tab::Speed && self.app.wifi.speed.moving()
    }

    fn animate_speed(&mut self) {
        let stage = self.app.wifi.speed.stage();
        if !self.speed_moves() {
            return self.sync_timers();
        }
        if !self.fresh {
            return self.redraw();
        }
        self.draw_part(self.app.wifi.speed.area, self.pointer.still());
        // The note above belongs to what is measured.
        if self.app.wifi.speed.stage() != stage {
            self.redraw();
        }
    }

    fn radar_on(&self) -> bool {
        self.visible && self.app.page == Page::Wifi && self.app.wifi.tab == Tab::Radar && self.app.wifi.radar.w > 0.0
    }

    /// Draws a frame, but only one part of it.
    fn draw_part(&mut self, area: Rect, input: Input) {
        if let Some(c) = &mut self.app.canvas {
            c.set_base(Some(area));
        }
        self.app.now = win::tick();
        self.app.frame(input);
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
                Action::Save => {
                    self.save();
                    // How often to measure may be different now.
                    self.sync_timers();
                }
                Action::Lights => self.set_timer(T_LIGHT, 60, true),
                Action::Elevate => self.jobs.push_back(Job::Elevate),
                Action::OpenUrl(u) => self.jobs.push_back(Job::Url(u)),
                Action::OpenFolder => {
                    self.save();
                    let dir = self.app.cfg.dir().to_string_lossy().into_owned();
                    self.jobs.push_back(Job::Open(dir));
                }
                Action::Open(what) => self.jobs.push_back(Job::Open(what)),
                Action::CheckUpdates => self.check_updates(),
                Action::CloseGcc => self.close_gcc(),
                Action::Update => self.update(),
                Action::License => self.jobs.push_back(Job::License),
                Action::Settle => self.set_timer(T_SETTLE, 500, true),
                Action::Reconnect => self.reconnect(),
                Action::SpeedTest => {
                    self.app.wifi.speed.start();
                    self.redraw();
                }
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
                Action::Tray => {
                    self.number = None;
                    self.tray(if self.app.cfg.tray == Tray::Hidden { NIM_DELETE } else { NIM_ADD });
                    self.poll();
                    self.tray_number();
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
        self.app.check.watch(&self.app.hw);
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
            // Older versions kept changes that were in no profile.
            self.app.commit();
            // Chosen during setup
            if self.app.cfg.stock && !self.app.hw.channels.is_empty() {
                self.app.cfg.stock = false;
                self.app.apply_preset(Preset::Stock);
            }
            self.app.toast = None;
            self.run_actions();
        }
        if let Some(n) = notice {
            self.app.announce(n);
        }
        if !self.visible {
            self.tray_tip();
        }
        self.tray_number();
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

    /// Another process installs the new version. It asks this window to close, so
    /// that only a failure is ever seen here.
    fn update(&mut self) {
        if std::mem::replace(&mut self.app.updates.busy, true) {
            return;
        }
        let (slot, target, args) = (self.updated.clone(), self.hwnd as isize, self.app.cfg.arguments("--update"));
        let spawned = std::thread::Builder::new().name("update".into()).stack_size(256 * 1024).spawn(move || {
            let code = win::run_elevated_and_wait(&args, target as HWND);
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(code);
            unsafe { PostMessageW(target as HWND, MSG_UPDATED, 0, 0) };
        });
        self.app.updates.busy = spawned.is_ok();
        self.redraw();
    }

    fn update_ended(&mut self) {
        self.app.updates.busy = false;
        let result = self.updated.lock().unwrap_or_else(|e| e.into_inner()).take();
        match result {
            // There was nothing newer after all.
            Some(Some(0)) => self.check_updates(),
            Some(None) => self.app.say(
                t!(
                    "Yönetici izni verilmedi, hiçbir şey değişmedi.",
                    "Administrator rights were not granted; nothing was changed."
                ),
                true,
            ),
            Some(Some(code)) => {
                let what = t!("Güncelleme kurulamadı.", "The update could not be installed.");
                self.app.say(format!("{what} {}", update::reason(code).unwrap_or_default()), true);
            }
            None => {}
        }
        self.redraw();
    }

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
    /// Measures while the window is open, and slowly in the background if chosen, so
    /// that the graphs of the past have no gaps.
    fn watch_system(&mut self) {
        let page = self.visible && self.app.page == Page::System;
        if std::mem::replace(&mut self.modules, self.visible) != self.visible {
            self.worker.send(Cmd::Modules(self.visible));
        }
        self.set_timer(T_GAUGE, 25, page && self.app.system.moving(win::tick()));
        self.app.shown = self.visible;
        if !self.visible && !self.app.cfg.history {
            if self.watch.take().is_some() {
                self.app.system.close();
            }
            return;
        }
        let order = Order { choice: self.app.system.choice(&self.app.disks), every: self.app.pace() };
        match &mut self.watch {
            Some((watch, was)) if *was != order => {
                watch.change(order);
                *was = order;
            }
            Some(_) => {}
            None => {
                let (slot, target) = (self.load.clone(), self.hwnd as isize);
                let watch = Watch::start(order, move |load| {
                    *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(load);
                    unsafe { PostMessageW(target as HWND, MSG_LOAD, 0, 0) };
                });
                self.watch = watch.map(|w| (w, order));
            }
        }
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
            if self.visible && self.app.page == Page::Processor {
                self.app.processor.sample();
            }
            if self.visible && matches!(self.app.page, Page::System | Page::Processor) {
                self.redraw();
            }
            self.sync_timers();
        }
    }

    // ------------------------------------------------------------ GCC's fan service

    /// Two programs must not write to the same fans: when this one has set them, the
    /// fan service of GCC is switched off. Removing this program brings it back.
    fn quiet_gcc(&mut self) {
        let own = self.app.elevated && self.app.cfg.fans.iter().any(|f| f.cfg.is_some());
        if !own || self.service_busy || self.gcc_at != 0 && win::tick() - self.gcc_at < 60_000 {
            return;
        }
        self.gcc_at = win::tick();
        if service::state() != Service::Running {
            return;
        }
        self.service_busy = true;
        let (slot, target) = (self.service.clone(), self.hwnd as isize);
        let spawned = std::thread::Builder::new().name("service".into()).stack_size(256 * 1024).spawn(move || {
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(service::switch(false));
            unsafe { PostMessageW(target as HWND, MSG_SERVICE, 0, 0) };
        });
        self.service_busy = spawned.is_ok();
    }

    fn service_done(&mut self) {
        let Some(result) = self.service.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
        // After an error it stays busy, so that nothing is tried again and again.
        self.service_busy = result.is_err();
        if result.is_ok() {
            self.app.cfg.gcc_off = true;
            self.save();
            // It may have written its own settings until a moment ago.
            self.apply_saved();
        }
    }

    // ------------------------------------------------------------ network

    /// Starts and ends what watches the network in the background.
    fn watch_network(&mut self) {
        if !self.app.cfg.wifi_repair {
            self.keeper = None;
        } else if self.keeper.is_none() {
            let target = self.hwnd as isize;
            self.keeper = Keeper::start(move || unsafe {
                PostMessageW(target as HWND, MSG_REPAIR, 0, 0);
            });
        }
        let on = self.app.cfg.device_alert;
        if on && self.timers & (1 << T_DEVICES) == 0 {
            self.find_devices();
        }
        self.set_timer(T_DEVICES, DEVICES_MS, on);
        if !on {
            self.devices = None;
        }
    }

    fn reconnect(&mut self) {
        if std::mem::replace(&mut self.app.reconnecting, true) {
            return;
        }
        let (slot, target) = (self.mended.clone(), self.hwnd as isize);
        let spawned = std::thread::Builder::new().name("wifi".into()).stack_size(256 * 1024).spawn(move || {
            let r = repair::again(&AtomicBool::new(false));
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
            unsafe { PostMessageW(target as HWND, MSG_REPAIR, 0, 0) };
        });
        self.app.reconnecting = spawned.is_ok();
    }

    fn repaired(&mut self) {
        let mut done = self.keeper.as_ref().map(Keeper::take).unwrap_or_default();
        let asked = self.mended.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(r) = asked {
            self.app.reconnecting = false;
            match r.and_then(|r| r.back) {
                Some(s) => {
                    let text = t!("Bağlantı yenilendi, {0} saniye sürdü.", "Connected again after {0} seconds.");
                    self.app.say(fill(text, &[&s]), false);
                }
                None => self.app.say(
                    t!(
                        "WiFi yenilenemedi ya da internet gelmedi.",
                        "The WiFi could not be renewed, or there is no internet."
                    ),
                    true,
                ),
            }
            done.extend(r);
        }
        let all = &mut self.app.cfg.repairs;
        all.extend(done);
        all.drain(..all.len().saturating_sub(REPAIRS_MAX));
        self.save();
        self.redraw();
        self.sync_timers();
    }

    fn find_devices(&mut self) {
        let target = self.hwnd as isize;
        self.devices = Some(Search::start(move || unsafe {
            PostMessageW(target as HWND, MSG_DEVICES, 0, 0);
        }));
    }

    fn devices_found(&mut self) {
        let Some(list) = self.devices.take().and_then(|s| s.found().list) else { return };
        let new = devices::news(&mut self.app.cfg.devices, &list);
        self.save();
        let Some(first) = new.first() else { return };
        let who = wifi::device_title(first);
        let text = if new.len() > 1 {
            fill(t!("{0} ve {1} cihaz daha", "{0} and {1} more"), &[&who, &(new.len() - 1)])
        } else {
            who
        };
        self.balloon(t!("Ağına yeni bir cihaz bağlandı", "A new device joined your network"), &text);
        self.balloon_page = Page::Wifi;
        self.app.wifi.tab = Tab::Devices;
    }

    /// Looks for other programs that set the lights and fans.
    fn look(&mut self) {
        if std::mem::replace(&mut self.looking, true) {
            return;
        }
        let (slot, target) = (self.facts.clone(), self.hwnd as isize);
        let spawned = std::thread::Builder::new().name("check".into()).stack_size(256 * 1024).spawn(move || {
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(Facts::read());
            unsafe { PostMessageW(target as HWND, MSG_CHECK, 0, 0) };
        });
        self.looking = spawned.is_ok();
    }

    fn looked(&mut self) {
        self.looking = false;
        let Some(facts) = self.facts.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
        let used = !self.app.cfg.lights.is_empty() || self.app.cfg.fans.iter().any(|f| f.cfg.is_some());
        if facts.rivals.gcc && used && !self.visible && !std::mem::replace(&mut self.warned, true) {
            self.balloon(
                t!("GIGABYTE Control Center arkada açık", "GIGABYTE Control Center is open in the background"),
                t!(
                    "Işıkları ve fanları o da ayarlıyor, karışabilirler. Kapatmak için buraya tıkla.",
                    "It sets the lights and fans too, so they can get mixed up. Click here to close it."
                ),
            );
            self.balloon_page = Page::Check;
        }
        self.app.check.facts = Some(facts);
        if self.visible {
            self.redraw();
        }
    }

    fn close_gcc(&mut self) {
        if std::mem::replace(&mut self.app.check.busy, true) {
            return;
        }
        let (slot, target, elevated) = (self.gcc.clone(), self.hwnd as isize, self.app.elevated);
        let spawned = std::thread::Builder::new().name("gcc".into()).stack_size(256 * 1024).spawn(move || {
            let code = if elevated {
                Some(rivals::close_gcc().map_or_else(|e| e.raw_os_error().unwrap_or(1) as u32, |_| 0))
            } else {
                win::run_elevated_and_wait("--close-gcc", target as HWND)
            };
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(code);
            unsafe { PostMessageW(target as HWND, MSG_GCC, 0, 0) };
        });
        self.app.check.busy = spawned.is_ok();
    }

    fn gcc_closed(&mut self) {
        self.app.check.busy = false;
        let code = self.gcc.lock().unwrap_or_else(|e| e.into_inner()).take().flatten();
        match code {
            Some(0) => {
                self.app.cfg.gcc_start_off = true;
                self.save();
                self.app.say(
                    t!(
                        "GIGABYTE Control Center kapandı, artık Windows ile başlamayacak.",
                        "GIGABYTE Control Center is closed and no longer starts with Windows."
                    ),
                    false,
                );
                if let Some(f) = &mut self.app.check.facts {
                    f.rivals.gcc = false;
                }
                // It was the last to write.
                self.send_lights(None);
            }
            Some(code) => {
                self.app.say(format!("{} {code}.", t!("Windows hata verdi: kod", "Windows returned error code")), true)
            }
            // Declined
            None => {}
        }
        self.look();
        self.redraw();
        self.sync_timers();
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

    /// Adds, changes or removes the icon next to the clock.
    fn tray(&mut self, what: u32) {
        let what = match (what, self.in_tray) {
            (NIM_ADD, _) if self.app.cfg.tray == Tray::Hidden => return,
            (NIM_ADD, true) => NIM_MODIFY,
            (NIM_ADD, false) | (_, true) => what,
            _ => return,
        };
        let mut d = self.tray_data();
        d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        d.uCallbackMessage = MSG_TRAY;
        d.hIcon = self.number.as_ref().map_or(self.icons.small, |n| n.icon);
        copy(&mut d.szTip, NAME);
        unsafe {
            if Shell_NotifyIconW(what, &d) == 0 && what == NIM_ADD {
                // Right after signing in the taskbar may not be ready yet;
                // TaskbarCreated arrives when it is.
                return;
            }
            self.in_tray = what != NIM_DELETE;
            if what == NIM_ADD {
                d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                Shell_NotifyIconW(NIM_SETVERSION, &d);
            }
        }
    }

    /// Shows the temperature of the processor instead of the logo, if chosen.
    fn tray_number(&mut self) {
        let t = self.app.hw.sample.and_then(|s| s.temps[PROCESSOR]).filter(|_| self.app.cfg.tray == Tray::Heat);
        let Some(t) = t else { return };
        let color = match (t, win::dark_taskbar()) {
            (85.., true) => 0xFF_6B63,
            (70.., true) => 0xF5_B94A,
            (_, true) => 0xFF_FFFF,
            (85.., _) => 0xC4_2B1C,
            (70.., _) => 0x9A_5B00,
            _ => 0x10_1418,
        };
        if self.number.as_ref().is_some_and(|n| (n.value, n.color) == (t, color)) {
            return;
        }
        // The old one may only go when it is no longer shown.
        let old = std::mem::replace(&mut self.number, Number::draw(self.hwnd, t, color));
        self.tray(NIM_MODIFY);
        drop(old);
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
        let active = Some(app.cfg.profile);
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
            w.app.use_profile((n - M_PROFILE) as usize);
            w.run_actions();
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
