use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use axum::extract::ws::{Message, WebSocket};
use futures_util::SinkExt;
use futures_util::stream::SplitSink;
use tokio::sync::mpsc::error::TryRecvError;
use tokio::sync::{Notify, mpsc};
use tracing::debug;
use uuid::Uuid;

use super::protocol::{ServerMsg, err};
use super::{Group, Lanes, MAX_PC_FRAME, Outbox, RelayState, Seat, Shedder};

pub(super) const RANK_REFRESH: Duration = Duration::from_millis(5);
const SHED_TRIES: usize = 8;
const SHED_CHUNK: usize = MAX_PC_FRAME;

pub(super) const CONTROL_ALLOWANCE: usize = 64 * 1024;
pub(super) const MESSAGE_OVERHEAD: usize = 256;

pub(super) fn message_len(msg: &Message) -> usize {
    match msg {
        Message::Text(t) => t.len(),
        Message::Binary(b) => b.len(),
        Message::Ping(p) | Message::Pong(p) => p.len(),
        Message::Close(_) => 0,
    }
}

pub(super) struct Meter {
    pub(super) socket: AtomicUsize,
    socket_limit: usize,
    pub(super) groups: Vec<Arc<Group>>,
    global: Arc<AtomicUsize>,
    global_limit: usize,
    pub(super) control: AtomicUsize,
    control_total: Arc<AtomicUsize>,
}

type Rank = [(usize, usize); 5];
pub(super) type Ranked = Arc<[Arc<Lanes>]>;

impl Meter {
    fn outranks(&self, mine: &Meter) -> bool {
        match self.groups.iter().zip(&mine.groups).find(|(theirs, ours)| !Arc::ptr_eq(theirs, ours)) {
            Some((theirs, ours)) => theirs.queued.load(Ordering::Acquire) >= ours.queued.load(Ordering::Acquire),
            None => self.socket.load(Ordering::Acquire) >= mine.socket.load(Ordering::Acquire),
        }
    }

    fn rank(&self) -> Rank {
        let mut rank = [(0, 0); 5];
        for (slot, group) in rank.iter_mut().zip(&self.groups) {
            *slot = (group.queued.load(Ordering::Acquire), Arc::as_ptr(group) as usize);
        }
        rank[self.groups.len().min(4)] = (self.socket.load(Ordering::Acquire), std::ptr::from_ref(self) as usize);
        rank
    }

    fn charge(self: &Arc<Self>, budget: Budget, cost: usize) -> Charge {
        if budget != Budget::Relay {
            for group in &self.groups {
                group.queued.fetch_add(cost, Ordering::AcqRel);
            }
        }
        if budget != Budget::Routed {
            self.control_total.fetch_add(cost, Ordering::AcqRel);
        }
        Charge { meter: self.clone(), budget, cost, queued_at: Instant::now() }
    }
}

impl Shedder {
    pub(super) fn ranked(&self, rebuild: bool) -> Ranked {
        let mut ranking = self.ranking.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        if let Some((at, order)) = ranking.as_ref()
            && !rebuild
            && now.duration_since(*at) < RANK_REFRESH
        {
            return order.clone();
        }
        self.unranked.store(false, Ordering::Release);
        let mut ranked: Vec<(Rank, Arc<Lanes>)> = self
            .queues
            .iter()
            .filter(|q| !q.killed.load(Ordering::Acquire) && q.sheddable.load(Ordering::Acquire) > 0)
            .map(|q| (q.meter.rank(), q.clone()))
            .collect();
        ranked.sort_unstable_by_key(|(rank, _)| std::cmp::Reverse(*rank));
        let order: Ranked = ranked.into_iter().map(|(_, lanes)| lanes).collect();
        *ranking = Some((now, order.clone()));
        order
    }

    fn make_room(&self, mine: &Lanes, cost: usize) -> bool {
        self.shed_from(&self.ranked(false), mine, cost)
            || (self.unranked.load(Ordering::Acquire) && self.shed_from(&self.ranked(true), mine, cost))
    }

