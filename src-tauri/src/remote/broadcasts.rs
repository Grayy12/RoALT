use std::collections::HashMap;
use std::time::Instant;

use tauri::Manager;
use uuid::Uuid;

use super::outbound::{Outbound, send_event_to};
use super::{Broadcasts, ControlSignal, Link, Remote, ViewerSession, dispatch};
use crate::App;
use crate::model::BulkProgress;
use crate::remote::protocol::RemoteEvent;
use crate::remote::scope::Reach;

impl Broadcasts {
    fn is_empty(&self) -> bool {
        !self.accounts && !self.instances && !self.lock_state && self.bulk.is_empty()
    }
}

impl Remote {
    fn queue_broadcast(&self, mark: impl FnOnce(&mut Broadcasts)) {
        let wake = {
            let mut g = self.lock();
            if g.connected_viewers.is_empty() {
                return;
            }
            let idle = g.broadcasts.is_empty();
            mark(&mut g.broadcasts);
            idle
        };
        if wake {
            self.send_ctrl(ControlSignal::Broadcast);
        }
    }

    pub fn notify_accounts_changed(&self) {
        self.queue_broadcast(|b| b.accounts = true);
    }

    pub fn notify_instances_changed(&self) {
        self.queue_broadcast(|b| b.instances = true);
    }

    pub fn notify_bulk_progress(&self, p: BulkProgress) {
        self.queue_broadcast(|b| {
            b.bulk.retain(|old| old.batch_id != p.batch_id);
            b.bulk.push(p);
        });
    }

    pub fn notify_lock_state_changed(&self) {
        self.queue_broadcast(|b| b.lock_state = true);
    }
}

async fn broadcast_events(
    out: &Outbound,
    sessions: &mut HashMap<Uuid, ViewerSession>,
    build: impl Fn(&Reach) -> Vec<RemoteEvent>,
) {
    let mut built: Vec<(Reach, Vec<RemoteEvent>)> = Vec::new();
    for (vid, sess) in sessions.iter_mut() {
        if !sess.confirmed {
            continue;
        }
        let Some(cipher) = sess.cipher.as_mut() else { continue };
        let at = built.iter().position(|(reach, _)| *reach == sess.reach).unwrap_or_else(|| {
            built.push((sess.reach.clone(), build(&sess.reach)));
            built.len() - 1
        });
        for ev in &built[at].1 {
            send_event_to(out, *vid, cipher, ev).await;
        }
    }
}

impl Link<'_> {
    pub(super) async fn broadcast(&mut self, build: impl Fn(&Reach) -> Vec<RemoteEvent>) {
        broadcast_events(&self.out, &mut self.sessions, build).await;
    }

    pub(super) async fn flush_broadcasts(&mut self) {
        let app = self.app;
        self.broadcast_at = None;
        self.last_broadcast = Instant::now();
        let due = std::mem::take(&mut app.state::<App>().remote.lock().broadcasts);
        if due.accounts {
            for (vid, sess) in &mut self.sessions {
                sess.snapshot_due |= sess.reach_now(app, *vid);
            }
        }
        self.broadcast(|reach| {
            let mut events = Vec::new();
            if due.accounts {
                events.extend(dispatch::accounts_events(app, reach));
            }
            if due.instances {
                events.extend(dispatch::instances_events(app, reach));
            }
            for progress in &due.bulk {
                events.extend(dispatch::bulk_events(progress, reach));
            }
            if due.lock_state {
                events.extend(dispatch::metrics_events(app, reach));
            }
            events
        })
        .await;
        self.flush_snapshots().await;
    }
}
