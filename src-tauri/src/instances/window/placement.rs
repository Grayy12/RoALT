#[cfg(windows)]
use std::sync::Mutex;
#[cfg(windows)]
use std::sync::MutexGuard;

#[cfg(windows)]
use windows::Win32::Foundation::HWND;
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowPlacement, IsIconic, SW_SHOWMAXIMIZED, SW_SHOWMINIMIZED, SW_SHOWNOACTIVATE, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SetWindowPlacement, SetWindowPos, WINDOWPLACEMENT,
    WPF_RESTORETOMAXIMIZED, WS_OVERLAPPEDWINDOW, WS_POPUP,
};

use super::Rect;
#[cfg(windows)]
use super::sizing::{client_size, frame, frame_or_default, free_resize, normal, set_style, style_of};
#[cfg(windows)]
use super::tiny_clients::{set_tiny, size_set_now};
#[cfg(windows)]
use super::{Small, un_iconify, window_to_change};
#[cfg(windows)]
use crate::error::{AppError, Result};
#[cfg(windows)]
use crate::instances::process;

#[cfg(windows)]
static SAVED: Mutex<Vec<(String, u32, WINDOWPLACEMENT)>> = Mutex::new(Vec::new());

#[cfg(windows)]
fn saved() -> MutexGuard<'static, Vec<(String, u32, WINDOWPLACEMENT)>> {
    SAVED.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(windows)]
pub fn micro(id: &str, pid: u32, on: bool, size: (u32, u32)) -> Result<(u32, u32)> {
    let hwnd = window_to_change(pid)?;
    size_set_now(pid);
    if on {
        remember(id, pid, hwnd);
        normal(hwnd);
        if !unsafe { IsIconic(hwnd).as_bool() } {
            let (fw, fh) = frame_or_default(hwnd);
            free_resize(hwnd, (0, 0, size.0 as i32 + fw, size.1 as i32 + fh), true);
        }
        set_tiny(pid, Some(size));
    } else {
        set_tiny(pid, None);
        let minimized = unsafe { IsIconic(hwnd) }.as_bool();
        let before = {
            let mut s = saved();
            let at = s.iter().position(|(i, p, ..)| i == id && *p == pid);
            at.map(|at| s.remove(at).2)
        };
        if let Some(mut wp) = before {
            wp.showCmd = restore_cmd(wp.showCmd, (wp.flags & WPF_RESTORETOMAXIMIZED).0 != 0);
            unsafe { SetWindowPlacement(hwnd, &wp) }
                .map_err(|e| AppError::Internal(tr!("Could not resize that window: {why}", why = e.message())))?;
        } else if minimized || (style_of(hwnd) as u32) & WS_POPUP.0 != 0 {
            if minimized {
                un_iconify(hwnd);
            }
            if (style_of(hwnd) as u32) & WS_POPUP.0 != 0 {
                set_style(hwnd, (((style_of(hwnd) as u32) & !WS_POPUP.0) | WS_OVERLAPPEDWINDOW.0) as isize);
            }
            let _ = unsafe {
                SetWindowPos(hwnd, None, 0, 0, 1280, 720, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED)
            };
        }
    }
    client_size(hwnd).ok_or_else(|| AppError::Invalid(tr!("That client's window has closed.")))
}

#[cfg(windows)]
pub fn tile(clients: &[(String, u32)], area: Rect, micro: Option<(u32, u32)>) -> Vec<(String, Option<Small>)> {
    let wins: Vec<(&str, u32, HWND)> = clients
        .iter()
        .filter_map(|(id, pid)| match process::main_window(*pid) {
            Some((hwnd, false)) if !process::hung(*pid) => Some((id.as_str(), *pid, hwnd)),
            _ => None,
        })
        .collect();
    let fr = wins.first().and_then(|c| frame(c.2)).unwrap_or((0, 0));
    let cell = micro.map(|(w, h)| (w as i32 + fr.0, h as i32 + fr.1));
    let cells = grid(wins.len(), area, cell);
    let mut out = Vec::new();
    for (&(id, pid, _), &rect) in wins.iter().zip(&cells) {
        let small = micro.or_else(|| small_size((rect.2, rect.3), fr));
        match place(id, pid, rect, small) {
            Ok(()) => out.push((id.to_owned(), Some(small))),
            Err(e) => {
                log::debug!("tile: instance {id} skipped: {e}");
                out.push((id.to_owned(), None));
            }
        }
    }
    out
}