    fn shed_from(&self, order: &Ranked, mine: &Lanes, cost: usize) -> bool {
        let victims: Vec<&Arc<Lanes>> = order
            .iter()
            .filter(|theirs| {
                !std::ptr::eq(theirs.as_ref(), mine)
                    && !theirs.killed.load(Ordering::Acquire)
                    && theirs.sheddable.load(Ordering::Acquire) > 0
            })
            .take(SHED_TRIES)
            .filter(|theirs| theirs.meter.outranks(&mine.meter))
            .collect();
        if victims.iter().map(|v| v.sheddable.load(Ordering::Acquire)).sum::<usize>() < cost {
            return false;
        }
        let target = (cost * 4).min(SHED_CHUNK).max(cost);
        let mut freed = 0;
        for victim in victims {
            freed += victim.shed(target - freed);
            if freed >= cost {
                break;
            }
        }
        freed >= cost
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Budget {
    Relay,
    Payload,
    Routed,
}

pub(super) struct Charge {
    meter: Arc<Meter>,
    budget: Budget,
    cost: usize,
    queued_at: Instant,
}

impl Drop for Charge {
    fn drop(&mut self) {
        let meter = &self.meter;
        if self.budget != Budget::Relay {
            meter.socket.fetch_sub(self.cost, Ordering::AcqRel);
            for group in &meter.groups {
                group.queued.fetch_sub(self.cost, Ordering::AcqRel);
            }
        }
        if self.budget == Budget::Routed {
            meter.global.fetch_sub(self.cost, Ordering::AcqRel);
        } else {
            meter.control.fetch_sub(self.cost, Ordering::AcqRel);
            meter.control_total.fetch_sub(self.cost, Ordering::AcqRel);
        }
    }
}

fn reserve(counter: &AtomicUsize, cost: usize, limit: usize) -> bool {
    counter.try_update(Ordering::AcqRel, Ordering::Acquire, |q| q.checked_add(cost).filter(|n| *n <= limit)).is_ok()
}

pub(super) type Queued = (Message, Charge);

pub(super) struct Stream<T> {
    bytes: usize,
    pub(super) items: VecDeque<(usize, T)>,
}

pub(super) struct Streams<T> {
    closed: bool,
    turn: VecDeque<Uuid>,
    pub(super) queues: HashMap<Uuid, Stream<T>>,
}

impl<T> Default for Streams<T> {
    fn default() -> Self {
        Self { closed: false, turn: VecDeque::new(), queues: HashMap::new() }
    }
}

impl<T> Streams<T> {
    pub(super) fn push(&mut self, peer: Uuid, item: T, cost: usize) -> bool {
        if self.closed {
            return false;
        }
        let stream = self.queues.entry(peer).or_insert_with(|| Stream { bytes: 0, items: VecDeque::new() });
        if stream.items.is_empty() {
            self.turn.push_back(peer);
        }
        stream.bytes += cost;
        stream.items.push_back((cost, item));
        true
    }

    pub(super) fn pop(&mut self) -> Option<(usize, T)> {
        let peer = self.turn.pop_front()?;
        let stream = self.queues.get_mut(&peer)?;
        let item = stream.items.pop_front();
        if let Some((cost, _)) = &item {
            stream.bytes -= cost;
        }
        if stream.items.is_empty() {
            self.queues.remove(&peer);
        } else {
            self.turn.push_back(peer);
        }
        item
    }

    fn bytes(&self, peer: &Uuid) -> usize {
        self.queues.get(peer).map_or(0, |stream| stream.bytes)
    }

    fn largest(&self, except: Option<Uuid>) -> Option<(Uuid, usize)> {
        self.queues
            .iter()
            .filter(|(peer, stream)| stream.bytes > 0 && except != Some(**peer))
            .map(|(peer, stream)| (*peer, stream.bytes))
            .max_by_key(|(_, bytes)| *bytes)
    }

    fn shed_from(&mut self, peer: Uuid, target: usize) -> usize {
        let Some(stream) = self.queues.get_mut(&peer) else {
            return 0;
        };
        let mut kept = Vec::new();
        let mut freed = 0;
        while freed < target
            && stream.bytes > 0
            && let Some((cost, item)) = stream.items.pop_front()
        {
            if cost == 0 {
                kept.push((cost, item));
            } else {
                freed += cost;
                stream.bytes -= cost;
            }
        }
        for item in kept.into_iter().rev() {
            stream.items.push_front(item);
        }
        if stream.items.is_empty() {
            self.queues.remove(&peer);
            self.turn.retain(|p| *p != peer);
        }
        freed
    }

    pub(super) fn close(&mut self) {
        self.closed = true;
        self.turn.clear();
        self.queues.clear();
    }
}

fn frame_cost(item: &Queued) -> usize {
    if item.1.budget == Budget::Routed && matches!(item.0, Message::Binary(_)) { item.1.cost } else { 0 }
}

impl Lanes {
    pub(super) fn streams(&self) -> MutexGuard<'_, Streams<Queued>> {
        self.streams.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn queue(&self, peer: Uuid, item: Queued) -> bool {
        let cost = frame_cost(&item);
        let mut streams = self.streams();
        let queued = streams.push(peer, item, cost);
        if queued && self.sheddable.fetch_add(cost, Ordering::AcqRel) == 0 {
            self.unranked.store(true, Ordering::Release);
        }
        queued
    }

    fn pop(&self) -> Option<Queued> {
        let mut streams = self.streams();
        let (cost, item) = streams.pop()?;
        self.sheddable.fetch_sub(cost, Ordering::AcqRel);
        Some(item)
    }

    fn shed(&self, target: usize) -> usize {
        let mut streams = self.streams();
        let mut freed = 0;
        while freed < target
            && let Some((peer, _)) = streams.largest(None)
        {
            freed += streams.shed_from(peer, target - freed);
        }
        self.sheddable.fetch_sub(freed, Ordering::AcqRel);
        freed
    }

    fn shed_for(&self, peer: Uuid, cost: usize) -> bool {
        let mut streams = self.streams();
        let mine = streams.bytes(&peer);
        let Some((other, bytes)) = streams.largest(Some(peer)) else {
            return false;
        };
        if bytes <= mine + cost {
            return false;
        }
        let freed = streams.shed_from(other, cost);
        self.sheddable.fetch_sub(freed, Ordering::AcqRel);
        freed > 0
    }

    fn close(&self) {
        let mut streams = self.streams();
        streams.close();
        self.sheddable.store(0, Ordering::Release);
    }

    pub(super) fn kill(&self) {
        self.killed.store(true, Ordering::Release);
        self.close();
        self.seat.release();
        self.stop.notify_one();
    }

    pub(super) fn hear(&self) {
        self.heard.store(u64::try_from(self.opened.elapsed().as_millis()).unwrap_or(u64::MAX), Ordering::Release);
    }

    pub(super) fn silent_for(&self) -> Duration {
        self.opened.elapsed().saturating_sub(Duration::from_millis(self.heard.load(Ordering::Acquire)))
    }
}

pub(super) struct Inbox {
    rx: mpsc::UnboundedReceiver<Queued>,
    lanes: Arc<Lanes>,
    shedder: Arc<Shedder>,
    key: Uuid,
}

impl Inbox {
    pub(super) async fn next(&mut self) -> Option<(Message, Instant, bool)> {
        let ((msg, charge), from_peer) = self.pop().await?;
        Some((msg, charge.queued_at, from_peer))
    }

    async fn pop(&mut self) -> Option<(Queued, bool)> {
        loop {
            match self.rx.try_recv() {
                Ok(item) => return Some((item, false)),
                Err(TryRecvError::Disconnected) => return None,
                Err(TryRecvError::Empty) => {}
            }
            if let Some(item) = self.lanes.pop() {
                return Some((item, true));
            }
            tokio::select! {
                biased;
                item = self.rx.recv() => return item.map(|item| (item, false)),
                () = self.lanes.ready.notified() => {}
            }
        }
    }
}

impl Drop for Inbox {
    fn drop(&mut self) {
        self.lanes.close();
        self.shedder.queues.remove(&self.key);
    }
}

impl Outbox {
    pub(super) fn new(state: &RelayState, seat: Arc<Seat>) -> (Self, Inbox) {
        let (tx, rx) = mpsc::unbounded_channel();
        let cfg = &state.config;
        let meter = Meter {
            socket: AtomicUsize::new(0),
            socket_limit: cfg.socket_queue_budget,
            groups: seat.groups.iter().rev().cloned().collect(),
            global: state.queued_bytes.clone(),
            global_limit: cfg.global_queue_budget,
            control: AtomicUsize::new(0),
            control_total: state.control_bytes.clone(),
        };
        let lanes = Arc::new(Lanes {
            streams: Mutex::new(Streams::default()),
            sheddable: AtomicUsize::new(0),
            ready: Notify::new(),
            purpose: Notify::new(),
            meter: Arc::new(meter),
            killed: AtomicBool::new(false),
            stop: Notify::new(),
            seat,
            opened: Instant::now(),
            heard: AtomicU64::new(0),
            unranked: state.shedder.unranked.clone(),
        });
        let key = Uuid::new_v4();
        state.shedder.queues.insert(key, lanes.clone());
        let shedder = state.shedder.clone();
        (Self { tx, lanes: lanes.clone(), shedder: shedder.clone() }, Inbox { rx, lanes, shedder, key })
    }

    pub(super) fn push(&self, msg: Message, peer: Option<Uuid>) -> bool {
        let cost = message_len(&msg) + MESSAGE_OVERHEAD;
        let meter = &self.lanes.meter;
        let socket = || reserve(&meter.socket, cost, meter.socket_limit);
        if !(socket() || peer.is_some_and(|peer| self.lanes.shed_for(peer, cost) && socket())) {
            return false;
        }
        let global = || reserve(&meter.global, cost, meter.global_limit);
        if !(global() || (peer.is_some() && self.shedder.make_room(&self.lanes, cost) && global())) {
            meter.socket.fetch_sub(cost, Ordering::AcqRel);
            return false;
        }
        self.enqueue(msg, meter.charge(Budget::Routed, cost), peer)
    }

    fn push_control(&self, msg: Message, peer: Option<Uuid>, attributed: bool) -> bool {
        let cost = message_len(&msg) + MESSAGE_OVERHEAD;
        let meter = &self.lanes.meter;
        if !reserve(&meter.control, cost, CONTROL_ALLOWANCE) {
            return false;
        }
        if attributed && !reserve(&meter.socket, cost, meter.socket_limit) {
            meter.control.fetch_sub(cost, Ordering::AcqRel);
            return false;
        }
        let budget = if attributed { Budget::Payload } else { Budget::Relay };
        self.enqueue(msg, meter.charge(budget, cost), peer)
    }

    fn enqueue(&self, msg: Message, charge: Charge, peer: Option<Uuid>) -> bool {
        let Some(peer) = peer else {
            return self.tx.send((msg, charge)).is_ok();
        };
        let queued = self.lanes.queue(peer, (msg, charge));
        if queued {
            self.lanes.ready.notify_one();
        }
        queued
    }

    pub(super) fn routed(&self, peer: Uuid, msg: Message) -> bool {
        self.push(msg, Some(peer))
    }

    pub(super) fn control(&self, msg: Message) {
        self.push_control(msg, None, false);
    }

    pub(super) fn json(&self, msg: &ServerMsg<'_>) {
        if let Ok(text) = serde_json::to_string(msg) {
            self.control(Message::Text(text.into()));
        }
    }

    pub(super) fn payload(&self, msg: &ServerMsg<'_>) {
        if let Ok(text) = serde_json::to_string(msg) {
            self.push_control(Message::Text(text.into()), None, true);
        }
    }

    pub(super) fn about(&self, peer: Uuid, msg: &ServerMsg<'_>) {
        if let Ok(text) = serde_json::to_string(msg) {
            self.push_control(Message::Text(text.into()), Some(peer), false);
        }
        self.lanes.purpose.notify_one();
    }

    pub(super) fn notice(&self, code: &str) {
        self.json(&err(code));
    }

    pub(super) fn close(&self) {
        self.control(Message::Close(None));
    }
}

pub(super) async fn write_loop(
    mut sink: SplitSink<WebSocket, Message>,
    mut inbox: Inbox,
    write_timeout: Duration,
    queue_age_limit: Duration,
) {
    let lanes = inbox.lanes.clone();
    let pump = async {
        while let Some((msg, queued_at, from_peer)) = inbox.next().await {
            if queued_at.elapsed() > queue_age_limit {
                if from_peer {
                    continue;
                }
                debug!("closing a socket that reads too slowly");
                break;
            }
            let closing = matches!(msg, Message::Close(_));
            let sent = tokio::time::timeout(write_timeout, sink.send(msg)).await;
            if closing || !matches!(sent, Ok(Ok(()))) {
                break;
            }
        }
    };
    let shed = tokio::select! {
        () = pump => false,
        () = lanes.stop.notified() => true,
    };
    drop(inbox);
    if !shed {
        let _ = tokio::time::timeout(write_timeout, sink.close()).await;
    }
}
