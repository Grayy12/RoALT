use std::net::IpAddr;
use std::sync::PoisonError;
use std::time::Instant;

use dashmap::DashMap;
use dashmap::mapref::entry::Entry;
use uuid::Uuid;

use super::protocol::{ServerMsg, err};
use super::{
    CodeOwner, Conn, Flow, MANUAL_MISS_MAX, MANUAL_MISS_SHARE, MANUAL_MISS_WINDOW, MAX_PAIR_DATA, PAIR_CONFIRM,
    PAIR_RATE_WINDOW, PAIR_TTL, PairRoom, RelayState, Role,
};

const PAIR_RATE_MAX: u32 = 30;
pub(super) const PAIR_RATE_MAX_V6_48: u32 = 60;
const MAX_ROOM_JOINS: u8 = 4;

impl RelayState {
    pub(super) fn check_pair_rate(&self, ip: IpAddr, prefix: Option<IpAddr>) -> bool {
        count_pair_try(&self.pair_rate, ip, PAIR_RATE_MAX)
            && prefix.is_none_or(|prefix| count_pair_try(&self.pair_rate_v6_48, prefix, PAIR_RATE_MAX_V6_48))
    }

    pub(super) fn manual_guesses_left(&self, net: IpAddr) -> bool {
        let mut window = self.manual_misses.lock().unwrap_or_else(PoisonError::into_inner);
        if window.0.elapsed() >= MANUAL_MISS_WINDOW {
            *window = (Instant::now(), 0);
        }
        let net_misses =
            self.manual_misses_by_net.get(&net).filter(|e| e.0.elapsed() < MANUAL_MISS_WINDOW).map_or(0, |e| e.1);
        net_misses < MANUAL_MISS_MAX / MANUAL_MISS_SHARE && (window.1 < MANUAL_MISS_MAX || net_misses == 0)
    }

    pub(super) fn note_manual_miss(&self, net: IpAddr) {
        let mut window = self.manual_misses.lock().unwrap_or_else(PoisonError::into_inner);
        window.1 = window.1.saturating_add(1);
        drop(window);
        let now = Instant::now();
        let mut entry = self.manual_misses_by_net.entry(net).or_insert((now, 0));
        if now.duration_since(entry.0) >= MANUAL_MISS_WINDOW {
            *entry = (now, 0);
        }
        entry.1 = entry.1.saturating_add(1);
    }
}

fn count_pair_try(map: &DashMap<IpAddr, (Instant, u32)>, key: IpAddr, max: u32) -> bool {
    let now = Instant::now();
    let mut entry = map.entry(key).or_insert((now, 0));
    if now.duration_since(entry.0) >= PAIR_RATE_WINDOW {
        *entry = (now, 1);
        true
    } else if entry.1 < max {
        entry.1 += 1;
        true
    } else {
        false
    }
}

pub(super) fn sanitize_pair_id(raw: &str) -> Option<String> {
    let s = raw.trim().to_ascii_lowercase();
    ((16..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())).then_some(s)
}

pub(super) fn sanitize_manual_code(raw: &str) -> Option<String> {
    let s: String = raw.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_uppercase()).collect();
    if (6..=12).contains(&s.len()) { Some(s) } else { None }
}

impl Conn {
    pub(super) fn pair_open(&mut self, state: &RelayState, pair_id: &str, manual_code: Option<&str>) -> Flow {
        let Role::Pc { pc_id } = self.role else {
            self.outbox.json(&err("not_pc"));
            return Flow::Continue;
        };
        let Some(pair_id) = sanitize_pair_id(pair_id) else {
            self.outbox.json(&ServerMsg::PairErr { code: "bad_pair_id" });
            return Flow::Continue;
        };
        if let Some(previous) = self.open_pair.take() {
            remove_owned_pair_room(state, &previous, self.id);
        }
        let manual = manual_code.and_then(sanitize_manual_code);
        if open_pair_room(state, pc_id, self.id, &pair_id, manual) {
            self.outbox.json(&ServerMsg::PairOpened { pair_id: &pair_id });
            self.open_pair = Some(pair_id);
        } else {
            self.outbox.json(&ServerMsg::Err { code: "pair_taken", pair_id: Some(&pair_id), min: None });
        }
        Flow::Continue
    }

