#[cfg(test)]
pub(super) mod tests;

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use jpeg_encoder::{ColorType, Encoder};

use crate::instances::window::{self, Shot};

pub struct Limits {
    pub max_w: u32,
    pub fps: u8,
    pub pictures: usize,
    pub viewer_fps: u32,
    pub pc_fps: u32,
}

pub const FULL: Limits = Limits { max_w: 640, fps: 30, pictures: 16, viewer_fps: 90, pc_fps: 120 };
pub const FREE: Limits = Limits { max_w: 240, fps: 2, pictures: 8, viewer_fps: 8, pc_fps: 8 };

const IN_FLIGHT: usize = 3;
const ACK_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_ACK_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_BACKOFF: u32 = 4;
const SENT_KEPT: usize = 16;
const IDLE_GAP: Duration = Duration::from_secs(1);
pub const MAX_JPEG: usize = 200 * 1024;
const ENCODED_KEPT: usize = 32;
pub const MAX_INSTANCE_ID: usize = 64;

#[derive(Default)]
pub struct Flow {
    pub last_seq: u32,
    due: Option<Instant>,
    in_flight: VecDeque<(u32, Instant)>,
    sent_at: VecDeque<(u32, Instant)>,
    rtt: Option<Duration>,
    backoff: u32,
}

impl Flow {
    fn ack_timeout(&self) -> Duration {
        self.rtt.map_or(ACK_TIMEOUT, |rtt| (rtt * 2).clamp(ACK_TIMEOUT, MAX_ACK_TIMEOUT))
    }

    fn window(&self) -> usize {
        (IN_FLIGHT >> self.backoff).max(1)
    }

    fn expire(&mut self, now: Instant) {
        let timeout = self.ack_timeout();
        let before = self.in_flight.len();
        while self.in_flight.front().is_some_and(|&(_, at)| now.duration_since(at) >= timeout) {
            self.in_flight.pop_front();
        }
        if self.in_flight.len() < before {
            self.backoff = (self.backoff + 1).min(MAX_BACKOFF);
        }
    }

    pub fn next_at(&mut self, now: Instant) -> Instant {
        self.expire(now);
        let paced = self.due.unwrap_or(now);
        match self.in_flight.front() {
            Some(&(_, oldest)) if self.in_flight.len() >= self.window() => paced.max(oldest + self.ack_timeout()),
            _ => paced,
        }
    }

    pub fn tried(&mut self, now: Instant, fps: u8) {
        let gap = Duration::from_millis((1000 << self.backoff) / u64::from(fps.max(1)));
        let on_time = self.due.filter(|&due| now.saturating_duration_since(due) < gap).unwrap_or(now);
        self.due = Some(on_time + gap);
    }

    pub fn sent(&mut self, seq: u32, picture: bool, now: Instant) {
        if picture {
            self.last_seq = seq;
            self.in_flight.push_back((seq, now));
            if self.sent_at.len() >= SENT_KEPT {
                self.sent_at.pop_front();
            }
            self.sent_at.push_back((seq, now));
        } else {
            self.due = Some(now + IDLE_GAP);
        }
    }

    pub fn acked(&mut self, seq: u32, now: Instant) {
        let Some(&(_, sent)) = self.sent_at.iter().rfind(|&&(s, _)| s <= seq) else { return };
        let sample = now.saturating_duration_since(sent);
        self.rtt = Some(self.rtt.map_or(sample, |rtt| (rtt * 7 + sample) / 8));
        self.backoff = self.backoff.saturating_sub(1);
        self.in_flight.retain(|&(s, _)| s > seq);
    }
}

pub fn clamp_targets(targets: &mut Vec<super::protocol::RemotePreviewTarget>, limits: &Limits) {
    targets.retain(|t| t.instance_id.len() <= MAX_INSTANCE_ID);
    targets.truncate(limits.pictures);
    for t in targets.iter_mut() {
        t.max_w = t.max_w.clamp(160, limits.max_w);
        t.fps = t.fps.clamp(1, limits.fps);
    }
    let total: u32 = targets.iter().map(|t| u32::from(t.fps)).sum();
    if total > limits.viewer_fps {
        for t in targets.iter_mut() {
            t.fps = u8::try_from((u32::from(t.fps) * limits.viewer_fps / total).max(1)).unwrap_or(1);
        }
    }
}

