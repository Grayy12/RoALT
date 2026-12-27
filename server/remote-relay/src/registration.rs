use std::collections::{HashMap, HashSet};

use dashmap::mapref::entry::Entry;
use serde::Deserialize;
use tracing::debug;
use uuid::Uuid;

use super::config::{RateLimit, parse_version};
use super::plus::unix_now;
use super::plus::{Standing, Tier};
use super::protocol::{ServerMsg, err, pc_id_for_secret_hash};
use super::rate_limit::Bucket;
use super::subscriptions::{admit_waiting, reconcile, set_pc_free, subscribers_of};
use super::{Conn, Flow, MAX_TOKENS_PER_PC, PcEntry, RelayState, Role};

#[derive(Deserialize)]
pub(super) struct PcHello {
    #[serde(rename = "pcId")]
    pc_id: Uuid,
    #[serde(rename = "pcSecretHash")]
    pc_secret_hash: String,
    #[serde(rename = "allowedTokens", default)]
    allowed_tokens: Vec<String>,
    #[serde(default)]
    proto: Option<u32>,
    #[serde(default)]
    app: Option<String>,
    #[serde(default)]
    plus: Option<String>,
}

fn is_valid_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn token_set(raw: Vec<String>) -> HashSet<String> {
    raw.into_iter().take(MAX_TOKENS_PER_PC).map(|t| t.to_ascii_lowercase()).filter(|t| is_valid_hex64(t)).collect()
}

impl Conn {
    pub(super) fn pc_hello(&mut self, state: &RelayState, hello: PcHello) -> Flow {
        let PcHello { pc_id, pc_secret_hash, allowed_tokens, proto, app, plus } = hello;
        if !matches!(self.role, Role::Unregistered) {
            self.outbox.json(&err("already_registered"));
            return Flow::Continue;
        }
        if !self.proto_ok(proto) {
            return Flow::Close;
        }
        if let Some(min) = state.config.min_app_version
            && app.as_deref().and_then(parse_version).is_none_or(|v| v < min)
        {
            let min = format!("{}.{}.{}", min.0, min.1, min.2);
            self.outbox.json(&ServerMsg::Err { code: "upgrade_required", pair_id: None, min: Some(&min) });
            return Flow::Close;
        }
        let secret_hash = pc_secret_hash.to_ascii_lowercase();
        if !is_valid_hex64(&secret_hash) {
            self.outbox.json(&err("bad_secret_hash"));
            return Flow::Close;
        }
        if pc_id != pc_id_for_secret_hash(&secret_hash) {
            self.outbox.json(&err("forbidden"));
            return Flow::Close;
        }
        self.accept_token(state, pc_id, plus.as_deref());
        let standing = self.standing(state);
        self.tier = standing.map(|s| s.tier);
        let entry = PcEntry {
            conn_id: self.id,
            secret_hash,
            allowed_tokens: token_set(allowed_tokens),
            outbox: self.outbox.clone(),
            attached_viewers: HashMap::new(),
            free: self.tier == Some(Tier::Free),
        };
        match state.pcs.entry(pc_id) {
            Entry::Occupied(mut e) => {
                if e.get().secret_hash != entry.secret_hash {
                    self.outbox.json(&err("forbidden"));
                    return Flow::Close;
                }
                e.insert(entry).outbox.close();
            }
            Entry::Vacant(e) => {
                e.insert(entry);
            }
        }
        self.role = Role::Pc { pc_id };
        self.outbox.lanes.purpose.notify_one();
        self.bucket = Bucket::new(self.pc_rate(state));
        let offline_for = state.alerts.back(pc_id);
        self.outbox.json(&ServerMsg::PcReady {
            pc_id,
            tier: self.tier,
            until: standing.and_then(|s| s.until_ms),
            alerts: state.alerts.supported().then_some(1),
            offline_for_ms: offline_for.map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX)),
        });
        for viewer_id in subscribers_of(state, pc_id) {
            if let Some(mut v) = state.viewers.get_mut(&viewer_id)
                && let Some(sub) = v.subscriptions.get_mut(&pc_id)
            {
                sub.kicked = false;
            }
        }
        admit_waiting(state, pc_id);
        debug!(%pc_id, conn_id = %self.id, "PC registered");
        Flow::Continue
    }

    pub(super) fn registered_pc(&self, state: &RelayState) -> Option<Uuid> {
        let Role::Pc { pc_id } = self.role else { return None };
        state.pcs.get(&pc_id).is_some_and(|pc| pc.conn_id == self.id).then_some(pc_id)
    }

    fn accept_token(&mut self, state: &RelayState, pc_id: Uuid, token: Option<&str>) {
        if let Some(plus) = &state.config.plus
            && let Some(paid_until) = token.and_then(|token| plus.paid_until(token, pc_id, unix_now()))
        {
            self.paid_until = Some(paid_until);
        }
    }

    fn standing(&self, state: &RelayState) -> Option<Standing> {
        state.config.plus.as_ref().map(|plus| plus.standing(self.paid_until, unix_now()))
    }

    fn pc_rate(&self, state: &RelayState) -> RateLimit {
        if self.tier == Some(Tier::Free) { state.config.free_pc_rate } else { state.config.pc_rate }
    }

    pub(super) fn pc_plus(&mut self, state: &RelayState, token: &str) -> Flow {
        let Role::Pc { pc_id } = self.role else {
            self.outbox.json(&err("not_pc"));
            return Flow::Continue;
        };
        self.accept_token(state, pc_id, Some(token));
        if let Some(standing) = self.standing(state) {
            self.outbox.json(&ServerMsg::Tier { tier: standing.tier, until: standing.until_ms });
            self.apply_tier(state, pc_id, standing.tier);
        }
        Flow::Continue
    }

    pub(super) fn recheck_tier(&mut self, state: &RelayState) {
        if let Role::Pc { pc_id } = self.role
            && let Some(standing) = self.standing(state)
            && self.tier != Some(standing.tier)
        {
            self.outbox.json(&ServerMsg::Tier { tier: standing.tier, until: standing.until_ms });
            self.apply_tier(state, pc_id, standing.tier);
        }
    }

    fn apply_tier(&mut self, state: &RelayState, pc_id: Uuid, tier: Tier) {
        let was_free = self.tier == Some(Tier::Free);
        self.tier = Some(tier);
        let free = tier == Tier::Free;
        if free != was_free {
            self.bucket = Bucket::new(self.pc_rate(state));
            set_pc_free(state, pc_id, self.id, free);
        }
        if free && self.registered_pc(state).is_some() {
            state.alerts.disarm(pc_id);
        }
    }

    pub(super) fn pc_tokens(&mut self, state: &RelayState, allowed_tokens: Vec<String>) -> Flow {
        let Role::Pc { pc_id } = self.role else {
            self.outbox.json(&err("not_pc"));
            return Flow::Continue;
        };
        let attached: Vec<Uuid> = {
            let Some(mut pc) = state.pcs.get_mut(&pc_id) else {
                return Flow::Continue;
            };
            if pc.conn_id != self.id {
                return Flow::Close;
            }
            pc.allowed_tokens = token_set(allowed_tokens);
            pc.attached_viewers.keys().copied().collect()
        };
        for viewer_id in attached {
            reconcile(state, pc_id, viewer_id);
        }
        admit_waiting(state, pc_id);
        self.outbox.json(&ServerMsg::PcTokensOk);
        Flow::Continue
    }
}
