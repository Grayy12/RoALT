use std::collections::HashMap;
use std::sync::{MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::Deserialize;
use uuid::Uuid;

use super::protocol::{ServerMsg, err, sha256_hex};
use super::{
    Attached, Conn, Flow, MAX_SOCKETS_PER_TOKEN, MAX_SUBSCRIPTIONS, MAX_VIEWERS_PER_PC, Outbox, RelayState, Role,
    Subscription,
};

const MAX_REFUSED_REPLIES: usize = 64;
pub(super) const MAX_REFUSALS: usize = 4 * MAX_SUBSCRIPTIONS;

#[derive(Deserialize)]
struct SubItem {
    #[serde(rename = "pcId")]
    pc_id: Uuid,
    #[serde(rename = "deviceId")]
    device_id: Uuid,
    #[serde(rename = "roomToken")]
    room_token: String,
    #[serde(default)]
    restart: bool,
}

impl Conn {
    pub(super) fn subscribe(&mut self, state: &RelayState, items: Vec<serde_json::Value>, proto: Option<u32>) -> Flow {
        if matches!(self.role, Role::Pc { .. }) {
            self.outbox.json(&err("wrong_role"));
            return Flow::Continue;
        }
        if !self.proto_ok(proto) {
            return Flow::Close;
        }
        self.ensure_viewer(state);

        let (order, mut subs, refused) = parse_subscriptions(items);
        let outranks = |ahead: Uuid, behind: Uuid| order.iter().find(|id| [ahead, behind].contains(id)) == Some(&ahead);
        let mut old = Vec::new();
        if let Some(mut v) = state.viewers.get_mut(&self.id) {
            for (pc_id, sub) in &mut subs {
                if let Some(kept) = v.subscriptions.get(pc_id) {
                    sub.since = kept.since;
                    sub.kicked = kept.kicked && kept.token_hash == sub.token_hash && !sub.restart;
                }
            }
            old = v.subscriptions.keys().copied().collect();
            v.subscriptions = subs.clone();
        }
        for pc_id in old {
            if !subs.contains_key(&pc_id) {
                unindex_subscriber(state, pc_id, self.id);
                detach_viewer_from_pc(state, self.id, pc_id);
            }
        }

        let mut switched_away = Vec::new();
        for &pc_id in &order {
            let sub = &subs[&pc_id];
            state.subscribers.entry(pc_id).or_default().insert(self.id);
            if sub.kicked {
                self.outbox.about(pc_id, &ServerMsg::PcOffline { pc_id });
                continue;
            }
            let mut attach = try_attach(state, pc_id, self.id, sub);
            while let Attach::NeedsPlus { watching } = attach
                && outranks(pc_id, watching)
            {
                if let Some(pc_out) = take_attached(state, self.id, watching) {
                    pc_out.about(self.id, &ServerMsg::ViewerLeft { viewer_id: self.id });
                    switched_away.push(watching);
                }
                attach = try_attach(state, pc_id, self.id, sub);
            }
            match attach {
                Attach::New { pc_out, evicted } => {
                    clear_refusal(state, pc_id, self.id);
                    evict(state, pc_id, &pc_out, evicted);
                    announce(&self.outbox, &pc_out, pc_id, self.id, sub);
                }
                Attach::Already(pc_out) => {
                    clear_refusal(state, pc_id, self.id);
                    if sub.restart {
                        announce(&self.outbox, &pc_out, pc_id, self.id, sub);
                    }
                }
                Attach::Full => self.outbox.about(pc_id, &ServerMsg::PcErr { pc_id, code: "full" }),
                Attach::NeedsPlus { .. } => {
                    clear_refusal(state, pc_id, self.id);
                    self.outbox.about(pc_id, &ServerMsg::PcErr { pc_id, code: "plus_required" });
                }
                Attach::Dropped(pc_out) => {
                    self.outbox.about(pc_id, &ServerMsg::PcOffline { pc_id });
                    pc_out.about(self.id, &ServerMsg::ViewerLeft { viewer_id: self.id });
                    admit_waiting(state, pc_id);
                }
                Attach::Refused { unauthorized } => {
                    if unauthorized && note_refusal(state, pc_id, self.id) >= state.config.stale_subscription {
                        unindex_subscriber(state, pc_id, self.id);
                    }
                    self.outbox.about(pc_id, &ServerMsg::PcOffline { pc_id });
                }
            }
        }
        for pc_id in switched_away {
            admit_waiting(state, pc_id);
        }
        for pc_id in refused.into_iter().take(MAX_REFUSED_REPLIES) {
            self.outbox.json(&ServerMsg::PcErr { pc_id, code: "too_many" });
        }
        Flow::Continue
    }
}

pub(super) fn parse_subscriptions(
    items: Vec<serde_json::Value>,
) -> (Vec<Uuid>, HashMap<Uuid, Subscription>, Vec<Uuid>) {
    let mut order = Vec::new();
    let mut subs = HashMap::new();
    let mut refused = Vec::new();
    for item in items {
        let Ok(item) = serde_json::from_value::<SubItem>(item) else {
            continue;
        };
        if subs.contains_key(&item.pc_id) || refused.contains(&item.pc_id) {
            continue;
        }
        if subs.len() >= MAX_SUBSCRIPTIONS {
            refused.push(item.pc_id);
            continue;
        }
        order.push(item.pc_id);
        subs.insert(
            item.pc_id,
            Subscription {
                device_id: item.device_id,
                token_hash: sha256_hex(&item.room_token),
                since: Instant::now(),
                kicked: false,
                restart: item.restart,
            },
        );
    }
    (order, subs, refused)
}

enum Attach {
    New { pc_out: Outbox, evicted: Option<Uuid> },
    Already(Outbox),
    Full,
    NeedsPlus { watching: Uuid },
    Dropped(Outbox),
    Refused { unauthorized: bool },
}

pub(super) fn free_slots(state: &RelayState) -> Option<MutexGuard<'_, ()>> {
    state.config.plus.is_some().then(|| state.free_slots.lock().unwrap_or_else(PoisonError::into_inner))
}

