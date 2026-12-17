use orca_protocol::DaemonNotification;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::broadcast;

pub const EVENT_BUS_CAPACITY: usize = 2048;

/// Global daemon broadcast bus fanning out typed `DaemonNotification`s to subscribed RPC clients.
#[derive(Clone)]
pub struct EventBus {
    tx: broadcast::Sender<DaemonNotification>,
    seq: Arc<AtomicU64>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

impl EventBus {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(EVENT_BUS_CAPACITY);
        Self {
            tx,
            seq: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn publish(&self, notif: DaemonNotification) -> u64 {
        let seq = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.tx.send(notif);
        seq
    }

    pub fn subscribe(&self) -> broadcast::Receiver<DaemonNotification> {
        self.tx.subscribe()
    }

    pub fn current_seq(&self) -> u64 {
        self.seq.load(Ordering::SeqCst)
    }
}
