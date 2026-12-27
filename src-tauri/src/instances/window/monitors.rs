use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    MonitorFromWindow,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, IsZoomed, SW_MAXIMIZE, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, ShowWindowAsync,
};

use super::placement::small_size;
use super::sizing::{frame_or_default, normal};
use super::{Rect, Small};
use crate::instances::process;

const OPEN_WAIT: Duration = Duration::from_secs(60);
const OPEN_POLL: Duration = Duration::from_millis(50);

pub(super) fn monitor_rects(monitor: HMONITOR) -> Option<(Rect, Rect)> {
    if monitor.is_invalid() {
        return None;
    }
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let rect = |r: RECT| (r.left, r.top, r.right - r.left, r.bottom - r.top);
    unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool().then(|| (rect(info.rcMonitor), rect(info.rcWork)))
}

pub fn screens() -> Vec<Rect> {
    unsafe extern "system" fn add(monitor: HMONITOR, _: HDC, _: *mut RECT, found: LPARAM) -> windows::core::BOOL {
        let found = unsafe { &mut *(found.0 as *mut Vec<Rect>) };
        found.extend(monitor_rects(monitor).map(|(screen, _)| screen));
        true.into()
    }
    let mut found: Vec<Rect> = Vec::new();
    if !unsafe { EnumDisplayMonitors(None, None, Some(add), LPARAM(&raw mut found as isize)) }.as_bool() {
        log::debug!("the monitors could not be listed");
    }
    found
}

fn rect_of(hwnd: HWND) -> Option<Rect> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r) }.ok().map(|()| (r.left, r.top, r.right - r.left, r.bottom - r.top))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stand {
    Normal(Rect, Small),
    Maximized(Rect),
}

pub fn stand_of(pid: u32) -> Option<Stand> {
    let (hwnd, false) = process::main_window(pid)? else { return None };
    stand(hwnd)
}

pub(super) fn stand(hwnd: HWND) -> Option<Stand> {
    let rect = rect_of(hwnd)?;
    if unsafe { IsZoomed(hwnd).as_bool() } {
        return Some(Stand::Maximized(rect));
    }
    let (screen, _) = monitor_rects(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) })?;
    let full_screen = rect == screen;
    (!full_screen).then(|| Stand::Normal(rect, small_size((rect.2, rect.3), frame_or_default(hwnd))))
}

pub fn maximize(pid: u32) {
    if let Some((hwnd, false)) = process::main_window(pid) {
        let _ = unsafe { ShowWindowAsync(hwnd, SW_MAXIMIZE) };
    }
}

pub fn open_on(pid: u32, area: Rect) {
    let watch = move || {
        let until = Instant::now() + OPEN_WAIT;
        let started = process::start_time(pid);
        while Instant::now() < until && started.is_some() && process::start_time(pid) == started {
            if let Some((hwnd, false)) = process::main_window(pid) {
                return move_into(hwnd, area);
            }
            std::thread::sleep(OPEN_POLL);
        }
    };
    if let Err(e) = std::thread::Builder::new().name("open-on-monitor".into()).spawn(watch) {
        log::debug!("could not watch client {pid} for its window: {e}");
    }
}

pub(super) fn move_into(hwnd: HWND, area: Rect) {
    let Some((screen, work)) = monitor_rects(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) }) else {
        return;
    };
    if work == area {
        return;
    }
    let to = (area.0 + area.2 / 2, area.1 + area.3 / 2);
    let target = monitor_rects(unsafe { MonitorFromPoint(POINT { x: to.0, y: to.1 }, MONITOR_DEFAULTTONEAREST) });
    let zoomed = unsafe { IsZoomed(hwnd).as_bool() };
    let full = !zoomed && rect_of(hwnd) == Some(screen);
    normal(hwnd);
    let Some((_, _, cw, ch)) = rect_of(hwnd) else { return };
    let (x, y, w, h) = match target {
        Some((screen, work)) if full && work == area => screen,
        _ => area,
    };
    let (ww, wh) = if full { (w, h) } else { (cw.min(w), ch.min(h)) };
    unsafe {
        if let Err(e) =
            SetWindowPos(hwnd, None, x + (w - ww) / 2, y + (h - wh) / 2, ww, wh, SWP_NOZORDER | SWP_NOACTIVATE)
        {
            return log::debug!("could not move a new client window to the monitor in use: {e}");
        }
        if zoomed {
            let _ = ShowWindowAsync(hwnd, SW_MAXIMIZE);
        }
    }
}