fn other_free_pc(state: &RelayState, viewer_id: Uuid, pc_id: Uuid) -> Option<Uuid> {
    let others: Vec<Uuid> =
        state.viewers.get(&viewer_id)?.subscriptions.keys().copied().filter(|other| *other != pc_id).collect();
    others
        .into_iter()
        .find(|other| state.pcs.get(other).is_some_and(|pc| pc.free && pc.attached_viewers.contains_key(&viewer_id)))
}

fn try_attach(state: &RelayState, pc_id: Uuid, viewer_id: Uuid, sub: &Subscription) -> Attach {
    let slots = free_slots(state);
    let watching = slots.as_ref().and_then(|_| other_free_pc(state, viewer_id, pc_id));
    let Some(mut pc) = state.pcs.get_mut(&pc_id) else {
        return Attach::Refused { unauthorized: false };
    };
    if !pc.allowed_tokens.contains(&sub.token_hash) {
        return if pc.attached_viewers.remove(&viewer_id).is_some() {
            Attach::Dropped(pc.outbox.clone())
        } else {
            Attach::Refused { unauthorized: true }
        };
    }
    if pc.attached_viewers.contains_key(&viewer_id) {
        return Attach::Already(pc.outbox.clone());
    }
    let oldest_same_token = pc
        .attached_viewers
        .iter()
        .filter(|(_, a)| a.token_hash == sub.token_hash)
        .map(|(id, a)| (*id, a.since))
        .collect::<Vec<_>>();
    let replaces_own_socket = oldest_same_token.len() >= MAX_SOCKETS_PER_TOKEN;
    if !replaces_own_socket && pc.attached_viewers.len() >= MAX_VIEWERS_PER_PC {
        return Attach::Full;
    }
    if let Some(watching) = watching.filter(|_| pc.free) {
        return Attach::NeedsPlus { watching };
    }
    let evicted = if replaces_own_socket {
        let oldest = oldest_same_token.iter().min_by_key(|(_, since)| *since).map(|(id, _)| *id);
        if let Some(id) = oldest {
            pc.attached_viewers.remove(&id);
        }
        oldest
    } else {
        None
    };
    pc.attached_viewers.insert(viewer_id, Attached { token_hash: sub.token_hash.clone(), since: Instant::now() });
    Attach::New { pc_out: pc.outbox.clone(), evicted }
}

