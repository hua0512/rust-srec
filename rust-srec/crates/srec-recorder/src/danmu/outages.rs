//! Recordings whose chat link is down while collection keeps reconnecting, or
//! signed out because no selected account could be used.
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

/// What is wrong with a streamer's chat link; the default is nothing, which
/// also stands for a streamer without a collection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DanmuLink {
    pub down_since: Option<Timestamp>,
    /// Chat was meant to use an account, and none could be used.
    pub signed_out: bool,
}

/// The state of a streamer's chat link after it changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DanmuOutageChange {
    pub streamer_id: String,
    pub link: DanmuLink,
}

#[derive(Default)]
struct Links {
    down: HashMap<String, DanmuOutage>,
    /// Session of each streamer whose chat is signed out.
    signed_out: HashMap<String, String>,
}

impl Links {
    fn get(&self, streamer_id: &str) -> DanmuLink {
        DanmuLink {
            down_since: self.down.get(streamer_id).map(|outage| outage.since),
            signed_out: self.signed_out.contains_key(streamer_id),
        }
    }
}

/// Per-streamer outages, with a change feed for live clients.
pub struct DanmuOutages {
    links: Mutex<Links>,
    changes: broadcast::Sender<DanmuOutageChange>,
}

impl Default for DanmuOutages {
    fn default() -> Self {
        Self {
            links: Mutex::default(),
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
        let mut links = self.links.lock();
        links.down.insert(streamer_id.to_owned(), outage.clone());
        self.publish(streamer_id, &links);
        OutageRegistration {
            outages: Arc::clone(self),
            streamer_id: streamer_id.to_owned(),
            outage,
        }
    }

    /// Show the session's chat as signed out until the result is dropped.
    pub(crate) fn begin_signed_out(
        self: &Arc<Self>,
        streamer_id: &str,
        session_id: &str,
    ) -> SignedOutRegistration {
        let mut links = self.links.lock();
        links
            .signed_out
            .insert(streamer_id.to_owned(), session_id.to_owned());
        self.publish(streamer_id, &links);
        SignedOutRegistration {
            outages: Arc::clone(self),
            streamer_id: streamer_id.to_owned(),
            session_id: session_id.to_owned(),
        }
    }

    pub fn link(&self, streamer_id: &str) -> DanmuLink {
        self.links.lock().get(streamer_id)
    }

    /// The links that are down.
    pub fn current(&self) -> Vec<DanmuOutage> {
        self.links.lock().down.values().cloned().collect()
    }

    /// Changes applied after this call; the current state comes from
    /// [`Self::link`].
    pub fn subscribe(&self) -> broadcast::Receiver<DanmuOutageChange> {
        self.changes.subscribe()
    }

    /// Called with the map locked, so subscribers see changes in the order
    /// they were applied.
    fn publish(&self, streamer_id: &str, links: &Links) {
        let change = DanmuOutageChange {
            streamer_id: streamer_id.to_owned(),
            link: links.get(streamer_id),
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
        let mut links = self.outages.links.lock();
        // A newer collection of the streamer may have replaced the entry.
        if links.down.get(&self.streamer_id) == Some(&self.outage) {
            links.down.remove(&self.streamer_id);
            self.outages.publish(&self.streamer_id, &links);
        }
    }
}

/// A signed-out chat, shown for as long as this lives. A session holds at most
/// one: a second would lose its entry when the first is dropped.
pub(crate) struct SignedOutRegistration {
    outages: Arc<DanmuOutages>,
    streamer_id: String,
    session_id: String,
}

impl Drop for SignedOutRegistration {
    fn drop(&mut self) {
        let mut links = self.outages.links.lock();
        // A newer collection of the streamer may have replaced the entry.
        if links.signed_out.get(&self.streamer_id) == Some(&self.session_id) {
            links.signed_out.remove(&self.streamer_id);
            self.outages.publish(&self.streamer_id, &links);
        }
    }
}
