use std::sync::atomic::Ordering;
use std::sync::{Mutex, MutexGuard};

use tauri::{AppHandle, Manager};

use super::{Tracker, client_of};
use crate::instances::process;
use crate::instances::window;
use crate::model::{InstanceState, WindowLayout};

type Place = (String, u32, window::Rect, Option<(u32, u32)>);

pub fn frame_size(pids: impl IntoIterator<Item = u32>) -> (i32, i32) {
    static LAST_FRAME: Mutex<Option<(i32, i32)>> = Mutex::new(None);
    let mut last = LAST_FRAME.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(f) = pids.into_iter().find_map(window::frame_of) {
        *last = Some(f);
    }
    *last.get_or_insert_with(window::default_frame)
}

pub fn layout_area(app: &AppHandle, monitor: &str) -> Option<window::Rect> {
    let picked = (!monitor.is_empty())
        .then(|| app.available_monitors().ok())
        .flatten()
        .and_then(|list| list.into_iter().find(|m| m.name().is_some_and(|n| n == monitor)));
    let m = picked
        .or_else(|| app.primary_monitor().ok().flatten())
        .or_else(|| app.get_webview_window("main")?.current_monitor().ok().flatten())?;
    let a = m.work_area();
    let scale = if cfg!(target_os = "macos") { m.scale_factor() } else { 1.0 };
    Some(scaled_down((a.position.x, a.position.y, a.size.width as i32, a.size.height as i32), scale))
}

pub(super) fn scaled_down((x, y, w, h): window::Rect, scale: f64) -> window::Rect {
    let d = |v: i32| (f64::from(v) / scale).round() as i32;
    (d(x), d(y), d(w), d(h))
}

pub(super) fn plan_layout(
    app: &AppHandle,
    s: &crate::App,
    v: &crate::model::Settings,
    arrived: Option<(&str, u32, i64)>,
) -> (Vec<Place>, usize) {
    let layout = v.window_layout;
    if layout != WindowLayout::Fit {
        s.tracker.fit_n.store(0, Ordering::Relaxed);
    }
    let round = s.tracker.layout_gen.load(Ordering::Relaxed);
    let Some(area) = (layout != WindowLayout::Off).then(|| layout_area(app, &v.launch_monitor)).flatten() else {
        return (Vec::new(), round);
    };
    let visible = |pid| matches!(process::main_window(pid), Some((_, false)));
    let mut list: Vec<(String, u32, usize)> = arrived
        .map(|(id, pid, account)| (id.to_owned(), pid, s.tracker.slot_of(account).0))
        .filter(|c| visible(c.1))
        .into_iter()
        .collect();
    let n = s.tracker.slots().len();
    let mut round = round;
    if layout == WindowLayout::Fit && s.tracker.fit_n.swap(n, Ordering::Relaxed) != n {
        round = s.tracker.layout_gen.fetch_add(1, Ordering::Relaxed) + 1;
        let first = arrived.map(|a| a.0.to_owned());
        let played = crate::instances::limits::played(s);
        list.extend(
            s.tracker
                .slotted()
                .into_iter()
                .filter(|o| Some(&o.0) != first.as_ref() && !played.contains(&o.3) && visible(o.1))
                .map(|(id, pid, slot, _)| (id, pid, slot)),
        );
    }
    let frame = frame_size(list.iter().map(|c| c.1));
    let micro = (v.micro_width, v.micro_height);
    let places = list
        .into_iter()
        .filter_map(|(id, pid, slot)| {
            window::slot_rect(layout, slot, n, area, frame, micro).map(|(r, small)| (id, pid, r, small))
        })
        .collect();
    (places, round)
}

pub(super) fn do_places(app: &AppHandle, places: Vec<Place>, keep: usize, round: usize) {
    let s = app.state::<crate::App>();
    for (i, (id, pid, rect, small)) in places.into_iter().enumerate() {
        if i >= keep && s.tracker.layout_gen.load(Ordering::Relaxed) != round {
            break;
        }
        match window::place(&id, pid, rect, small) {
            Ok(()) => {
                s.tracker.set_micro(&id, small);
            }
            Err(e) => log::debug!("instance {id}: not placed in the window layout: {e}"),
        }
    }
}

pub fn layout_batch_done(app: &AppHandle) {
    let s = app.state::<crate::App>();
    s.tracker.end_batch_slots();
    let Ok(v) = s.db.settings() else { return };
    let (places, round) = plan_layout(app, &s, &v, None);
    if !places.is_empty() {
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || do_places(&app, places, 0, round));
    }
}