pub const ROBLOX_MIN: (u32, u32) = (816, 638);

pub fn small_size(cell: (i32, i32), frame: (i32, i32)) -> Option<(u32, u32)> {
    let (w, h) = ((cell.0 - frame.0).max(1) as u32, (cell.1 - frame.1).max(1) as u32);
    (w < ROBLOX_MIN.0 || h < ROBLOX_MIN.1).then_some((w, h))
}

pub fn slot_rect(
    layout: crate::model::WindowLayout,
    slot: usize,
    n: usize,
    area: Rect,
    frame: (i32, i32),
    micro: (u32, u32),
) -> Option<(Rect, Option<(u32, u32)>)> {
    use crate::model::WindowLayout;
    match layout {
        WindowLayout::Off => None,
        WindowLayout::Fit => {
            let rect = *grid(n.max(slot + 1), area, None).get(slot)?;
            Some((rect, small_size((rect.2, rect.3), frame)))
        }
        WindowLayout::Tiny => {
            let cell = (micro.0 as i32 + frame.0, micro.1 as i32 + frame.1);
            Some((*grid(slot + 1, area, Some(cell)).get(slot)?, Some(micro)))
        }
    }
}

#[cfg(windows)]
pub fn place(id: &str, pid: u32, rect: (i32, i32, i32, i32), small: Option<(u32, u32)>) -> Result<()> {
    let hwnd = window_to_change(pid)?;
    size_set_now(pid);
    if small.is_some() {
        remember(id, pid, hwnd);
    } else {
        saved().retain(|(i, p, _)| !(i == id && *p == pid));
    }
    normal(hwnd);
    free_resize(hwnd, rect, false);
    set_tiny(pid, small);
    Ok(())
}

pub fn grid(n: usize, area: (i32, i32, i32, i32), cell: Option<(i32, i32)>) -> Vec<(i32, i32, i32, i32)> {
    let (ax, ay, aw, ah) = area;
    if n == 0 || aw <= 0 || ah <= 0 {
        return Vec::new();
    }
    let (cols, cw, ch, per) = match cell {
        Some((cw, ch)) => {
            let (cw, ch) = (cw.max(1), ch.max(1));
            let cols = (aw / cw).max(1) as usize;
            (cols, cw, ch, cols * (ah / ch).max(1) as usize)
        }
        None => {
            let picture = |c: usize| (aw / c as i32).min(ah / n.div_ceil(c) as i32 * 4 / 3);
            let cols = (1..=n).fold(1, |best, c| if picture(c) > picture(best) { c } else { best });
            (cols, aw / cols as i32, ah / n.div_ceil(cols) as i32, n)
        }
    };
    (0..n)
        .map(|i| {
            let slot = i % per;
            (ax + (slot % cols) as i32 * cw, ay + (slot / cols) as i32 * ch, cw, ch)
        })
        .collect()
}

#[cfg(windows)]
pub fn restore_cmd(show_cmd: u32, to_maximized: bool) -> u32 {
    let max = SW_SHOWMAXIMIZED.0 as u32;
    if show_cmd == max || (show_cmd == SW_SHOWMINIMIZED.0 as u32 && to_maximized) {
        max
    } else {
        SW_SHOWNOACTIVATE.0 as u32
    }
}

#[cfg(windows)]
fn remember(id: &str, pid: u32, hwnd: HWND) {
    let mut s = saved();
    if s.iter().any(|(i, p, _)| i == id && *p == pid) {
        return;
    }
    let mut wp = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    match unsafe { GetWindowPlacement(hwnd, &mut wp) } {
        Ok(()) => s.push((id.to_owned(), pid, wp)),
        Err(e) => log::debug!("instance {id}: window placement not remembered: {e}"),
    }
}
