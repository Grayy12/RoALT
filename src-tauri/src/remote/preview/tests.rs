use super::*;
use crate::remote::protocol::RemotePreviewTarget;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn flow_paces_by_fps_and_stops_at_the_in_flight_window() {
    let t0 = Instant::now();
    let mut f = Flow::default();
    assert_eq!(f.next_at(t0), t0);
    let mut now = t0;
    for seq in 1..=3 {
        assert!(f.next_at(now) <= now);
        f.tried(now, 30);
        f.sent(seq, true, now);
        now += ms(40);
    }
    assert_eq!(f.next_at(now), t0 + ACK_TIMEOUT);
    f.acked(2, now);
    assert!(f.next_at(now) <= now);
}

#[test]
fn flow_keeps_its_cadence_through_late_wakeups() {
    let t0 = Instant::now();
    let mut f = Flow::default();
    let mut now = t0;
    let mut tries = 0;
    while now < t0 + Duration::from_secs(1) {
        if f.next_at(now) <= now {
            f.tried(now, 30);
            f.acked(u32::MAX, now);
            tries += 1;
        }
        now += Duration::from_micros(15_625);
    }
    assert!((29..=31).contains(&tries), "{tries} tries in a second");
}

#[test]
fn flow_forgets_frames_the_relay_dropped() {
    let t0 = Instant::now();
    let mut f = Flow::default();
    f.tried(t0, 30);
    for seq in 1..=3 {
        f.sent(seq, true, t0);
    }
    let later = t0 + ACK_TIMEOUT;
    assert_eq!(f.next_at(later), t0 + ms(33));
}

#[test]
fn flow_backs_off_on_a_link_that_acks_two_seconds_late() {
    let t0 = Instant::now();
    let mut f = Flow::default();
    let mut acks: VecDeque<(Instant, u32)> = VecDeque::new();
    let (mut seq, mut late_pictures) = (0, 0);
    let mut now = t0;
    while now < t0 + Duration::from_secs(40) {
        while acks.front().is_some_and(|&(at, _)| at <= now) {
            let (_, s) = acks.pop_front().unwrap();
            f.acked(s, now);
        }
        if f.next_at(now) <= now {
            f.tried(now, 30);
            seq += 1;
            f.sent(seq, true, now);
            acks.push_back((now + Duration::from_secs(2), seq));
            if now >= t0 + Duration::from_secs(30) {
                late_pictures += 1;
            }
        }
        now += ms(10);
    }
    assert!(late_pictures < 30, "{late_pictures} pictures in 10 s at 2 s per ack");
}

#[test]
fn flow_slows_to_one_a_second_while_there_is_no_picture() {
    let t0 = Instant::now();
    let mut f = Flow::default();
    f.tried(t0, 30);
    f.sent(0, false, t0);
    assert_eq!(f.next_at(t0), t0 + IDLE_GAP);
    let back = t0 + IDLE_GAP;
    f.tried(back, 30);
    f.sent(5, true, back);
    assert_eq!(f.next_at(back), back + ms(33));
    assert_eq!(f.last_seq, 5);
}

#[test]
fn targets_are_clamped_and_kept_within_the_budget() {
    let target = |fps| RemotePreviewTarget { instance_id: "a".into(), max_w: 9999, fps };
    let mut one = vec![target(200)];
    clamp_targets(&mut one, &FULL);
    assert_eq!((one[0].max_w, one[0].fps), (640, 30));
    let mut many = vec![target(30); 12];
    clamp_targets(&mut many, &FULL);
    assert!(many.iter().map(|t| u32::from(t.fps)).sum::<u32>() <= FULL.viewer_fps);
    assert!(many.iter().all(|t| t.fps >= 1));
    let mut long =
        vec![RemotePreviewTarget { instance_id: "x".repeat(MAX_INSTANCE_ID + 1), max_w: 320, fps: 5 }, target(5)];
    clamp_targets(&mut long, &FULL);
    assert_eq!(long.len(), 1);
    assert_eq!(long[0].instance_id, "a");
}

#[test]
fn free_previews_are_small_slow_and_few() {
    let mut wanted: Vec<_> =
        (0..16).map(|n| RemotePreviewTarget { instance_id: n.to_string(), max_w: 640, fps: 30 }).collect();
    clamp_targets(&mut wanted, &FREE);
    assert_eq!(wanted.len(), 8);
    assert!(wanted.iter().all(|t| (t.max_w, t.fps) == (240, 1)));
    wanted.truncate(1);
    wanted[0].fps = 30;
    clamp_targets(&mut wanted, &FREE);
    assert_eq!(wanted[0].fps, 2);
}

pub fn noise(w: u32, h: u32) -> Vec<u8> {
    let mut x = 0x2545_F491_u32;
    (0..w * h * 4)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}

#[test]
fn a_jpeg_over_the_cap_is_made_smaller_or_not_sent() {
    let rgba = noise(320, 240);
    let full = encode_rgba_jpeg(320, 240, &rgba, 90).unwrap();
    let capped = capped_jpeg(320, 240, &rgba, 90, full.len() - 1).unwrap();
    assert!(capped.len() < full.len());
    assert_eq!(capped_jpeg(320, 240, &rgba, 90, 1000), None);
}

#[test]
fn viewers_of_one_picture_share_its_encoding() {
    let shot = |rgba: Vec<u8>| Shot {
        thumb: std::sync::Arc::new(window::Thumb { width: 32, height: 16, rgba }),
        seq: u32::MAX - 7,
        at: Instant::now(),
    };
    let first = jpeg_of(&shot([200u8, 10, 10, 255].repeat(32 * 16)), 60).unwrap();
    let again = jpeg_of(&shot([10u8, 200, 10, 255].repeat(32 * 16)), 60).unwrap();
    assert_eq!(first, again, "the same picture number is not encoded twice");
}

#[test]
fn all_viewers_together_stay_within_the_pc_budget() {
    assert_eq!(shared_fps(30, FULL.pc_fps, &FULL), 30);
    let total = 16 * 90;
    let shared: u32 = (0..16 * 3).map(|_| u32::from(shared_fps(30, total, &FULL))).sum();
    assert!(shared <= FULL.pc_fps, "{shared} a second");
    assert_eq!(shared_fps(1, 10_000, &FULL), 1);
}

#[test]
fn encodes_valid_jpeg_from_rgba() {
    let rgba = [32u8, 120, 220, 255].repeat(64 * 48);
    let jpg = encode_rgba_jpeg(64, 48, &rgba, 65).unwrap();
    assert!(jpg.len() > 100);
    assert_eq!(&jpg[..2], &[0xFF, 0xD8]);
    assert_eq!(&jpg[jpg.len() - 2..], &[0xFF, 0xD9]);
}
