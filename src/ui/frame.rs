//! What the two windows of the program have in common.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateBitmap, DeleteObject, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_BACK, VK_CONTROL,
    VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_MENU, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB,
    VK_UP, VK_Z,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::gfx::{Align, Canvas, Font, rect};
use super::kit::{Input, Key};
use super::theme::Palette;
use crate::dll::dwmapi::DwmSetWindowAttribute;

/// Outside of every window
const AWAY: (f32, f32) = (-1.0, -1.0);

/// Mouse and keyboard of a window, turned into input for the pages.
pub struct Pointer {
    at: (f32, f32),
    pub down: bool,
    tracking: bool,
}

impl Default for Pointer {
    fn default() -> Self {
        Pointer { at: AWAY, down: false, tracking: false }
    }
}

impl Pointer {
    /// The position of the mouse, with nothing pressed.
    pub fn still(&self) -> Input {
        Input { x: self.at.0, y: self.at.1, down: self.down, ..Input::default() }
    }

    /// `None` for messages that are not input.
    pub fn read(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<Input> {
        let mut input = Input::default();
        match msg {
            WM_MOUSEMOVE => {
                self.move_to(hwnd, lp);
                if !self.tracking {
                    self.tracking = true;
                    let mut t = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe { TrackMouseEvent(&mut t) };
                }
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                if !self.down {
                    self.at = AWAY;
                }
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                self.move_to(hwnd, lp);
                self.down = true;
                input.pressed = true;
                unsafe { SetCapture(hwnd) };
            }
            WM_LBUTTONUP if self.down => {
                self.move_to(hwnd, lp);
                self.down = false;
                input.released = true;
                unsafe { ReleaseCapture() };
            }
            WM_CAPTURECHANGED if self.down => {
                // Another window took the mouse: dragging ends, but this is no click.
                self.down = false;
                self.at = AWAY;
                input.released = true;
            }
            WM_MOUSEWHEEL => input.wheel = (wp >> 16) as i16 as f32 / WHEEL_DELTA as f32,
            WM_KEYDOWN => {
                let held = |key: u16| unsafe { GetKeyState(key.into()) } < 0;
                let shift = held(VK_SHIFT);
                input.key = Some(match wp as u16 {
                    VK_TAB if shift => Key::BackTab,
                    VK_TAB => Key::Tab,
                    VK_RETURN => Key::Enter,
                    VK_SPACE => Key::Space,
                    VK_LEFT => Key::Left,
                    VK_RIGHT => Key::Right,
                    VK_UP => Key::Up,
                    VK_DOWN => Key::Down,
                    VK_ESCAPE => Key::Escape,
                    VK_HOME => Key::Home,
                    VK_END => Key::End,
                    VK_BACK => Key::Back,
                    VK_DELETE => Key::Delete,
                    VK_Z if held(VK_CONTROL) && !held(VK_MENU) => Key::Undo,
                    _ => return None,
                });
            }
            WM_CHAR => input.typed = Some(char::from_u32(wp as u32).filter(|c| !c.is_control())?),
            _ => return None,
        }
        Some(Input { x: self.at.0, y: self.at.1, down: self.down, ..input })
    }

    fn move_to(&mut self, hwnd: HWND, lp: LPARAM) {
        let s = scale(hwnd);
        self.at = ((lp & 0xFFFF) as i16 as f32 / s, (lp >> 16 & 0xFFFF) as i16 as f32 / s);
    }
}

/// 1.0 at 100 %
pub fn scale(hwnd: HWND) -> f32 {
    unsafe { GetDpiForWindow(hwnd) }.max(96) as f32 / 96.0
}

/// Size of a window whose inside is `w` × `h` at 100 %.
pub fn outer_size(hwnd: HWND, w: i32, h: i32) -> (i32, i32) {
    let scaled = |v: i32| (v as f32 * scale(hwnd)).round() as i32;
    let mut r = RECT { left: 0, top: 0, right: scaled(w), bottom: scaled(h) };
    unsafe {
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        AdjustWindowRectExForDpi(&mut r, style, 0, 0, GetDpiForWindow(hwnd));
    }
    (r.right - r.left, r.bottom - r.top)
}

/// Puts a window into the middle of its screen, at the scale of that screen.
pub fn center(hwnd: HWND, w: i32, h: i32) {
    unsafe {
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info);
        let area = info.rcWork;
        let (w, h) = outer_size(hwnd, w, h);
        let (w, h) = (w.min(area.right - area.left), h.min(area.bottom - area.top));
        let x = area.left + (area.right - area.left - w) / 2;
        let y = area.top + (area.bottom - area.top - h) / 2;
        SetWindowPos(hwnd, null_mut(), x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

/// Colours of the title bar.
pub fn style(hwnd: HWND, p: &Palette, bar: u32) {
    let bgr = |c: u32| c >> 16 & 0xFF | c & 0xFF00 | (c & 0xFF) << 16;
    // 20 dark frame, 35 colour of the bar, 36 colour of its text. Windows 10
    // ignores what it does not know.
    for (attribute, value) in [(20u32, u32::from(p.dark)), (35, bgr(bar)), (36, bgr(p.text))] {
        unsafe { DwmSetWindowAttribute(hwnd, attribute, (&raw const value).cast(), 4) };
    }
}

/// Makes the canvas fit the window. `false` while the window has no area.
pub fn fit(hwnd: HWND, canvas: &mut Option<Canvas>) -> Fit {
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe { GetClientRect(hwnd, &mut r) };
    let scale = scale(hwnd);
    if r.right <= 0 || r.bottom <= 0 {
        return Fit::Nothing;
    }
    if canvas.as_ref().is_some_and(|c| c.width == r.right && c.height == r.bottom && c.scale == scale) {
        return Fit::Same;
    }
    *canvas = Canvas::new(r.right, r.bottom, scale);
    if canvas.is_some() { Fit::New } else { Fit::Nothing }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fit {
    Nothing,
    Same,
    /// Empty, it has to be drawn again
    New,
}

/// The program's icon in the sizes for the window and the tray.
pub struct Icons {
    pub large: HICON,
    pub small: HICON,
}

impl Icons {
    pub fn load(hwnd: HWND) -> Icons {
        unsafe {
            let instance = GetModuleHandleW(null());
            let dpi = GetDpiForWindow(hwnd);
            let load = |metric| {
                let n = GetSystemMetricsForDpi(metric, dpi);
                LoadImageW(instance, std::ptr::without_provenance(1), IMAGE_ICON, n, n, LR_DEFAULTCOLOR) as HICON
            };
            let icons = Icons { large: load(SM_CXICON), small: load(SM_CXSMICON) };
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, icons.large as isize);
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, icons.small as isize);
            icons
        }
    }
}

impl Drop for Icons {
    fn drop(&mut self) {
        for i in [self.large, self.small] {
            if !i.is_null() {
                unsafe { DestroyIcon(i) };
            }
        }
    }
}

/// A number as an icon for the tray.
pub struct Number {
    pub value: i16,
    pub color: u32,
    pub icon: HICON,
}

impl Number {
    pub fn draw(hwnd: HWND, value: i16, color: u32) -> Option<Number> {
        let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForWindow(hwnd)) }.clamp(16, 64);
        let mut pixels = digits(&value.to_string(), size)?;
        for p in &mut pixels {
            // White on black tells how much of a pixel is covered.
            *p = (*p >> 8 & 0xFF) << 24 | color;
        }
        // Without a mask the pixels decide what can be seen through.
        let none = vec![0u8; (size * size) as usize];
        unsafe {
            let mask = CreateBitmap(size, size, 1, 1, none.as_ptr().cast());
            let image = CreateBitmap(size, size, 1, 32, pixels.as_ptr().cast());
            let info = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: image };
            let icon = CreateIconIndirect(&info);
            DeleteObject(mask);
            DeleteObject(image);
            (!icon.is_null()).then_some(Number { value, color, icon })
        }
    }
}

