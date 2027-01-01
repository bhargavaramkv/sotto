//! Where the floating window goes.

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromWindow};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, HWND_TOPMOST, SWP_NOACTIVATE, SetWindowPos};

/// Space between the overlay and the bottom of the work area, in logical pixels.
const MARGIN: f64 = 20.0;

/// Move the window to the bottom centre of the monitor the user is working on, without activating it. Size in logical
/// pixels.
pub fn place(hwnd: isize, width: f64, height: f64) {
    // SAFETY: queries fill in structures of the declared size; positioning is valid for any window of this process.
    unsafe {
        let monitor = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return;
        }
        let (mut dpi, mut dpi_y) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
        let px = |v: f64| (v * f64::from(dpi) / 96.0).round() as i32;
        let (w, h, area) = (px(width), px(height), info.rcWork);
        let (x, y) = (area.left + (area.right - area.left - w) / 2, area.bottom - h - px(MARGIN));
        let _ = SetWindowPos(HWND(hwnd as *mut _), Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE);
    }
}
