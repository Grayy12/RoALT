use std::sync::Mutex;
use std::time::{Duration, Instant};

#[cfg(windows)]
use windows::Win32::Foundation::{COLORREF, HWND, RECT};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowLongPtrW, GetWindowPlacement, GetWindowRect, HWND_TOP, IsIconic, LWA_ALPHA,
    SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPlacement, SetWindowPos, ShowWindowAsync, WINDOWPLACEMENT,
    WS_EX_LAYERED, WS_EX_TRANSPARENT,
};

use super::Show;
#[cfg(target_os = "linux")]
use super::linux::hide;
#[cfg(target_os = "linux")]
use super::linux::show;
#[cfg(target_os = "macos")]
use super::mac::hide;
#[cfg(target_os = "macos")]
use super::mac::show;
#[cfg(windows)]
use super::tiny_clients::back_to_tiny;
#[cfg(windows)]
use super::{hide, un_iconify, window_to_change};
#[cfg(windows)]
use crate::error::{AppError, Result};
#[cfg(windows)]
use crate::instances::afk;
use crate::instances::capture;
use crate::instances::process;

#[cfg(windows)]
const GHOST: u32 = WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0;
#[cfg(windows)]
const OLD_PARK_LEFT: i32 = -15_000;
#[cfg(windows)]
const OLD_PARK_BACK: (i32, i32) = (100, 100);
const SHOW_ALL_WAIT: Duration = Duration::from_secs(3);

#[cfg(windows)]
fn has_ghost_bits(hwnd: HWND) -> bool {
    unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & GHOST == GHOST }
}

#[cfg(windows)]
fn opaque(hwnd: HWND) {
    if let Err(e) = unsafe { SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA) } {
        log::debug!("alpha not reset: {e}");
    }
}

#[cfg(windows)]
fn clear_ghost(hwnd: HWND) {
    unsafe { SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & !GHOST) as isize) };
}

#[cfg(windows)]
pub fn unhide(pid: u32, hwnd: HWND) {
    if !unsafe { IsIconic(hwnd) }.as_bool() {
        return;
    }
    if process::hung(pid) {
        let _ = unsafe { ShowWindowAsync(hwnd, SW_SHOWNOACTIVATE) };
        return;
    }
    un_iconify(hwnd);
    back_to_tiny(pid, hwnd);
    let _ = unsafe {
        SetWindowPos(hwnd, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS)
    };
}

pub(super) fn all_at_once<T: Send + 'static>(items: Vec<T>, limit: Duration, each: fn(T)) -> bool {
    let (done, finished) = std::sync::mpsc::channel();
    let left = items.len();
    for item in items {
        let done = done.clone();
        std::thread::spawn(move || {
            each(item);
            let _ = done.send(());
        });
    }
    let until = Instant::now() + limit;
    (0..left).all(|_| finished.recv_timeout(until.saturating_duration_since(Instant::now())).is_ok())
}

pub fn show_all(pids: &[u32], what: Show) {
    let items: Vec<(u32, Show)> = pids.iter().map(|&pid| (pid, what)).collect();
    all_at_once(items, SHOW_ALL_WAIT, |(pid, what)| {
        if let Err(e) = show(pid, what) {
            log::debug!("show all: client {pid}: {e}");
        }
    });
}

#[cfg(windows)]
pub fn recover() {
    let pids: Vec<u32> = process::roblox_processes().into_iter().map(|p| p.pid).collect();
    all_at_once(pids, Duration::ZERO, recover_one);
}

#[cfg(windows)]
fn recover_one(pid: u32) {
    let Some((hwnd, iconic)) = process::main_window(pid) else { return };
    if has_ghost_bits(hwnd) {
        log::info!("client {pid} was left hidden: showing it");
        opaque(hwnd);
        clear_ghost(hwnd);
    }
    if iconic {
        let mut wp = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        unsafe {
            if GetWindowPlacement(hwnd, &mut wp).is_ok() && wp.rcNormalPosition.left <= OLD_PARK_LEFT {
                log::info!("client {pid} would come back off-screen: moving it back");
                wp.rcNormalPosition = back_from_park(wp.rcNormalPosition);
                wp.showCmd = SW_SHOWMINNOACTIVE.0 as u32;
                let _ = SetWindowPlacement(hwnd, &wp);
            }
        }
        return;
    }
    let mut r = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut r) }.is_ok() && r.left <= OLD_PARK_LEFT {
        log::info!("client {pid} was left off-screen: moving it back");
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                None,
                OLD_PARK_BACK.0,
                OLD_PARK_BACK.1,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
            )
        };
    }
}

#[cfg(windows)]
pub(super) fn back_from_park(r: RECT) -> RECT {
    let (x, y) = OLD_PARK_BACK;
    RECT { left: x, top: y, right: x + r.right - r.left, bottom: y + r.bottom - r.top }
}

#[cfg(windows)]
pub fn show(pid: u32, what: Show) -> Result<()> {
    let (hwnd, _) =
        process::main_window(pid).ok_or_else(|| AppError::Invalid(tr!("That client has no window yet.")))?;
    match what {
        Show::Minimize => hide(hwnd),
        Show::Restore => unhide(pid, hwnd),
        Show::Focus => {
            let hwnd = window_to_change(pid)?;
            unhide(pid, hwnd);
            if !afk::to_front(hwnd) {
                return Err(AppError::Invalid(tr!("Windows didn't let RoALT bring that client to the front.")));
            }
        }
    }
    Ok(())
}

pub fn next_in_cycle(order: &[u32], front: Option<u32>, forward: bool) -> Option<u32> {
    let n = order.len();
    match front.and_then(|f| order.iter().position(|&p| p == f)) {
        Some(i) => Some(order[if forward { (i + 1) % n } else { (i + n - 1) % n }]),
        None if forward => order.first().copied(),
        None => order.last().copied(),
    }
}

static RESTORED_BY_CYCLE: Mutex<Option<u32>> = Mutex::new(None);

pub fn cycle(order: &[u32], forward: bool) {
    let mut restored = RESTORED_BY_CYCLE.lock().unwrap_or_else(|e| e.into_inner());
    let mut front = process::foreground_pid();
    let picked = (0..order.len()).find_map(|_| {
        let pid = next_in_cycle(order, front, forward)?;
        front = Some(pid);
        let was_min = process::main_window(pid).is_some_and(|w| w.1);
        match show(pid, Show::Focus) {
            Ok(()) => Some((pid, was_min)),
            Err(e) => {
                if was_min {
                    let _ = show(pid, Show::Minimize);
                }
                log::debug!("cycle: client {pid}: {e}");
                None
            }
        }
    });
    let Some((pid, was_min)) = picked else {
        log::info!("cycle: no client would come to the front");
        return;
    };
    if let Some(prev) = *restored
        && prev != pid
        && order.contains(&prev)
        && let Err(e) = show(prev, Show::Minimize)
    {
        log::debug!("cycle: could not minimize client {prev} again: {e}");
    }
    *restored = was_min.then_some(pid);
}

pub fn hide_on_launch(pid: u32) {
    let Some((hwnd, false)) = process::main_window(pid) else { return };
    let until = Instant::now() + LAUNCH_PICTURE_WAIT;
    while capture::last(hwnd, None, false).is_none() && !capture::unsupported(hwnd, false) && Instant::now() < until {
        capture::request(hwnd, LAUNCH_PICTURE_W, false);
        std::thread::sleep(Duration::from_millis(100));
    }
    hide(hwnd);
}

const LAUNCH_PICTURE_WAIT: Duration = Duration::from_secs(2);
const LAUNCH_PICTURE_W: u32 = 480;
