use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use tauri::Manager;
use uuid::Uuid;

use super::accounts::cant_launch;
use super::progress::{halt, settled};
use super::servers::target_for;
use super::{MAX_DELAY, MIN_DELAY, Run, cancelled};
use crate::App;
use crate::error::AppError;
use crate::instances::auth_failed;
use crate::instances::rejoin::backoff;
use crate::model::{BulkRequest, BulkStage, Instance, InstanceState, SameServer};
use crate::network::with_vpn_hint;

const TICK: Duration = Duration::from_millis(500);
const BIND_WAIT: Duration = Duration::from_secs(30);
const SETTLE_WAIT: Duration = Duration::from_secs(120);
const CLOSE_WAIT: Duration = Duration::from_secs(10);
const TUNER_PACE_MAX: Duration = Duration::from_secs(60);

pub fn jittered(delay_ms: u32) -> Duration {
    let jitter = (Uuid::new_v4().as_u128() % 2_001) as i64 - 1_000;
    let ms = i64::from(delay_ms.clamp(MIN_DELAY, MAX_DELAY)) + jitter;
    Duration::from_millis(ms.max(1_000) as u64)
}

#[derive(Default)]
pub(super) struct Pace {
    refusals: u32,
    in_a_row: u32,
}

impl Pace {
    pub(super) fn delay(&self, delay_ms: u32) -> u32 {
        backoff(delay_ms, self.refusals)
    }

    pub(super) fn refused(&mut self) -> bool {
        self.refusals += 1;
        self.in_a_row += 1;
        self.in_a_row >= 2
    }

    pub(super) fn got_through(&mut self) {
        self.in_a_row = 0;
    }
}

impl Run {
    pub(super) async fn run(self, req: BulkRequest) {
        let stop = match self.launch_all(&req).await {
            Some(why) => Some(why),
            None => self.wait(SETTLE_WAIT, || self.progress().is_none_or(|p| settled(&p))).await,
        };
        if let Some(why) = &stop {
            log::warn!("bulk batch {} stopped early: {why}", self.batch_id);
        }
        crate::instances::layout_batch_done(&self.app);
        self.update(|p| {
            if let Some(why) = stop {
                halt(p, why);
            }
            p.done = true;
        });
        if let Some(p) = self.progress().filter(|p| p.batch_id == self.batch_id) {
            let count = |f: fn(&BulkStage) -> bool| p.items.iter().filter(|i| f(&i.stage)).count();
            let ok = count(|s| matches!(s, BulkStage::InGame | BulkStage::AtHome | BulkStage::Done));
            let failed = count(|s| matches!(s, BulkStage::Failed { .. }));
            let detail = format!("{ok}/{}{}", p.items.len(), tr!(", {failed} failed", failed = failed));
            crate::activity::record(&self.app, None, None, crate::model::ActivityKind::BatchDone, Some(&detail));
            crate::discord::batch_done(&self.app, &p);
        }
    }

