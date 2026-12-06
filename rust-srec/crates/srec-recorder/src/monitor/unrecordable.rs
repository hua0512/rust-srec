//! Runtime tracking of non-fatal unrecordable room diagnostics per streamer.

use std::collections::HashMap;

use parking_lot::Mutex;
use srec_core::domain::streamer::UnrecordableInfo;

/// Latest non-fatal unrecordable room diagnostic observed for each monitored
/// streamer. Cleared once a probe finds the room live or plainly offline, or
/// when the streamer stops being monitored.
#[derive(Default)]
pub struct UnrecordableRooms {
    entries: Mutex<HashMap<String, UnrecordableInfo>>,
}

impl UnrecordableRooms {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, streamer_id: &str) -> Option<UnrecordableInfo> {
        self.entries.lock().get(streamer_id).cloned()
    }

    pub fn set(&self, streamer_id: &str, info: UnrecordableInfo) {
        self.entries.lock().insert(streamer_id.to_owned(), info);
    }

    pub fn clear(&self, streamer_id: &str) {
        self.entries.lock().remove(streamer_id);
    }
}