fn evict(state: &RelayState, pc_id: Uuid, pc_out: &Outbox, evicted: Option<Uuid>) {
    let Some(viewer_id) = evicted else {
        return;
    };
    mark_kicked(state, viewer_id, pc_id);
    if let Some(viewer_out) = state.viewers.get(&viewer_id).map(|v| v.outbox.clone()) {
        viewer_out.about(pc_id, &ServerMsg::PcErr { pc_id, code: "replaced" });
    }
    pc_out.about(viewer_id, &ServerMsg::ViewerLeft { viewer_id });
}

pub(super) fn mark_kicked(state: &RelayState, viewer_id: Uuid, pc_id: Uuid) {
    if let Some(mut v) = state.viewers.get_mut(&viewer_id)
        && let Some(sub) = v.subscriptions.get_mut(&pc_id)
    {
        sub.kicked = true;
    }
}

fn clear_refusal(state: &RelayState, pc_id: Uuid, viewer_id: Uuid) {
    if let Some(mut v) = state.viewers.get_mut(&viewer_id) {
        v.refused_since.remove(&pc_id);
    }
}

fn announce(viewer_out: &Outbox, pc_out: &Outbox, pc_id: Uuid, viewer_id: Uuid, sub: &Subscription) {
    viewer_out.about(pc_id, &ServerMsg::PcOnline { pc_id });
    pc_out.about(
        viewer_id,
        &ServerMsg::ViewerJoined { viewer_id, device_id: sub.device_id, token_hash: &sub.token_hash },
    );
}

pub(super) fn reconcile(state: &RelayState, pc_id: Uuid, viewer_id: Uuid) -> bool {
    let sub =
        state.viewers.get(&viewer_id).and_then(|v| v.subscriptions.get(&pc_id).map(|s| (s.clone(), v.outbox.clone())));
    let Some((sub, viewer_out)) = sub else {
        unindex_subscriber(state, pc_id, viewer_id);
        detach_viewer_from_pc(state, viewer_id, pc_id);
        return false;
    };
    if sub.kicked {
        return false;
    }
    match try_attach(state, pc_id, viewer_id, &sub) {
        Attach::New { pc_out, evicted } => {
            clear_refusal(state, pc_id, viewer_id);
            evict(state, pc_id, &pc_out, evicted);
            announce(&viewer_out, &pc_out, pc_id, viewer_id, &sub);
            true
        }
        Attach::Dropped(pc_out) => {
            viewer_out.about(pc_id, &ServerMsg::PcOffline { pc_id });
            pc_out.about(viewer_id, &ServerMsg::ViewerLeft { viewer_id });
            admit_waiting(state, pc_id);
            false
        }
        Attach::Refused { unauthorized: true } => {
            if note_refusal(state, pc_id, viewer_id) >= state.config.stale_subscription {
                unindex_subscriber(state, pc_id, viewer_id);
            }
            false
        }
        Attach::NeedsPlus { .. } => {
            clear_refusal(state, pc_id, viewer_id);
            viewer_out.about(pc_id, &ServerMsg::PcErr { pc_id, code: "plus_required" });
            false
        }
        Attach::Already(_) | Attach::Full | Attach::Refused { unauthorized: false } => false,
    }
}