    pub(super) fn pair_join(&mut self, state: &RelayState, pair_id: &str, data: &str, proto: Option<u32>) -> Flow {
        if matches!(self.role, Role::Pc { .. }) {
            self.outbox.json(&err("wrong_role"));
            return Flow::Continue;
        }
        if !self.proto_ok(proto) {
            return Flow::Close;
        }
        if data.len() > MAX_PAIR_DATA {
            self.outbox.notice("frame_too_large");
            return Flow::Continue;
        }
        let (found, manual) = lookup_pair(state, pair_id);
        let rejoin =
            found.as_ref().is_some_and(|id| state.pair_rooms.get(id).is_some_and(|r| r.viewer_id == Some(self.id)));
        if rejoin && !self.control_allowed() {
            return Flow::Continue;
        }
        if !rejoin && (!state.check_pair_rate(self.ip, self.prefix) || (manual && !state.manual_guesses_left(self.net)))
        {
            self.outbox.json(&ServerMsg::PairErr { code: "rate_limited" });
            return Flow::Close;
        }
        self.ensure_viewer(state);

        let Some(room_id) = found else {
            if manual {
                state.note_manual_miss(self.net);
            }
            self.outbox.json(&ServerMsg::PairErr { code: "not_found" });
            return Flow::Continue;
        };
        let (pc_id, contended) = {
            let Some(mut room) = state.pair_rooms.get_mut(&room_id) else {
                self.outbox.json(&ServerMsg::PairErr { code: "not_found" });
                return Flow::Continue;
            };
            if room.expires_at <= Instant::now() {
                drop(room);
                remove_pair_room(state, &room_id);
                self.outbox.json(&ServerMsg::PairErr { code: "expired" });
                return Flow::Continue;
            }
            let contended = room.viewer_id.is_some_and(|v| v != self.id);
            if !contended {
                if room.viewer_id.is_none() {
                    room.joins = 0;
                }
                if room.joins >= MAX_ROOM_JOINS {
                    drop(room);
                    self.outbox.json(&ServerMsg::PairErr { code: "busy" });
                    return Flow::Continue;
                }
                room.joins += 1;
                room.viewer_id = Some(self.id);
            }
            (room.pc_id, contended)
        };
        if !contended {
            self.joined_rooms.retain(|id| state.pair_rooms.contains_key(id));
            self.joined_rooms.insert(room_id.clone());
        }

        match state.pcs.get(&pc_id).map(|pc| pc.outbox.clone()) {
            Some(pc_out) => pc_out.payload(&ServerMsg::PairJoined { pair_id: &room_id, viewer_id: self.id, data }),
            None => self.outbox.json(&ServerMsg::PairErr { code: "not_found" }),
        }
        if contended {
            self.outbox.json(&ServerMsg::PairErr { code: "busy" });
        }
        Flow::Continue
    }
}

fn lookup_pair(state: &RelayState, raw: &str) -> (Option<String>, bool) {
    if let Some(id) = sanitize_pair_id(raw) {
        return (state.pair_rooms.contains_key(&id).then_some(id), false);
    }
    let code = sanitize_manual_code(raw);
    (code.as_ref().and_then(|code| state.manual_codes.get(code).map(|o| o.pair_id.clone())), code.is_some())
}

pub(super) fn open_pair_room(
    state: &RelayState,
    pc_id: Uuid,
    conn_id: Uuid,
    pair_id: &str,
    manual: Option<String>,
) -> bool {
    let opened = Instant::now();
    let room = PairRoom {
        pc_id,
        pc_conn_id: conn_id,
        manual_code: manual.clone(),
        opened,
        expires_at: opened + PAIR_TTL,
        viewer_id: None,
        joins: 0,
    };
    let replaced = match state.pair_rooms.entry(pair_id.to_owned()) {
        Entry::Occupied(mut e) => {
            if e.get().pc_id != pc_id {
                return false;
            }
            Some(e.insert(room))
        }
        Entry::Vacant(e) => {
            e.insert(room);
            None
        }
    };
    if let Some(old) = replaced {
        room_closed(state, pair_id, old);
    }
    let Some(code) = manual else {
        return true;
    };
    let claimed = match state.manual_codes.entry(code) {
        Entry::Occupied(mut e) => {
            let owner = e.get();
            let held_by_other =
                owner.pc_id != pc_id && state.pair_rooms.get(&owner.pair_id).is_some_and(|r| r.pc_id == owner.pc_id);
            if !held_by_other {
                e.insert(CodeOwner { pair_id: pair_id.to_owned(), pc_id });
            }
            !held_by_other
        }
        Entry::Vacant(e) => {
            e.insert(CodeOwner { pair_id: pair_id.to_owned(), pc_id });
            true
        }
    };
    if !claimed {
        state.pair_rooms.remove_if(pair_id, |_, r| r.pc_conn_id == conn_id);
    }
    claimed
}

pub(super) fn extend_pair_room(state: &RelayState, pair_id: &str, conn_id: Uuid) -> bool {
    let now = Instant::now();
    let Some(mut room) = state
        .pair_rooms
        .get_mut(pair_id)
        .filter(|r| r.pc_conn_id == conn_id && r.viewer_id.is_some() && r.expires_at > now)
    else {
        return false;
    };
    let latest = room.opened + PAIR_TTL + PAIR_CONFIRM;
    room.expires_at = room.expires_at.max(now + PAIR_CONFIRM).min(latest);
    true
}

fn release_code(state: &RelayState, pair_id: &str, code: Option<String>) {
    if let Some(code) = code {
        state.manual_codes.remove_if(&code, |_, owner| owner.pair_id == pair_id);
    }
}

pub(super) fn room_closed(state: &RelayState, pair_id: &str, room: PairRoom) {
    release_code(state, pair_id, room.manual_code);
    if let Some(viewer_out) = room.viewer_id.and_then(|v| state.viewers.get(&v).map(|v| v.outbox.clone())) {
        viewer_out.json(&ServerMsg::PairErr { code: "closed" });
        viewer_out.lanes.purpose.notify_one();
    }
}

fn remove_pair_room(state: &RelayState, pair_id: &str) {
    if let Some((_, room)) = state.pair_rooms.remove(pair_id) {
        room_closed(state, pair_id, room);
    }
}

pub(super) fn remove_owned_pair_room(state: &RelayState, pair_id: &str, conn_id: Uuid) {
    if let Some((_, room)) = state.pair_rooms.remove_if(pair_id, |_, r| r.pc_conn_id == conn_id) {
        room_closed(state, pair_id, room);
    }
}