pub fn reserve(slots: &mut Vec<i64>, accounts: &[i64], live: &dyn Fn(i64) -> bool) {
    let free = |a: i64| !live(a) && !accounts.contains(&a);
    for &a in accounts {
        if slots.contains(&a) {
            continue;
        }
        match slots.iter().position(|&s| free(s)) {
            Some(i) => slots[i] = a,
            None => slots.push(a),
        }
    }
    while slots.last().is_some_and(|&s| free(s)) {
        slots.pop();
    }
}

impl Tracker {
    pub(super) fn persist_spots(&self, db: &crate::storage::Db) {
        if !self.keep_spots.load(Ordering::Relaxed) {
            return;
        }
        let now = self.slots().clone();
        let mut last = self.spots_saved.lock().unwrap_or_else(|e| e.into_inner());
        if *last == now {
            return;
        }
        let json = serde_json::to_string(&now).unwrap_or_default();
        match db.set_setting_value(SPOTS_KEY, Some(&json)) {
            Ok(()) => *last = now,
            Err(e) => log::warn!("could not save the layout spots: {e}"),
        }
    }

    pub(super) fn slots(&self) -> MutexGuard<'_, Vec<i64>> {
        self.slots.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn reserve_slots(&self, accounts: &[i64], batch: bool) {
        let pending = {
            let mut p = self.slots_pending.lock().unwrap_or_else(|e| e.into_inner());
            if batch {
                *p = accounts.to_vec();
            }
            p.clone()
        };
        let live = self.slot_holders(pending);
        let keep = self.keep_spots.load(Ordering::Relaxed);
        reserve(&mut self.slots(), accounts, &|a| keep || live.contains(&a));
    }

    fn slot_holders(&self, pending: Vec<i64>) -> Vec<i64> {
        let mut live: Vec<i64> = self.entries().iter().filter(|e| e.live()).map(|e| e.inst.account_id).collect();
        live.extend(pending);
        live
    }

    pub fn preview_slots(&self, accounts: &[i64]) -> (Vec<i64>, Vec<i64>) {
        let live = self.slot_holders(self.pending_slots());
        let keep = self.keep_spots.load(Ordering::Relaxed);
        let mut slots = self.slots().clone();
        reserve(&mut slots, accounts, &|a| keep || live.contains(&a));
        (slots, self.slot_holders(Vec::new()))
    }

    pub fn pending_slots(&self) -> Vec<i64> {
        self.slots_pending.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn end_batch_slots(&self) {
        self.slots_pending.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.reserve_slots(&[], false);
    }

    pub fn set_slots(&self, mut accounts: Vec<i64>, fit: bool) {
        if self.keep_spots.load(Ordering::Relaxed) {
            let rest: Vec<i64> = self.slots().iter().copied().filter(|a| !accounts.contains(a)).collect();
            accounts.extend(rest);
        }
        self.fit_n.store(if fit { accounts.len() } else { 0 }, Ordering::Relaxed);
        *self.slots() = accounts;
    }

    pub fn keep_spots(&self, on: bool, saved: Option<Vec<i64>>) {
        self.keep_spots.store(on, Ordering::Relaxed);
        *self.spots_saved.lock().unwrap_or_else(|e| e.into_inner()) = saved.clone().unwrap_or_default();
        if let Some(saved) = saved {
            reserve(&mut self.slots(), &saved, &|_| true);
        }
    }

    pub fn slot_of(&self, account: i64) -> (usize, usize) {
        if !self.slots().contains(&account) {
            self.reserve_slots(&[account], false);
        }
        let s = self.slots();
        (s.iter().position(|&a| a == account).unwrap_or(s.len()), s.len())
    }

    pub fn slotted(&self) -> Vec<(String, u32, usize, i64)> {
        let slots = self.slots().clone();
        self.entries()
            .iter()
            .filter(|e| {
                (e.inst.state.arrived() || e.inst.state == InstanceState::Disconnected) && e.window_seen && !e.inst.held
            })
            .filter_map(|e| {
                Some((
                    e.inst.id.clone(),
                    client_of(e)?.0,
                    slots.iter().position(|&a| a == e.inst.account_id)?,
                    e.inst.account_id,
                ))
            })
            .collect()
    }

    pub fn set_micro(&self, id: &str, small: Option<(u32, u32)>) -> bool {
        let mut entries = self.entries();
        let Some(e) = entries.iter_mut().find(|e| e.inst.id == id && e.inst.state != InstanceState::Exited) else {
            return false;
        };
        (e.inst.micro, e.inst.micro_size) = (small.is_some(), small);
        true
    }
}

pub const SPOTS_KEY: &str = "layout_spots";

pub fn saved_spots(db: &crate::storage::Db) -> Vec<i64> {
    let spots: Vec<i64> =
        db.setting_value(SPOTS_KEY).ok().flatten().and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
    let accounts = db.accounts().unwrap_or_default();
    spots.into_iter().filter(|id| accounts.iter().any(|a| a.id == *id)).collect()
}
