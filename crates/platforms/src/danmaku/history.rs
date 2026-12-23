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

/// A combo's sender and ID. TikTok's combo IDs are clock times in milliseconds,
/// which two senders can share.
type ComboKey = (i64, i64);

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
    combos: FxHashMap<ComboKey, u32>,
    combo_order: VecDeque<ComboKey>,
    named_combos: FxHashMap<String, u32>,
    named_combo_order: VecDeque<String>,
}

impl Default for Received {
    fn default() -> Self {
        Self {
            messages: BoundedIdSet::new(MESSAGE_CAPACITY),
            combos: FxHashMap::default(),
            combo_order: VecDeque::new(),
            named_combos: FxHashMap::default(),
            named_combo_order: VecDeque::new(),
        }
    }
}

impl DanmuHistory {
    /// Records a message ID and returns whether it is new.
    pub(crate) fn insert_message(&self, id: i64) -> bool {
        self.0.lock().messages.insert(id)
    }

    /// Records a gift combo's running total and returns how many gifts are new.
    pub(crate) fn advance_combo(&self, sender: i64, id: i64, total: u32) -> u32 {
        let mut received = self.0.lock();
        let recorded = received.combo_total((sender, id));
        let added = total.saturating_sub(*recorded);
        *recorded += added;
        added
    }

    /// Records a string-keyed gift combo's running total and returns how many
    /// gifts are new.
    ///
    /// Used by platforms whose combo key is an opaque string (such as RedBook's
    /// `comb_key`) rather than an integer pair.
    pub(crate) fn advance_named_combo(&self, key: &str, total: u32) -> u32 {
        let mut received = self.0.lock();
        if let Some(recorded) = received.named_combos.get_mut(key) {
            let added = total.saturating_sub(*recorded);
            *recorded += added;
            return added;
        }
        received.insert_named_combo(key.to_owned(), total);
        total
    }

    /// Like [`advance_combo`](Self::advance_combo), for combos without an ID of
    /// their own: `id` stands for all combos of one kind, and a total that did
    /// not grow is the start of the next one.
    pub(crate) fn advance_restarting_combo(&self, sender: i64, id: i64, total: u32) -> u32 {
        let mut received = self.0.lock();
        let recorded = received.combo_total((sender, id));
        let previous = std::mem::replace(recorded, total);
        total
            .checked_sub(previous)
            .filter(|added| *added > 0)
            .unwrap_or(total)
    }
}

impl Received {
    /// The recorded total of a combo, zero for a new one.
    fn combo_total(&mut self, key: ComboKey) -> &mut u32 {
        if !self.combos.contains_key(&key) {
            self.combo_order.push_back(key);
            if self.combo_order.len() > COMBO_CAPACITY
                && let Some(oldest) = self.combo_order.pop_front()
            {
                self.combos.remove(&oldest);
            }
        }
        self.combos.entry(key).or_default()
    }

    fn insert_named_combo(&mut self, key: String, total: u32) {
        self.named_combo_order.push_back(key.clone());
        if self.named_combo_order.len() > COMBO_CAPACITY
            && let Some(oldest) = self.named_combo_order.pop_front()
        {
            self.named_combos.remove(&oldest);
        }
        self.named_combos.insert(key, total);
    }
}
