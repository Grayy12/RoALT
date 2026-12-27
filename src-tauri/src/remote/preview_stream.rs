use std::collections::HashMap;
use std::time::Instant;

use tauri::{AppHandle, Manager};
use uuid::Uuid;

use super::outbound::Outbound;
use super::{ViewerSession, emit_changed, fits_frame, preview, preview_limits, wrap_binary};
use crate::App;
use crate::remote::protocol::encode_preview_frame;

pub(super) fn publish_watching(app: &AppHandle, sessions: &HashMap<Uuid, ViewerSession>) {
    let n = u32::try_from(sessions.values().filter(|s| !s.previews.is_empty()).count()).unwrap_or(u32::MAX);
    let s = app.state::<App>();
    let changed = std::mem::replace(&mut s.remote.lock().watching, n) != n;
    if changed {
        emit_changed(app);
        crate::tray::refresh(app);
    }
}

pub(super) fn next_preview_at(sessions: &mut HashMap<Uuid, ViewerSession>) -> Option<Instant> {
    let now = Instant::now();
    let mut soonest: Option<Instant> = None;
    for sess in sessions.values_mut().filter(|s| s.confirmed) {
        for target in &sess.previews {
            let at = match sess.preview_flows.get_mut(&target.instance_id) {
                Some(flow) => flow.next_at(now),
                None => sess.preview_flows.entry(target.instance_id.clone()).or_default().next_at(now),
            };
            soonest = Some(soonest.map_or(at, |s| s.min(at)));
        }
    }
    soonest
}

type PreviewJob = (Uuid, String, Option<u32>, u32, u8, u32);
pub(super) type EncodedPreview = (Uuid, String, u32, bool, Vec<u8>);

pub(super) fn due_previews(app: &AppHandle, sessions: &mut HashMap<Uuid, ViewerSession>) -> Vec<PreviewJob> {
    let now = Instant::now();
    let limits = preview_limits(app.state::<App>().remote.plan());
    let total: u32 =
        sessions.values().filter(|s| s.confirmed).flat_map(|s| &s.previews).map(|t| u32::from(t.fps)).sum();
    let mut work = Vec::new();
    for (vid, sess) in sessions.iter_mut() {
        if !sess.confirmed {
            continue;
        }
        for target in &sess.previews {
            let flow = sess.preview_flows.entry(target.instance_id.clone()).or_default();
            if flow.next_at(now) > now {
                continue;
            }
            let fps = preview::shared_fps(target.fps, total, limits);
            flow.tried(now, fps);
            let pid = app.state::<App>().tracker.window_pid(&target.instance_id);
            work.push((*vid, target.instance_id.clone(), pid, target.max_w, fps, flow.last_seq));
        }
    }
    work
}

pub(super) fn encode_previews(jobs: Vec<PreviewJob>) -> Vec<EncodedPreview> {
    let mut batch = preview::Batch::default();
    jobs.into_iter()
        .filter_map(|(vid, id, pid, max_w, fps, last_seq)| {
            let (seq, age_ms, status, jpeg) = batch.grab(pid, max_w, fps, last_seq);
            let jpeg = match jpeg {
                Some(j) if j.len() > preview::MAX_JPEG => return None,
                Some(j) => j,
                None if status != crate::instances::window::Status::Live as u8 => Vec::new(),
                None => return None,
            };
            encode_preview_frame(&id, seq, age_ms, status, &jpeg).map(|frame| (vid, id, seq, !jpeg.is_empty(), frame))
        })
        .collect()
}

pub(super) fn send_previews(out: &Outbound, sessions: &mut HashMap<Uuid, ViewerSession>, frames: Vec<EncodedPreview>) {
    let sent_at = Instant::now();
    for (vid, id, seq, picture, pt) in frames {
        if let Some(sess) = sessions.get_mut(&vid)
            && sess.previews.iter().any(|t| t.instance_id == id)
            && let Some(cipher) = sess.cipher.as_mut()
            && fits_frame(pt.len())
            && let Ok(ct) = cipher.seal(&pt)
            && out.offer(wrap_binary(vid, &ct))
        {
            sess.preview_flows.entry(id).or_default().sent(seq, picture, sent_at);
        }
    }
}