pub fn shared_fps(fps: u8, total: u32, limits: &Limits) -> u8 {
    if total <= limits.pc_fps {
        return fps;
    }
    u8::try_from((u32::from(fps) * limits.pc_fps / total).max(1)).unwrap_or(1)
}

type Grab = (u32, u32, u8, Option<Vec<u8>>);

#[derive(Default)]
pub struct Batch {
    grabbed: HashMap<(Option<u32>, u32, bool), Grab>,
}

impl Batch {
    pub fn grab(&mut self, pid: Option<u32>, max_w: u32, fps: u8, last_seq: u32) -> Grab {
        let key = (pid, max_w.clamp(160, 640), fps >= 10);
        let (seq, age_ms, status, jpeg) =
            self.grabbed.entry(key).or_insert_with(|| grab_jpeg(pid, max_w, fps, 0)).clone();
        (seq, age_ms, status, if seq == last_seq { None } else { jpeg })
    }
}

pub fn encode_rgba_jpeg(width: u32, height: u32, rgba: &[u8], quality: u8) -> Option<Vec<u8>> {
    let w = u16::try_from(width).ok()?;
    let h = u16::try_from(height).ok()?;
    if w == 0 || h == 0 || rgba.len() < (width as usize) * (height as usize) * 4 {
        return None;
    }
    let mut out = Vec::with_capacity(16 * 1024);
    let encoder = Encoder::new(&mut out, quality.clamp(35, 90));
    encoder.encode(rgba, w, h, ColorType::Rgba).ok()?;
    Some(out)
}

fn capped_jpeg(width: u32, height: u32, rgba: &[u8], quality: u8, cap: usize) -> Option<Vec<u8>> {
    std::iter::once(quality)
        .chain([45, 35])
        .filter(|&q| q <= quality)
        .find_map(|q| encode_rgba_jpeg(width, height, rgba, q).filter(|j| j.len() <= cap))
}

pub(crate) fn jpeg_of(shot: &Shot, quality: u8) -> Option<Vec<u8>> {
    type BySeqAndQuality = VecDeque<((u32, u8), Option<Vec<u8>>)>;
    static ENCODED: Mutex<BySeqAndQuality> = Mutex::new(VecDeque::new());
    let key = (shot.seq, quality);
    let cache = || ENCODED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((_, jpeg)) = cache().iter().find(|(k, _)| *k == key) {
        return jpeg.clone();
    }
    let jpeg = capped_jpeg(shot.thumb.width, shot.thumb.height, &shot.thumb.rgba, quality, MAX_JPEG);
    let mut kept = cache();
    if kept.len() >= ENCODED_KEPT {
        kept.pop_front();
    }
    kept.push_back((key, jpeg.clone()));
    jpeg
}

pub fn grab_jpeg(pid: Option<u32>, max_w: u32, fps: u8, last_seq: u32) -> (u32, u32, u8, Option<Vec<u8>>) {
    let clamped_w = max_w.clamp(160, 640);
    let preview = window::preview(pid, Some(clamped_w), true);
    let status = preview.status as u8;
    let Some(shot) = preview.shot else {
        return (0, 0, status, None);
    };
    let age_ms = u32::try_from(shot.at.elapsed().as_millis()).unwrap_or(u32::MAX);
    if shot.seq == last_seq || shot.thumb.width > clamped_w {
        return (shot.seq, age_ms, status, None);
    }
    let quality = match (clamped_w >= 480, fps >= 10) {
        (true, false) => 74,
        (false, false) => 64,
        (true, true) => 62,
        (false, true) => 52,
    };
    (shot.seq, age_ms, status, jpeg_of(&shot, quality))
}
