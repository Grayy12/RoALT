use std::time::Duration;

use futures_util::{Sink, SinkExt};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message as WsMsg;
use uuid::Uuid;

use super::{DropSignal, fits_frame, rpc_error, wrap_binary};
use crate::remote::crypto::SessionCipher;
use crate::remote::offline::Goodbye;
use crate::remote::protocol::{RemoteEvent, encode_json};

const SEND_TIMEOUT: Duration = Duration::from_secs(10);
pub(super) const OUTBOUND_QUEUE: usize = 64;
pub(super) const PREVIEW_BACKLOG: usize = 8;

pub(super) struct LastWord(pub(super) Goodbye, pub(super) Option<DropSignal>);

pub(super) struct Outbound {
    pub(super) queue: mpsc::Sender<WsMsg>,
    last_words: mpsc::Sender<LastWord>,
}

impl Outbound {
    pub(super) fn lanes() -> (Self, mpsc::Receiver<WsMsg>, mpsc::Receiver<LastWord>) {
        let (queue, queued) = mpsc::channel(OUTBOUND_QUEUE);
        let (last_words, spoken) = mpsc::channel(4);
        (Self { queue, last_words }, queued, spoken)
    }

    pub(super) fn spawn<S>(mut sink: S) -> (Self, tokio::task::JoinHandle<()>)
    where
        S: Sink<WsMsg> + Unpin + Send + 'static,
        S::Error: Send,
    {
        let (out, mut queued, mut spoken) = Self::lanes();
        let writer = tokio::spawn(async move {
            loop {
                let (msg, _until_sent) = tokio::select! {
                    biased;
                    Some(LastWord(why, until_sent)) = spoken.recv() => (WsMsg::Text(why.message().to_string().into()), until_sent),
                    Some(msg) = queued.recv() => (msg, None),
                    else => break,
                };
                let closing = matches!(msg, WsMsg::Close(_));
                let sent = tokio::time::timeout(SEND_TIMEOUT, sink.send(msg)).await;
                if closing || !matches!(sent, Ok(Ok(()))) {
                    break;
                }
            }
        });
        (out, writer)
    }

    pub(super) async fn send(&self, msg: WsMsg) {
        let _ = self.queue.send(msg).await;
    }

    pub(super) fn offer(&self, msg: WsMsg) -> bool {
        self.queue.max_capacity() - self.queue.capacity() < PREVIEW_BACKLOG && self.queue.try_send(msg).is_ok()
    }

    pub(super) async fn text(&self, value: serde_json::Value) {
        self.send(WsMsg::Text(value.to_string().into())).await;
    }

    pub(super) async fn close(&self) {
        self.send(WsMsg::Close(None)).await;
    }

    pub(super) async fn goodbye(&self, why: Goodbye, until_sent: Option<DropSignal>) {
        let _ = self.last_words.send(LastWord(why, until_sent)).await;
    }
}

pub(super) fn oversized(ev: &RemoteEvent, len: usize) -> Option<RemoteEvent> {
    log::warn!("remote: a {len}-byte event is over the relay's frame cap");
    match ev {
        RemoteEvent::RpcResult { req_id, .. } => {
            Some(rpc_error(*req_id, "too_large", "The answer is too big to send to the dashboard.".into()))
        }
        RemoteEvent::Snapshot { .. } => Some(RemoteEvent::Notice {
            error: true,
            message:
                "This PC has more data than Remote can send in one go. Close some clients and reload the dashboard."
                    .into(),
        }),
        _ => Some(RemoteEvent::Notice {
            error: true,
            message:
                "An update from this PC was too big to send, so what you see may be out of date. Reload the dashboard."
                    .into(),
        }),
    }
}

fn sealed_frame(vid: Uuid, cipher: &mut SessionCipher, ev: &RemoteEvent) -> Option<WsMsg> {
    let pt = encode_json(ev)?;
    if !fits_frame(pt.len()) {
        let small = encode_json(&oversized(ev, pt.len())?)?;
        return cipher.seal(&small).ok().map(|ct| wrap_binary(vid, &ct));
    }
    cipher.seal(&pt).ok().map(|ct| wrap_binary(vid, &ct))
}

pub(super) async fn send_event_to(out: &Outbound, vid: Uuid, cipher: &mut SessionCipher, ev: &RemoteEvent) {
    if let Some(frame) = sealed_frame(vid, cipher, ev) {
        out.send(frame).await;
    }
}
