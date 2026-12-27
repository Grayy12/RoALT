pub const UNREAD_START: u64 = 0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcInfo {
    pub pid: u32,
    pub start_time: u64,
}

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use mac::*;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;

#[cfg(not(windows))]
pub fn invalidate_cache() {}

#[cfg(windows)]
mod win {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::thread::sleep;
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{
        E_ACCESSDENIED, FILETIME, HANDLE, HWND, LPARAM, RECT, STATUS_INFO_LENGTH_MISMATCH, WAIT_OBJECT_0, WAIT_TIMEOUT,
        WPARAM,
    };
    use windows::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
    };
    use windows::Win32::UI::Shell::{NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetForegroundWindow, GetWindow,
        GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, IsHungAppWindow, IsIconic, IsWindow,
        IsWindowVisible, PostMessageW, WM_CLOSE, WS_CAPTION, WS_EX_TOOLWINDOW,
    };
    use windows::core::{BOOL, Owned};

    use super::super::multi::UnicodeString;
    use super::ProcInfo;
    use crate::error::{AppError, Result};

    const CLIENT_EXE: &str = "RobloxPlayerBeta.exe";
    const STUDIO_EXE: &str = "RobloxStudioBeta.exe";
    const INSTALLER_EXE: &str = "RobloxPlayerInstaller.exe";
    const TRAY_ARG: &str = "--launch-to-tray";
    const PROCESS_COMMAND_LINE_INFORMATION: u32 = 60;
    const SYSTEM_PROCESS_INFORMATION_CLASS: u32 = 5;
    const PROC_CACHE_TTL: Duration = Duration::from_millis(250);

    #[link(name = "ntdll")]
    unsafe extern "system" {
        pub(crate) fn NtQueryInformationProcess(
            process: HANDLE,
            class: u32,
            info: *mut std::ffi::c_void,
            len: u32,
            ret_len: *mut u32,
        ) -> i32;
        fn NtQuerySystemInformation(class: u32, info: *mut std::ffi::c_void, len: u32, ret_len: *mut u32) -> i32;
    }

    #[repr(C)]
    struct SystemProcessInfoHeader {
        next_entry_offset: u32,
        number_of_threads: u32,
        working_set_private_size: i64,
        hard_fault_count: u32,
        number_of_threads_high_watermark: u32,
        cycle_time: u64,
        create_time: i64,
        user_time: i64,
        kernel_time: i64,
        image_name: UnicodeString,
        base_priority: i32,
        unique_process_id: usize,
        inherited_from_unique_process_id: usize,
    }

    #[derive(Clone)]
    struct CachedProc {
        pid: u32,
        parent_pid: u32,
        start_time: u64,
        name: String,
    }

    struct ProcSnapshot {
        at: Instant,
        buf: Vec<u64>,
        procs: Vec<CachedProc>,
    }

    static PROC_SNAPSHOT: Mutex<Option<ProcSnapshot>> = Mutex::new(None);

    pub fn invalidate_cache() {
        let mut guard = PROC_SNAPSHOT.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(snap) = guard.as_mut() {
            snap.at = Instant::now().checked_sub(PROC_CACHE_TTL).unwrap_or(snap.at);
        }
    }

    fn with_snapshot<R>(f: impl FnOnce(&[CachedProc]) -> R) -> Option<R> {
        let mut guard = PROC_SNAPSHOT.lock().unwrap_or_else(|e| e.into_inner());
        let stale = guard.as_ref().is_none_or(|s| s.at.elapsed() >= PROC_CACHE_TTL);
        if stale {
            let mut buf = guard.take().map_or_else(|| vec![0u64; 64 * 1024], |s| s.buf);
            let procs = query_all_processes(&mut buf)?;
            *guard = Some(ProcSnapshot { at: Instant::now(), buf, procs });
        }
        Some(f(&guard.as_ref()?.procs))
    }

    fn query_all_processes(buf: &mut Vec<u64>) -> Option<Vec<CachedProc>> {
        let mut ret_len = 0u32;
        for _ in 0..6 {
            let byte_len = (buf.len() * 8).min(u32::MAX as usize) as u32;
            let status = unsafe {
                NtQuerySystemInformation(
                    SYSTEM_PROCESS_INFORMATION_CLASS,
                    buf.as_mut_ptr().cast(),
                    byte_len,
                    &mut ret_len,
                )
            };
            if status == STATUS_INFO_LENGTH_MISMATCH.0 {
                let need = (ret_len as usize + 64 * 1024).div_ceil(8).max(buf.len().saturating_mul(2));
                buf.resize(need, 0);
                continue;
            }
            if status < 0 {
                return None;
            }
            let mut out = Vec::with_capacity(256);
            let base = buf.as_ptr().cast::<u8>();
            let base_addr = base as usize;
            let limit = if ret_len > 0 { (ret_len as usize).min(buf.len() * 8) } else { buf.len() * 8 };
            let end_addr = base_addr.saturating_add(limit);
            let mut off = 0usize;
            while off + size_of::<SystemProcessInfoHeader>() <= limit {
                if !off.is_multiple_of(align_of::<SystemProcessInfoHeader>()) {
                    break;
                }
                let hdr = unsafe { &*base.add(off).cast::<SystemProcessInfoHeader>() };
                if hdr.number_of_threads > 0 {
                    let name = if !hdr.image_name.buffer.is_null() && hdr.image_name.length >= 2 {
                        let ptr_addr = hdr.image_name.buffer as usize;
                        let byte_span = usize::from(hdr.image_name.length) & !1;
                        if ptr_addr.is_multiple_of(align_of::<u16>())
                            && ptr_addr >= base_addr
                            && ptr_addr.checked_add(byte_span).is_some_and(|e| e <= end_addr)
                        {
                            let slice = unsafe { std::slice::from_raw_parts(hdr.image_name.buffer, byte_span / 2) };
                            String::from_utf16_lossy(slice)
                        } else {
                            String::new()
                        }
                    } else {
                        String::new()
                    };
                    let ticks = u64::try_from(hdr.create_time).unwrap_or(0);
                    let start_time = ticks.saturating_sub(UNIX_EPOCH_TICKS) / 10_000_000;
                    out.push(CachedProc {
                        pid: hdr.unique_process_id as u32,
                        parent_pid: hdr.inherited_from_unique_process_id as u32,
                        start_time,
                        name,
                    });
                }
                if hdr.next_entry_offset == 0 {
                    break;
                }
                let next = off.saturating_add(hdr.next_entry_offset as usize);
                if next <= off || next >= limit {
                    break;
                }
                off = next;
            }
            return Some(out);
        }
        None
    }
    const UNIX_EPOCH_TICKS: u64 = 116_444_736_000_000_000;

    pub fn roblox_processes() -> Vec<ProcInfo> {
        named(CLIENT_EXE)
    }

    pub fn roblox_and_studio_pids() -> Option<std::collections::HashSet<u32>> {
        with_snapshot(|procs| {
            procs
                .iter()
                .filter(|p| p.name.eq_ignore_ascii_case(CLIENT_EXE) || p.name.eq_ignore_ascii_case(STUDIO_EXE))
                .map(|p| p.pid)
                .collect::<std::collections::HashSet<_>>()
        })
    }

    pub fn unreadable_roblox_pids() -> Vec<u32> {
        let candidates: Vec<u32> = with_snapshot(|procs| {
            procs.iter().filter(|p| p.name.eq_ignore_ascii_case(CLIENT_EXE)).map(|p| p.pid).collect()
        })
        .unwrap_or_default();
        candidates.into_iter().filter(|&pid| start_time(pid).is_none() && unreadable_client(pid)).collect()
    }

    pub fn is_roblox_helper(exe: &str) -> bool {
        exe.eq_ignore_ascii_case("RobloxCrashHandler.exe") || exe.eq_ignore_ascii_case("RobloxPlayerLauncher.exe")
    }

    pub fn installer_running() -> bool {
        !named(INSTALLER_EXE).is_empty() || !named("RobloxPlayerLauncher.exe").is_empty()
    }

    pub fn idle_tray_copies() -> Vec<ProcInfo> {
        roblox_processes()
            .into_iter()
            .filter(|p| main_window(p.pid).is_none() && command_line_has(p.pid, TRAY_ARG))
            .collect()
    }

    fn command_line_has(pid: u32, needle: &str) -> bool {
        let Some(h) = open(pid, PROCESS_QUERY_LIMITED_INFORMATION) else { return false };
        let mut len = 0u32;
        unsafe { NtQueryInformationProcess(*h, PROCESS_COMMAND_LINE_INFORMATION, std::ptr::null_mut(), 0, &mut len) };
        if (len as usize) < size_of::<UnicodeString>() {
            return false;
        }
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        let needle: Vec<u16> = needle.encode_utf16().collect();
        let found = unsafe {
            NtQueryInformationProcess(*h, PROCESS_COMMAND_LINE_INFORMATION, buf.as_mut_ptr().cast(), len, &mut len) >= 0
                && {
                    let s = &*buf.as_ptr().cast::<UnicodeString>();
                    !s.buffer.is_null()
                        && std::slice::from_raw_parts(s.buffer, usize::from(s.length) / 2)
                            .windows(needle.len())
                            .any(|w| w == needle)
                }
        };
        buf.fill(0);
        found
    }

    fn named(exe: &str) -> Vec<ProcInfo> {
        with_snapshot(|procs| {
            procs
                .iter()
                .filter(|p| p.name.eq_ignore_ascii_case(exe) && p.start_time > 0)
                .map(|p| ProcInfo { pid: p.pid, start_time: p.start_time })
                .collect()
        })
        .unwrap_or_default()
    }

    pub fn descendants(root: u32) -> Vec<ProcInfo> {
        let Some(t0) = start_time(root) else { return Vec::new() };
        let Some((pairs, times)) = with_snapshot(|procs| {
            let mut pairs = Vec::new();
            let mut times = HashMap::new();
            for p in procs {
                if p.name.eq_ignore_ascii_case("msedgewebview2.exe") {
                    pairs.push((p.pid, p.parent_pid));
                    times.insert(p.pid, p.start_time);
                }
            }
            (pairs, times)
        }) else {
            return Vec::new();
        };
        tree(&pairs, root)
            .into_iter()
            .filter_map(|pid| Some(ProcInfo { pid, start_time: times.get(&pid).copied().filter(|&t| t >= t0)? }))
            .collect()
    }

    fn tree(pairs: &[(u32, u32)], root: u32) -> Vec<u32> {
        let mut seen = std::collections::HashSet::from([root]);
        let mut out = Vec::new();
        let mut next = vec![root];
        while let Some(parent) = next.pop() {
            for &(pid, _) in pairs.iter().filter(|&&(_, p)| p == parent) {
                if seen.insert(pid) {
                    out.push(pid);
                    next.push(pid);
                }
            }
        }
        out
    }

    pub fn start_time(pid: u32) -> Option<u64> {
        started(*open(pid, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE)?)
    }

    pub fn exe_path(pid: u32) -> Option<std::path::PathBuf> {
        let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        unsafe { QueryFullProcessImageNameW(*h, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len) }
            .ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]).into())
    }

    pub fn unreadable_client(pid: u32) -> bool {
        if open(pid, PROCESS_SYNCHRONIZE).is_some_and(|h| unsafe { WaitForSingleObject(*h, 0) } == WAIT_OBJECT_0) {
            return false;
        }
        exe_name(pid).is_some_and(|n| n.eq_ignore_ascii_case(CLIENT_EXE))
    }

    pub fn exe_name(pid: u32) -> Option<String> {
        with_snapshot(|procs| procs.iter().find(|p| p.pid == pid).map(|p| p.name.clone())).flatten()
    }

    pub fn close(pid: u32, expected: Option<u64>, force: bool, grace: Duration) -> Result<()> {
        let seen = start_time(pid);
        if seen.is_none() && unreadable_client(pid) {
            post_close(pid);
            return Err(AppError::Internal(tr!(
                "Could not close Roblox (process {pid}): {why}",
                pid = pid,
                why = tr!("access denied")
            )));
        }
        let Some(t0) = seen.filter(|t| expected.is_none_or(|e| e == *t)) else { return Ok(()) };
        let alive = || start_time(pid) == Some(t0);
        if !force {
            let deadline = Instant::now() + grace;
            post_close(pid);
            sleep(Duration::from_millis(400));
            if alive() {
                post_close(pid);
            }
            while alive() && Instant::now() < deadline {
                sleep(Duration::from_millis(100));
            }
            if !alive() {
                return Ok(());
            }
        }
        terminate(pid, t0)
    }

    fn terminate(pid: u32, t0: u64) -> Result<()> {
        let failed =
            |e: String| AppError::Internal(tr!("Could not close Roblox (process {pid}): {why}", pid = pid, why = e));
        let Some(h) = open(pid, PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE) else {
            return if start_time(pid) == Some(t0) { Err(failed(tr!("access denied"))) } else { Ok(()) };
        };
        if started(*h) != Some(t0) {
            return Ok(());
        }
        drop_tray_icons(pid);
        unsafe {
            if let Err(e) = TerminateProcess(*h, 1)
                && started(*h).is_some()
                && WaitForSingleObject(*h, 3_000) == WAIT_TIMEOUT
            {
                return Err(failed(e.message()));
            }
            if WaitForSingleObject(*h, 3_000) == WAIT_TIMEOUT {
                log::debug!("process {pid} still not gone 3 s after TerminateProcess");
            }
        }
        Ok(())
    }

    const TRAY_ICON_CLASS: &str = "SystrayIcon";
    const TRAY_ICON_IDS: std::ops::RangeInclusive<u32> = 0..=4;

    fn drop_tray_icons(pid: u32) {
        let ours: Vec<HWND> =
            all_windows().remove(&pid).unwrap_or_default().into_iter().map(|h| HWND(h as _)).collect();
        for hwnd in ours {
            let mut class = [0u16; 32];
            let n = unsafe { GetClassNameW(hwnd, &mut class) } as usize;
            if String::from_utf16_lossy(&class[..n]) != TRAY_ICON_CLASS {
                continue;
            }
            for id in TRAY_ICON_IDS {
                let icon = NOTIFYICONDATAW {
                    cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: hwnd,
                    uID: id,
                    ..Default::default()
                };
                let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &icon) };
            }
        }
    }

    fn post_close(pid: u32) {
        unsafe extern "system" fn each(hwnd: HWND, pid: LPARAM) -> BOOL {
            let mut owner = 0u32;
            unsafe {
                GetWindowThreadProcessId(hwnd, Some(&raw mut owner));
                if owner as isize == pid.0 {
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            true.into()
        }
        let _ = unsafe { EnumWindows(Some(each), LPARAM(pid as isize)) };
    }

    struct Windows {
        at: Instant,
        by_pid: HashMap<u32, Vec<isize>>,
    }

    static WINDOWS: Mutex<Option<Windows>> = Mutex::new(None);
    const WINDOWS_FRESH: Duration = Duration::from_millis(500);
    const WINDOWS_RETRY: Duration = Duration::from_millis(100);

    fn top_windows(pid: u32) -> Vec<HWND> {
        let mut w = WINDOWS.lock().unwrap_or_else(|e| e.into_inner());
        let stale = w.as_ref().is_none_or(|w| {
            let age = w.at.elapsed();
            age >= WINDOWS_FRESH
                || match w.by_pid.get(&pid) {
                    Some(list) => list.iter().any(|&h| !unsafe { IsWindow(Some(HWND(h as _))) }.as_bool()),
                    None => age >= WINDOWS_RETRY,
                }
        });
        if stale {
            *w = Some(Windows { at: Instant::now(), by_pid: all_windows() });
        }
        w.as_ref().and_then(|w| w.by_pid.get(&pid)).map_or_else(Vec::new, |l| l.iter().map(|&h| HWND(h as _)).collect())
    }

    fn all_windows() -> HashMap<u32, Vec<isize>> {
        unsafe extern "system" fn each(hwnd: HWND, data: LPARAM) -> BOOL {
            let map = unsafe { &mut *(data.0 as *mut HashMap<u32, Vec<isize>>) };
            let mut owner = 0u32;
            unsafe { GetWindowThreadProcessId(hwnd, Some(&raw mut owner)) };
            map.entry(owner).or_default().push(hwnd.0 as isize);
            true.into()
        }
        let mut map = HashMap::new();
        let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut map as isize)) };
        map
    }

    pub fn hung(pid: u32) -> bool {
        top_windows(pid).into_iter().any(|h| unsafe { IsWindowVisible(h).as_bool() && IsHungAppWindow(h).as_bool() })
    }

    pub fn main_window(pid: u32) -> Option<(HWND, bool)> {
        let mut best: Option<(HWND, bool, (bool, i64))> = None;
        for h in top_windows(pid) {
            let (visible, unowned, ex_style, style, iconic) = unsafe {
                (
                    IsWindowVisible(h).as_bool(),
                    GetWindow(h, GW_OWNER).is_err(),
                    GetWindowLongPtrW(h, GWL_EXSTYLE) as u32,
                    GetWindowLongPtrW(h, GWL_STYLE) as u32,
                    IsIconic(h).as_bool(),
                )
            };
            if !visible || !unowned || ex_style & WS_EX_TOOLWINDOW.0 != 0 {
                continue;
            }
            let area = if iconic {
                1
            } else {
                let mut r = RECT::default();
                if unsafe { GetWindowRect(h, &mut r) }.is_err() {
                    continue;
                }
                let (w, ht) = (i64::from(r.right - r.left), i64::from(r.bottom - r.top));
                if w <= 0 || ht <= 0 {
                    continue;
                }
                w * ht
            };
            let key = (style & WS_CAPTION.0 != 0, area);
            if best.is_none_or(|(_, _, prev)| key > prev) {
                best = Some((h, iconic, key));
            }
        }
        best.map(|(h, iconic, _)| (h, iconic))
    }

    pub fn foreground_pid() -> Option<u32> {
        let mut pid = 0u32;
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_invalid() {
                return None;
            }
            GetWindowThreadProcessId(hwnd, Some(&raw mut pid));
        }
        (pid != 0).then_some(pid)
    }

    pub(crate) fn open(pid: u32, rights: PROCESS_ACCESS_RIGHTS) -> Option<Owned<HANDLE>> {
        match unsafe { OpenProcess(rights, false, pid) } {
            Ok(h) => Some(unsafe { Owned::new(h) }),
            Err(e) => {
                if e.code() == E_ACCESSDENIED {
                    static ONCE: std::sync::Once = std::sync::Once::new();
                    ONCE.call_once(|| log::warn!("process {pid}: access denied (is Roblox running as administrator?)"));
                }
                log::debug!("could not open process {pid}: {e}");
                None
            }
        }
    }

    pub(crate) fn started(h: HANDLE) -> Option<u64> {
        let (mut created, mut exited, mut kernel, mut user) =
            (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        unsafe {
            let wait = WaitForSingleObject(h, 0);
            if wait != WAIT_TIMEOUT {
                if wait != WAIT_OBJECT_0 {
                    log::debug!("process wait failed: {wait:?}");
                }
                return None;
            }
            GetProcessTimes(h, &mut created, &mut exited, &mut kernel, &mut user)
                .inspect_err(|e| log::debug!("process times unreadable: {e}"))
                .ok()?;
        }
        let ticks = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
        Some(ticks.saturating_sub(UNIX_EPOCH_TICKS) / 10_000_000)
    }

    #[cfg(test)]
    mod tests {
        use std::os::windows::process::CommandExt;
        use std::path::PathBuf;
        use std::process::{Child, Command, Stdio};
        use std::time::{SystemTime, UNIX_EPOCH};

        use super::*;

        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        fn spawn(exe: &str, args: &[&str]) -> Child {
            let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| r"C:\Windows".into());
            Command::new(root.join("System32").join(exe))
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
                .unwrap()
        }

        fn sleeper() -> Child {
            spawn("PING.EXE", &["-n", "30", "127.0.0.1"])
        }

        #[test]
        fn a_process_tree_follows_parents_once() {
            let sorted = |mut v: Vec<u32>| {
                v.sort_unstable();
                v
            };
            assert_eq!(sorted(tree(&[(2, 1), (3, 2), (4, 3)], 1)), [2, 3, 4], "a chain");
            assert_eq!(sorted(tree(&[(2, 1), (3, 1), (4, 2), (9, 8)], 1)), [2, 3, 4], "siblings; others left out");
            assert_eq!(sorted(tree(&[(2, 1), (1, 2), (3, 2)], 1)), [2, 3], "a cycle back to the root");
            assert_eq!(sorted(tree(&[(5, 6), (6, 5), (2, 1), (5, 2)], 1)), [2, 5, 6], "a cycle below the root");
            assert!(tree(&[(9, 8), (1, 0)], 1).is_empty(), "no children");
        }

        #[test]
        fn descendants_leave_out_a_started_non_webview_child() {
            let mut child = sleeper();
            let own = descendants(std::process::id());
            assert!(own.iter().all(|p| p.pid != child.id() && p.pid != std::process::id()), "{own:?}");
            child.kill().unwrap();
            child.wait().unwrap();
        }

        #[test]
        fn reads_another_process_command_line() {
            let mut child = sleeper();
            let pid = child.id();
            assert!(command_line_has(pid, "-n 30 127.0.0.1"));
            assert!(!command_line_has(pid, TRAY_ARG));
            child.kill().unwrap();
            child.wait().unwrap();
            assert!(!command_line_has(pid, "PING"), "a gone process has none");
            assert!(idle_tray_copies().iter().all(|p| p.pid != pid));
        }

        #[test]
        fn start_time_of_live_and_dead_processes() {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
            let own = start_time(std::process::id()).unwrap();
            assert!(own <= now && own > now - 3600, "{own} vs {now}");
            assert_eq!(start_time(u32::MAX), None);
            let mut done = spawn("cmd.exe", &["/c", "exit", "0"]);
            done.wait().unwrap();
            assert_eq!(start_time(done.id()), None);
        }

        #[test]
        fn force_close_terminates() {
            let mut child = sleeper();
            let pid = child.id();
            let t0 = start_time(pid);
            assert!(t0.is_some());
            close(pid, t0, true, Duration::from_secs(5)).unwrap();
            assert_eq!(child.try_wait().unwrap().and_then(|s| s.code()), Some(1));
            close(pid, t0, true, Duration::from_secs(5)).unwrap();
        }

        #[test]
        fn a_process_started_at_another_time_is_left_alone() {
            let mut child = sleeper();
            let pid = child.id();
            let other = start_time(pid).map(|t| t - 10);
            close(pid, other, true, Duration::from_secs(5)).unwrap();
            assert!(child.try_wait().unwrap().is_none(), "a reused pid must not be closed");
            close(pid, None, true, Duration::from_secs(5)).unwrap();
            child.wait().unwrap();
        }

        #[test]
        fn graceful_close_without_windows_terminates_after_grace() {
            let mut child = sleeper();
            let begun = Instant::now();
            close(child.id(), None, false, Duration::from_millis(200)).unwrap();
            assert!(begun.elapsed() >= Duration::from_millis(400));
            assert_eq!(child.try_wait().unwrap().and_then(|s| s.code()), Some(1));
        }

        #[test]
        fn windowless_and_missing_processes_are_not_hung() {
            let mut child = sleeper();
            assert!(!hung(child.id()));
            assert!(!hung(std::process::id()));
            assert!(!hung(u32::MAX));
            assert_eq!(main_window(child.id()), None);
            assert_eq!(main_window(u32::MAX), None);
            close(child.id(), None, true, Duration::from_secs(5)).unwrap();
            child.wait().unwrap();
        }

        #[test]
        fn a_closed_window_is_looked_up_afresh() {
            use windows::Win32::UI::WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, WINDOW_EX_STYLE, WNDCLASSW,
                WS_OVERLAPPEDWINDOW,
            };
            use windows::core::w;
            unsafe extern "system" fn plain(
                h: HWND,
                m: u32,
                w: WPARAM,
                l: LPARAM,
            ) -> windows::Win32::Foundation::LRESULT {
                unsafe { DefWindowProcW(h, m, w, l) }
            }
            let pid = std::process::id();
            unsafe {
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(plain),
                    lpszClassName: w!("roalt-test-windows"),
                    ..Default::default()
                });
                let make = || {
                    CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        w!("roalt-test-windows"),
                        w!("t"),
                        WS_OVERLAPPEDWINDOW,
                        0,
                        0,
                        10,
                        10,
                        None,
                        None,
                        None,
                        None,
                    )
                    .unwrap()
                };
                let first = make();
                std::thread::sleep(WINDOWS_FRESH);
                assert!(top_windows(pid).contains(&first));
                DestroyWindow(first).unwrap();
                let second = make();
                let now = top_windows(pid);
                assert!(
                    !now.contains(&first) && now.contains(&second),
                    "a window gone: the list is made again at once"
                );
                DestroyWindow(second).unwrap();
            }
        }

        #[test]
        fn roblox_processes_does_not_panic() {
            let _ = roblox_processes();
            let _ = installer_running();
        }
    }
}

#[cfg(windows)]
pub use win::*;
