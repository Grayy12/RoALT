use std::time::Instant;

use tauri::{Emitter, Manager};

use super::{Account, EVENT, MAX_DELAY, MIN_DELAY, Run};
use crate::App;
use crate::instances::{auth_failed, challenged, wrong_account};
use crate::model::{BulkItem, BulkProgress, BulkRequest, BulkStage, Instance, InstanceState};

pub fn stage_of(instance: &Instance, allow_disconnect: bool) -> BulkStage {
    let failed = |default: fn() -> String| BulkStage::Failed { message: instance.note.clone().unwrap_or_else(default) };
    match instance.state {
        InstanceState::Starting => BulkStage::Starting,
        InstanceState::Joining => BulkStage::Joining,
        InstanceState::InGame => BulkStage::InGame,
        InstanceState::AtHome => BulkStage::AtHome,
        InstanceState::Disconnected if allow_disconnect => BulkStage::Done,
        InstanceState::Disconnected => failed(|| tr!("Disconnected")),
        InstanceState::Exited => failed(crate::instances::closed),
    }
}

impl Run {
    pub(super) fn mirror(&self) -> Option<String> {
        let s = self.app.state::<App>();
        let mut stop = None;
        self.update(|p| {
            for (item, a) in p.items.iter_mut().zip(&self.accounts) {
                match item.instance_id.as_deref().map(|id| s.tracker.get(id)) {
                    Some(Some(inst)) => {
                        let why = mirror_item(item, &inst, a);
                        stop = stop.take().or(why);
                    }
                    Some(None) => gone(item),
                    None => {}
                }
            }
        });
        stop
    }

    pub(super) fn instance(&self, id: &str) -> Option<Instance> {
        self.app.state::<App>().tracker.get(id)
    }

    pub(super) fn progress(&self) -> Option<BulkProgress> {
        self.app.state::<App>().bulk.current()
    }

    pub(super) fn set_stage(&self, i: usize, stage: BulkStage) {
        self.update(|p| p.items[i].stage = stage);
    }

    pub(super) fn note(&self, note: String) {
        log::info!("bulk batch {}: {note}", self.batch_id);
        self.update(|p| {
            p.note.get_or_insert(note);
        });
    }

    pub(super) fn update(&self, f: impl FnOnce(&mut BulkProgress)) {
        let s = self.app.state::<App>();
        let changed = {
            let mut batch = s.bulk.batch();
            let Some(b) = batch.as_mut().filter(|b| b.progress.batch_id == self.batch_id) else { return };
            let before = b.progress.clone();
            f(&mut b.progress);
            (b.progress != before).then(|| b.progress.clone())
        };
        if let Some(p) = changed {
            let _ = self.app.emit(EVENT, &p);
            crate::tray::batch_progress(&self.app, &p, s.bulk.slowed(Instant::now()));
            s.remote.notify_bulk_progress(p);
        }
    }
}

pub(super) fn new_progress(batch_id: String, req: &BulkRequest, accounts: &[Account]) -> BulkProgress {
    let queued =
        |a: &Account| BulkItem { account_id: a.id, user_id: a.user_id, stage: BulkStage::Queued, instance_id: None };
    BulkProgress {
        batch_id,
        target: req.target.clone(),
        same_server: req.same_server,
        delay_ms: req.delay_ms.clamp(MIN_DELAY, MAX_DELAY),
        job_id: None,
        items: accounts.iter().map(queued).collect(),
        stopped: None,
        done: false,
        note: None,
    }
}

pub(super) fn mirror_item(item: &mut BulkItem, inst: &Instance, a: &Account) -> Option<String> {
    let name = &a.name;
    let why = match inst.note.as_deref() {
        Some(n) if n == auth_failed() || n == challenged() => {
            item.stage = BulkStage::Failed { message: n.to_owned() };
            return None;
        }
        Some(n) if n == wrong_account() => tr!(
            "{name}'s client signed in as another account. Close that client and turn on Settings > Protect \
             each client's sign-in.",
            name = name
        ),
        _ => {
            item.stage = stage_of(inst, a.allow_disconnect);
            return None;
        }
    };
    item.stage = BulkStage::Failed { message: inst.note.clone().unwrap_or_default() };
    Some(why)
}

pub(super) fn gone(item: &mut BulkItem) {
    if !matches!(item.stage, BulkStage::Failed { .. }) {
        item.stage = BulkStage::Failed { message: crate::instances::closed() };
    }
}

pub(super) fn halt(p: &mut BulkProgress, why: String) {
    let mut cancelled = false;
    for item in &mut p.items {
        if matches!(item.stage, BulkStage::Queued | BulkStage::Ticket) {
            item.stage = BulkStage::Cancelled;
            cancelled = true;
        }
    }
    p.stopped = Some(match why.strip_suffix('.') {
        Some(s) if cancelled && why != crate::launcher::bulk::cancelled() => {
            tr!("{why}, then launch the accounts that were cancelled.", why = s)
        }
        _ => why,
    });
}

pub(super) fn settled(p: &BulkProgress) -> bool {
    p.items
        .iter()
        .filter(|i| i.instance_id.is_some())
        .all(|i| matches!(i.stage, BulkStage::InGame | BulkStage::AtHome | BulkStage::Done | BulkStage::Failed { .. }))
}
