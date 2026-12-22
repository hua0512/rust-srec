//! What a recording has already received, kept across its connections.

use std::collections::VecDeque;
use std::sync::Arc;

use parking_lot::Mutex;
use rustc_hash::FxHashMap;

use crate::danmaku::websocket::BoundedIdSet;

/// Number of recent message IDs remembered to drop server re-deliveries.
const MESSAGE_CAPACITY: usize = 2048;
/// Number of recent gift combos whose totals are remembered. A combo ends within
/// seconds of its last tap, so this covers minutes of the busiest rooms.
const COMBO_CAPACITY: usize = 1024;

/// Messages and gifts a recording has already received.
///
/// Servers send recent messages again after a reconnect. Clones share their
/// contents, so connections opened with clones of one
/// [`ConnectionConfig`](crate::danmaku::ConnectionConfig) can tell those apart
/// from new ones.
#[derive(Debug, Clone, Default)]
pub struct DanmuHistory(Arc<Mutex<Received>>);

#[derive(Debug)]
struct Received {
    messages: BoundedIdSet<i64>,
    combos: FxHashMap<i64, u32>,
    combo_order: VecDeque<i64>,
}

impl Default for Received {
    fn default() -> Self {
        Self {
            messages: BoundedIdSet::new(MESSAGE_CAPACITY),
            combos: FxHashMap::default(),
            combo_order: VecDeque::new(),
        }
    }
}

impl DanmuHistory {
    /// Records a message ID and returns whether it is new.
    pub(crate) fn insert_message(&self, id: i64) -> bool {
        self.0.lock().messages.insert(id)
    }

    /// Records a gift combo's running total and returns how many gifts are new.
    pub(crate) fn advance_combo(&self, id: i64, total: u32) -> u32 {
        let mut received = self.0.lock();
        let Received {
            combos,
            combo_order,
            ..
        } = &mut *received;
        let recorded = combos.entry(id).or_insert_with(|| {
            combo_order.push_back(id);
            0
        });
        let added = total.saturating_sub(*recorded);
        *recorded += added;
        if combo_order.len() > COMBO_CAPACITY
            && let Some(oldest) = combo_order.pop_front()
        {
            combos.remove(&oldest);
        }
        added
    }
}