pub(super) fn note_refusal(state: &RelayState, pc_id: Uuid, viewer_id: Uuid) -> Duration {
    let now = Instant::now();
    let Some(mut v) = state.viewers.get_mut(&viewer_id) else {
        return Duration::ZERO;
    };
    if let Some(since) = v.refused_since.get(&pc_id) {
        return now.duration_since(*since);
    }
    if v.refused_since.len() >= MAX_REFUSALS {
        return Duration::MAX;
    }
    v.refused_since.insert(pc_id, now);
    Duration::ZERO
}

pub(super) fn admit_waiting(state: &RelayState, pc_id: Uuid) {
    let attached =
        |viewer_id: &Uuid| state.pcs.get(&pc_id).is_some_and(|pc| pc.attached_viewers.contains_key(viewer_id));
    let mut waiting: Vec<(Instant, Uuid)> = subscribers_of(state, pc_id)
        .into_iter()
        .filter(|viewer_id| !attached(viewer_id))
        .filter_map(|viewer_id| {
            let since = state.viewers.get(&viewer_id)?.subscriptions.get(&pc_id).filter(|s| !s.kicked)?.since;
            Some((since, viewer_id))
        })
        .collect();
    waiting.sort();
    for (_, viewer_id) in waiting {
        if state.pcs.get(&pc_id).is_none_or(|pc| pc.attached_viewers.len() >= MAX_VIEWERS_PER_PC) {
            return;
        }
        reconcile(state, pc_id, viewer_id);
    }
}

pub(super) fn subscribers_of(state: &RelayState, pc_id: Uuid) -> Vec<Uuid> {
    state.subscribers.get(&pc_id).map(|s| s.iter().copied().collect()).unwrap_or_default()
}

pub(super) fn unindex_subscriber(state: &RelayState, pc_id: Uuid, viewer_id: Uuid) {
    if let Some(mut set) = state.subscribers.get_mut(&pc_id) {
        set.remove(&viewer_id);
    }
    state.subscribers.remove_if(&pc_id, |_, set| set.is_empty());
}

fn take_attached(state: &RelayState, viewer_id: Uuid, pc_id: Uuid) -> Option<Outbox> {
    let mut pc = state.pcs.get_mut(&pc_id)?;
    pc.attached_viewers.remove(&viewer_id).map(|_| pc.outbox.clone())
}

pub(super) fn set_pc_free(state: &RelayState, pc_id: Uuid, conn_id: Uuid, free: bool) {
    {
        let _slots = free_slots(state);
        let viewers: Vec<Uuid> = {
            let Some(mut pc) = state.pcs.get_mut(&pc_id).filter(|pc| pc.conn_id == conn_id) else {
                return;
            };
            pc.free = free;
            pc.attached_viewers.keys().copied().collect()
        };
        if free {
            for viewer_id in viewers {
                if other_free_pc(state, viewer_id, pc_id).is_some() {
                    detach_for_plus(state, viewer_id, pc_id);
                }
            }
        }
    }
    admit_waiting(state, pc_id);
}

fn detach_for_plus(state: &RelayState, viewer_id: Uuid, pc_id: Uuid) {
    let Some(pc_out) = take_attached(state, viewer_id, pc_id) else {
        return;
    };
    if let Some(viewer_out) = state.viewers.get(&viewer_id).map(|v| v.outbox.clone()) {
        viewer_out.about(pc_id, &ServerMsg::PcErr { pc_id, code: "plus_required" });
    }
    pc_out.about(viewer_id, &ServerMsg::ViewerLeft { viewer_id });
}

pub(super) fn detach_viewer_from_pc(state: &RelayState, viewer_id: Uuid, pc_id: Uuid) {
    if let Some(pc_out) = take_attached(state, viewer_id, pc_id) {
        pc_out.about(viewer_id, &ServerMsg::ViewerLeft { viewer_id });
        admit_waiting(state, pc_id);
    }
}
