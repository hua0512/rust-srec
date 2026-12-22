//! Recordings whose chat link is down while collection keeps reconnecting.
//!
//! Runtime state of the running collections, shown on the streamer and read by
//! the health check.

use std::collections::HashMap;
use std::sync::Arc;

use jiff::Timestamp;
use parking_lot::Mutex;
use tokio::sync::broadcast;

/// Undelivered changes a slow subscriber may fall behind by. Changes are
/// transitions, not per-attempt repeats, so this covers every recording of a
/// large installation losing its link at once.
const CHANGE_CAPACITY: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DanmuOutage {
    pub session_id: String,
    pub since: Timestamp,
}

/// A streamer's chat link went down (`since`), or is no longer down (`None`)
/// because it works again or the collection ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DanmuOutageChange {
    pub streamer_id: String,
    pub since: Option<Timestamp>,
}

/// Per-streamer outages, with a change feed for live clients.
pub struct DanmuOutages {
    outages: Mutex<HashMap<String, DanmuOutage>>,
    changes: broadcast::Sender<DanmuOutageChange>,
}

impl Default for DanmuOutages {
    fn default() -> Self {
        Self {
            outages: Mutex::default(),
            changes: broadcast::channel(CHANGE_CAPACITY).0,
        }
    }
}

impl DanmuOutages {
    /// Show an outage of the session's chat link until the result is dropped.
    pub(crate) fn begin(
        self: &Arc<Self>,
        streamer_id: &str,
        session_id: &str,
    ) -> OutageRegistration {
        let outage = DanmuOutage {
            session_id: session_id.to_owned(),
            since: Timestamp::now(),
        };
        let mut outages = self.outages.lock();
        outages.insert(streamer_id.to_owned(), outage.clone());
        self.publish(streamer_id, Some(outage.since));
        OutageRegistration {
            outages: Arc::clone(self),
            streamer_id: streamer_id.to_owned(),
            outage,
        }
    }

    /// Since when the streamer's chat link has been down, if it is.
    pub fn since(&self, streamer_id: &str) -> Option<Timestamp> {
        self.outages
            .lock()
            .get(streamer_id)
            .map(|outage| outage.since)
    }

    pub fn current(&self) -> Vec<DanmuOutage> {
        self.outages.lock().values().cloned().collect()
    }

    /// Changes applied after this call; the current outages come from
    /// [`Self::since`].
    pub fn subscribe(&self) -> broadcast::Receiver<DanmuOutageChange> {
        self.changes.subscribe()
    }

    /// Called with the map locked, so subscribers see changes in the order
    /// they were applied.
    fn publish(&self, streamer_id: &str, since: Option<Timestamp>) {
        let change = DanmuOutageChange {
            streamer_id: streamer_id.to_owned(),
            since,
        };
        // Fails only without subscribers, the normal state with no client
        // connected; the map stays the source of truth either way.
        if self.changes.send(change).is_err() {
            tracing::trace!(streamer_id, "No live client for a danmu outage change");
        }
    }
}

/// One outage, shown for as long as this lives. Owned by the collection, so
/// no way for it to end can leave its outage behind.
pub(crate) struct OutageRegistration {
    outages: Arc<DanmuOutages>,
    streamer_id: String,
    outage: DanmuOutage,
}

impl Drop for OutageRegistration {
    fn drop(&mut self) {
        let mut outages = self.outages.outages.lock();
        // A newer collection of the streamer may have replaced the entry.
        if outages.get(&self.streamer_id) == Some(&self.outage) {
            outages.remove(&self.streamer_id);
            self.outages.publish(&self.streamer_id, None);
        }
    }
}