    async fn launch_all(&self, req: &BulkRequest) -> Option<String> {
        let (mut server, mut follow, mut spread) = (None, None, None);
        if req.same_server.spreads() {
            self.set_stage(0, BulkStage::Ticket);
            spread = self.spread(req).await;
        } else if req.same_server != SameServer::Off {
            self.set_stage(0, BulkStage::Ticket);
            (server, follow) = self.same_server(req).await;
            if let Some(found) = &server {
                self.update(|p| p.job_id = Some(found.1.clone()));
            }
        }
        let mut pace = Pace::default();
        for (i, a) in self.accounts.iter().enumerate() {
            if i > 0
                && let Some(why) = self.wait(TUNER_PACE_MAX, || !self.app.state::<App>().tuner.pace_hint()).await
            {
                return Some(why);
            }
            if i > 0
                && let Some(why) = self.wait(jittered(pace.delay(req.delay_ms)), || false).await
            {
                return Some(why);
            }
            if self.cancel.load(Ordering::SeqCst) {
                return Some(cancelled());
            }
            let s = self.app.state::<App>();
            if i > 0 && !s.multi.is_active() {
                return Some(tr!("Multi-instance was turned off. Turn it on."));
            }
            match s.db.account(a.id) {
                Ok(x) if x.user_id == a.user_id => {
                    if let Some(why) = cant_launch(&x) {
                        log::debug!("bulk batch {}: account {} can't launch: {why}", self.batch_id, a.id);
                        self.set_stage(i, BulkStage::Failed { message: why });
                        continue;
                    }
                }
                r => {
                    if let Some(e) = r.as_ref().err().filter(|e| !matches!(e, AppError::NotFound)) {
                        log::warn!("bulk batch {}: account {} could not be read: {e}", self.batch_id, a.id);
                    }
                    self.set_stage(i, BulkStage::Failed { message: tr!("Removed during the batch") });
                    continue;
                }
            }

            self.set_stage(i, BulkStage::Ticket);
            let target = match spread.as_mut() {
                Some(sp) => self.spread_target(a, sp, req).await,
                None => target_for(&req.target, server.as_ref()),
            };
            loop {
                self.set_stage(i, BulkStage::Ticket);
                let refused = match crate::commands::launching::launch_tracked(
                    &self.app,
                    &s,
                    a.id,
                    target.clone(),
                    Some(req.delay_ms),
                    req.fps_cap,
                    true,
                    None,
                )
                .await
                {
                    Ok((info, inst)) => {
                        self.update(|p| {
                            p.items[i].instance_id = Some(inst.id.clone());
                            p.items[i].stage = BulkStage::Starting;
                            if p.note.is_none() {
                                p.note = info.warning;
                            }
                        });
                        let refused = |x: &Instance| x.note.as_deref().is_some_and(|n| n == auth_failed());
                        let through = || {
                            self.instance(&inst.id).is_none_or(|x| {
                                refused(&x) || !matches!(x.state, InstanceState::Starting | InstanceState::Joining)
                            })
                        };
                        if let Some(why) = self.wait(BIND_WAIT, through).await {
                            return Some(why);
                        }
                        if self.instance(&inst.id).is_some_and(|x| refused(&x)) {
                            if let Some(why) = self.close_refused(i, &inst.id).await {
                                return Some(why);
                            }
                            true
                        } else {
                            if let Some(place_id) = follow.take() {
                                match self.followed(a, &inst.id, place_id).await {
                                    Err(why) => return Some(why),
                                    Ok(Some(found)) => {
                                        self.update(|p| p.job_id = Some(found.1.clone()));
                                        server = Some(found);
                                    }
                                    Ok(None) => self.note(tr!(
                                        "{name}'s server couldn't be read, so the rest were matched by Roblox on their own.",
                                        name = a.name
                                    )),
                                }
                            }
                            false
                        }
                    }
                    Err(e) => {
                        log::warn!("bulk batch {}: account {} failed: {e}", self.batch_id, a.id);
                        if !e.is_forbidden() {
                            self.set_stage(i, BulkStage::Failed { message: e.message() });
                            if matches!(e, AppError::Challenge) {
                                if pace.refused() {
                                    return Some(with_vpn_hint(tr!(
                                        "Roblox wants human checks from several accounts in a row. Wait a few minutes."
                                    )));
                                }
                                break;
                            }
                            if let Some(why) = stop_reason(&e) {
                                return Some(why);
                            }
                        }
                        e.is_forbidden()
                    }
                };
                if !refused {
                    pace.got_through();
                    break;
                }
                if pace.refused() {
                    self.set_stage(i, BulkStage::Failed { message: auth_failed() });
                    return Some(with_vpn_hint(tr!("Roblox keeps refusing sign-ins (error 403). Wait a few minutes.")));
                }
                self.set_stage(i, BulkStage::Queued);
                self.note(with_vpn_hint(tr!(
                    "Roblox refused {name} (error 403). Trying it once more, with more time between launches.",
                    name = a.name
                )));
                if let Some(why) = self.wait(jittered(pace.delay(req.delay_ms)), || false).await {
                    return Some(why);
                }
            }
        }
        None
    }

    async fn close_refused(&self, i: usize, id: &str) -> Option<String> {
        self.update(|p| p.items[i].instance_id = None);
        let s = self.app.state::<App>();
        if let Some((pid, started)) = s.tracker.mark_closing(id) {
            match tauri::async_runtime::spawn_blocking(move || {
                crate::instances::process::close(pid, started, true, Duration::ZERO)
            })
            .await
            {
                Ok(Ok(())) => {}
                Ok(Err(e)) => log::warn!("could not close refused client {pid}: {e}"),
                Err(e) => log::warn!("close of refused client {pid} failed: {e}"),
            }
        }
        self.wait(CLOSE_WAIT, || self.instance(id).is_none_or(|x| x.state == InstanceState::Exited)).await
    }

    pub(super) async fn wait(&self, max: Duration, done: impl Fn() -> bool) -> Option<String> {
        let end = Instant::now() + max;
        loop {
            if let Some(why) = self.mirror() {
                return Some(why);
            }
            if self.cancel.load(Ordering::SeqCst) {
                return Some(cancelled());
            }
            let left = end.saturating_duration_since(Instant::now());
            if done() || left.is_zero() {
                return None;
            }
            tokio::time::sleep(left.min(TICK)).await;
        }
    }
}

pub(super) fn stop_reason(e: &AppError) -> Option<String> {
    match e {
        AppError::Locked => Some(tr!("The vault locked. Unlock it.")),
        AppError::Wait(why) => Some(why.clone()),
        _ => None,
    }
}
