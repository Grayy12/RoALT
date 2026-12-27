use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::Mutex;

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowTextW, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTEXT};

use crate::instances::process;

static ORIGINAL: LazyLock<Mutex<HashMap<u32, Vec<u16>>>> = LazyLock::new(Mutex::default);

pub fn retitled() -> bool {
    !ORIGINAL.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
}

pub fn retitle(want: &[(u32, Option<String>)]) {
    let mut original = ORIGINAL.lock().unwrap_or_else(|e| e.into_inner());
    original.retain(|pid, _| want.iter().any(|w| w.0 == *pid));
    for (pid, title) in want {
        if (title.is_none() && !original.contains_key(pid)) || process::hung(*pid) {
            continue;
        }
        let Some((hwnd, _)) = process::main_window(*pid) else { continue };
        let mut buf = [0u16; 512];
        let len = unsafe { GetWindowTextW(hwnd, &mut buf) }.max(0) as usize;
        let now = &buf[..len];
        let goal: Vec<u16> = match title {
            Some(t) => t.encode_utf16().collect(),
            None => original[pid].clone(),
        };
        if now == goal.as_slice() {
            if title.is_none() {
                original.remove(pid);
            }
            continue;
        }
        if title.is_some() {
            original.entry(*pid).or_insert_with(|| now.to_vec());
        }
        let wide: Vec<u16> = goal.into_iter().chain([0]).collect();
        let sent = unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_SETTEXT,
                WPARAM(0),
                LPARAM(wide.as_ptr() as isize),
                SMTO_ABORTIFHUNG,
                250,
                None,
            )
        }
        .0 != 0;
        if sent && title.is_none() {
            original.remove(pid);
        }
    }
}
