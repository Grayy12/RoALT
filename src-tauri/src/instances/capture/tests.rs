use std::sync::Arc;
use std::time::Instant;

#[cfg(windows)]
use windows::Graphics::SizeInt32;
#[cfg(windows)]
use windows::Win32::Foundation::RECT;

use super::{FULL_SIZE, Pictures, Shot, level_for, rgba_of};
#[cfg(windows)]
use super::{IDLE, client_box, last, request};
use crate::instances::window::Thumb;

#[test]
fn rows_turn_opaque_rgba_without_their_padding() {
    assert_eq!(rgba_of(&[1, 2, 3, 0, 9, 9, 9, 9, 4, 5, 6, 7], 8, 1, 2), [3, 2, 1, 255, 6, 5, 4, 255]);
}

#[cfg(windows)]
#[test]
#[ignore]
fn captures_a_real_window() {
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
    use windows::core::w;
    let hwnd = match std::env::var("ROALT_TEST_HWND") {
        Ok(h) => windows::Win32::Foundation::HWND(h.parse::<isize>().expect("a window handle") as _),
        Err(_) => unsafe { FindWindowW(w!("Shell_TrayWnd"), None) }.expect("a taskbar"),
    };
    let mut shot = None;
    for _ in 0..20 {
        request(hwnd, 480, true);
        request(hwnd, FULL_SIZE, true);
        shot = last(hwnd, Some(480), true);
        if shot.is_some() && last(hwnd, Some(FULL_SIZE), true).is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let t = shot
        .unwrap_or_else(|| {
            panic!(
                "no picture of the taskbar: bordered={} unavailable={} no_gpu={} refused={}",
                super::BORDERED.load(std::sync::atomic::Ordering::Relaxed),
                super::UNAVAILABLE.load(std::sync::atomic::Ordering::Relaxed),
                super::NO_GPU.load(std::sync::atomic::Ordering::Relaxed),
                super::refused().contains_key(&(hwnd.0 as isize)),
            )
        })
        .thumb;
    assert!(t.width <= 480 && t.width > 0 && t.height > 0);
    let full = last(hwnd, Some(FULL_SIZE), true).expect("a full-size picture").thumb;
    assert_eq!(full.width >> level_for(full.width, 480), t.width);
    assert_eq!(t.rgba.len(), (t.width * t.height * 4) as usize);
    assert!(t.rgba.chunks(4).any(|p| p[..3] != t.rgba[..3]), "not one flat colour");
}

#[cfg(windows)]
#[test]
#[ignore]
fn measures_flashes() {
    let Ok(h) = std::env::var("ROALT_TEST_HWND") else { return };
    let hwnd = windows::Win32::Foundation::HWND(h.parse::<isize>().unwrap() as _);
    let mut means = Vec::new();
    let mut pictures = std::collections::HashSet::new();
    let start = std::time::Instant::now();
    while start.elapsed() < std::time::Duration::from_secs(6) {
        request(hwnd, 480, true);
        if let Some(t) = last(hwnd, Some(480), true).map(|s| s.thumb) {
            pictures.insert(t.rgba.clone());
            let sum: u64 = t.rgba.chunks(4).map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2])).sum();
            means.push(sum as f64 / 3.0 / (t.rgba.len() / 4) as f64);
        }
        std::thread::sleep(std::time::Duration::from_millis(66));
    }
    means.sort_by(f64::total_cmp);
    let median = means[means.len() / 2];
    let flashes = means.iter().filter(|m| **m > median + 60.0).count();
    println!(
        "FLASHES samples={} different={} median={median:.0} max={:.0} flashes={flashes}",
        means.len(),
        pictures.len(),
        means.last().unwrap()
    );
}

fn shot(width: u32, seq: u32) -> Shot {
    Shot { thumb: Arc::new(Thumb { width, height: 1, rgba: Vec::new() }), seq, at: Instant::now() }
}

#[test]
fn each_size_keeps_its_own_picture_and_none_is_too_wide() {
    let mut p = Pictures::default();
    p.put(1920, 2, shot(480, 1));
    p.put(1920, 3, shot(240, 2));
    assert_eq!(p.pick(Some(480), true).map(|s| s.seq), Some(1));
    assert_eq!(p.pick(Some(320), true).map(|s| s.seq), Some(2), "level 3, 240 wide");
    assert_eq!(p.pick(Some(640), true).map(|s| s.seq), Some(1), "level 2's own picture");
    assert_eq!(p.pick(Some(200), true).map(|s| s.seq), None, "nothing narrow enough for a phone");
    assert_eq!(p.pick(Some(200), false).map(|s| s.seq), Some(2), "the desktop takes the newest");
    assert_eq!(p.pick(None, true).map(|s| s.seq), Some(2));
    p.put(1280, 1, shot(640, 3));
    assert_eq!(p.pick(Some(480), true).map(|s| s.seq), None, "the old size's pictures are gone");
}

#[test]
fn a_screenshot_is_the_whole_picture_or_nothing() {
    let mut p = Pictures::default();
    p.put(1920, 2, shot(480, 1));
    assert!(p.pick(Some(FULL_SIZE), true).is_none(), "a preview is no screenshot");
    p.put(1920, level_for(1920, FULL_SIZE), shot(1920, 2));
    p.put(1920, 2, shot(480, 3));
    assert_eq!(p.pick(Some(FULL_SIZE), true).map(|s| s.seq), Some(2));
    assert_eq!(p.pick(Some(640), true).map(|s| s.seq), Some(3));
}

#[cfg(windows)]
#[test]
fn an_old_screenshot_is_dropped_and_previews_stay() {
    let mut p = Pictures::default();
    p.put(1920, 0, shot(1920, 1));
    p.put(1920, 2, shot(480, 2));
    p.drop_old_screenshot(Instant::now());
    assert_eq!(p.by_level.len(), 2);
    p.drop_old_screenshot(Instant::now() + IDLE);
    assert_eq!(p.by_level.keys().copied().collect::<Vec<_>>(), [2]);
    let mut small = Pictures::default();
    small.put(400, 0, shot(400, 1));
    small.drop_old_screenshot(Instant::now() + IDLE);
    assert_eq!(small.by_level.len(), 1, "a small window's preview is its whole picture");
}

#[cfg(windows)]
#[test]
fn the_client_area_is_cut_out_of_the_frame() {
    let size = SizeInt32 { Width: 816, Height: 639 };
    let frame = RECT { left: 100, top: 50, right: 916, bottom: 689 };
    let client = RECT { left: 108, top: 81, right: 908, bottom: 681 };
    let b = client_box(frame, client, size);
    assert_eq!((b.left, b.top, b.right, b.bottom), (8, 31, 808, 631));
    let off = client_box(frame, RECT { left: 5000, top: 5000, right: 5100, bottom: 5100 }, size);
    assert_eq!((off.left, off.top, off.right, off.bottom), (0, 0, 816, 639), "the whole frame");
}

#[test]
fn halves_until_it_fits() {
    assert_eq!(level_for(400, 480), 0);
    assert_eq!(level_for(1020, 480), 2, "1020 → 510 → 255");
    assert_eq!(level_for(1920, 480), 2, "exactly 480");
    assert_eq!(level_for(3840, 160), 5);
    assert_eq!(level_for(1, 0), 0);
}