impl Drop for Number {
    fn drop(&mut self) {
        unsafe { DestroyIcon(self.icon) };
    }
}

/// The text in white, as large as it fits into a square.
fn digits(text: &str, size: i32) -> Option<Vec<u32>> {
    let side = size as f32;
    let wide = Canvas::new(size, size, 1.0)?.measure(text, Font::Title);
    let mut c = Canvas::new(size, size, (side / wide).min(side / 14.0))?;
    c.clear(0);
    let (w, h) = (side / c.scale, side / c.scale);
    // A little wider than the icon, or the last digit would become three dots.
    c.text(rect(-8.0, 0.0, w + 16.0, h), text, Font::Title, 0xFF_FFFF, Align::Center);
    Some(c.pixels().to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_fill_the_icon() {
        for size in [16, 20, 24, 32, 48] {
            for text in ["7", "47", "88", "100"] {
                let p = digits(text, size).unwrap();
                let n = size as usize;
                let lit = |x: usize, y: usize| p[y * n + x] >> 8 & 0xFF > 90;
                let columns = (0..n).filter(|&x| (0..n).any(|y| lit(x, y))).count();
                let rows = (0..n).filter(|&y| (0..n).any(|x| lit(x, y))).count();
                assert!(rows * 100 >= n * if text.len() == 3 { 35 } else { 52 }, "{text} at {size}: {rows} rows");
                assert!(text.len() == 1 || columns * 100 >= n * 75, "{text} at {size}: {columns} columns");
            }
        }
    }
}
