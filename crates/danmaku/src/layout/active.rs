//! Sliding active-danmaku min-heap and hash table for $O(\log W)$ screen density and repeat dedup.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::hash::{Hash, Hasher};

use rustc_hash::{FxHashMap, FxHasher};
use smallvec::SmallVec;

use crate::model::{DanmakuRecord, StringArena};

/// Sliding window of currently visible normal and Mode-7 special danmaku.
///
/// Maintains:
/// - A min-heap keyed by `end_ms` for amortized $O(\log W)$ expiration eviction.
/// - An exact-verified `FxHashMap` keyed by 64-bit text hash for $O(1)$ `BlockReasons::REPEAT`
///   deduplication without hash-collision false positives.
#[derive(Debug, Default)]
pub(crate) struct ActiveWindow {
    heap: BinaryHeap<Reverse<(i64, usize, Option<u64>)>>,
    by_text_hash: FxHashMap<u64, SmallVec<[usize; 2]>>,
}

impl ActiveWindow {
    /// Create an empty active window.
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Compute the `FxHasher` 64-bit hash of a danmaku text slice.
    #[inline]
    pub(crate) fn hash_text(text: &str) -> u64 {
        let mut hasher = FxHasher::default();
        text.hash(&mut hasher);
        hasher.finish()
    }

    /// Evict all active entries whose `end_ms <= now_ms`.
    #[inline]
    pub(crate) fn evict_expired(&mut self, now_ms: i64) {
        while let Some(&Reverse((end_ms, item_idx, text_hash_opt))) = self.heap.peek() {
            if end_ms > now_ms {
                break;
            }
            self.heap.pop();
            if let Some(hash) = text_hash_opt
                && let Some(bucket) = self.by_text_hash.get_mut(&hash)
            {
                if let Some(pos) = bucket.iter().position(|&id| id == item_idx) {
                    bucket.swap_remove(pos);
                }
                if bucket.is_empty() {
                    self.by_text_hash.remove(&hash);
                }
            }
        }
    }

    /// Return `true` if any currently active normal danmaku has exact text `text`.
    #[cfg(test)]
    #[inline]
    pub(crate) fn contains_text(
        &self,
        text: &str,
        items: &[DanmakuRecord],
        arena: &StringArena,
    ) -> bool {
        let hash = Self::hash_text(text);
        self.contains_text_with_hash(text, hash, items, arena)
    }

    /// Return `true` if any currently active normal danmaku matches `text` using a precomputed `hash`.
    #[inline]
    pub(crate) fn contains_text_with_hash(
        &self,
        text: &str,
        hash: u64,
        items: &[DanmakuRecord],
        arena: &StringArena,
    ) -> bool {
        let Some(bucket) = self.by_text_hash.get(&hash) else {
            return false;
        };
        bucket.iter().any(|&idx| {
            items
                .get(idx)
                .is_some_and(|item| arena.get(item.text) == text)
        })
    }

    /// Number of currently active (on-screen) normal + special danmaku.
    #[inline]
    pub(crate) fn active_count(&self) -> usize {
        self.heap.len()
    }

    /// Insert a newly active danmaku expiring at `end_ms`.
    ///
    /// Pass `Some(hash)` for normal danmaku when repeat deduplication is enabled, or `None` for
    /// Mode-7 special danmaku or when repeat deduplication is disabled.
    #[inline]
    pub(crate) fn insert(&mut self, end_ms: i64, item_idx: usize, text_hash_opt: Option<u64>) {
        self.heap.push(Reverse((end_ms, item_idx, text_hash_opt)));
        if let Some(hash) = text_hash_opt {
            self.by_text_hash.entry(hash).or_default().push(item_idx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        BASELINE_FONT_SIZE, BlockReasons, NormalMode, Pool, RecordPayload, TextSpan, WHITE_RGB,
    };

    fn push_text(pool: &mut Pool, time_ms: i64, text: &str) -> usize {
        let span = pool.arena.intern(text).unwrap();
        let idx = pool.items.len();
        pool.push_record(DanmakuRecord {
            time_ms,
            seq: 0,
            fontsize: BASELINE_FONT_SIZE,
            color: WHITE_RGB,
            blocked: BlockReasons::empty(),
            has_user: false,
            user_uid: None,
            user_id_raw: TextSpan::EMPTY,
            user_name: TextSpan::EMPTY,
            text: span,
            payload: RecordPayload::Normal(NormalMode::R2L),
        })
        .unwrap();
        idx
    }

    #[test]
    fn active_window_tracks_density_repeat_and_eviction() {
        let mut pool = Pool::default();
        let i0 = push_text(&mut pool, 1000, "666");
        let i1 = push_text(&mut pool, 2000, "草");
        let i2 = push_text(&mut pool, 3000, "special");

        let mut win = ActiveWindow::new();
        win.insert(6000, i0, Some(ActiveWindow::hash_text("666")));
        win.insert(8000, i1, Some(ActiveWindow::hash_text("草")));
        // Special item counts toward active_count without adding to text dedup map
        win.insert(5000, i2, None);

        assert_eq!(win.active_count(), 3);
        assert!(win.contains_text("666", &pool.items, &pool.arena));
        assert!(win.contains_text("草", &pool.items, &pool.arena));
        assert!(!win.contains_text("special", &pool.items, &pool.arena));

        // Evict at 5000 -> special (5000) evicted
        win.evict_expired(5000);
        assert_eq!(win.active_count(), 2);
        assert!(win.contains_text("666", &pool.items, &pool.arena));

        // Evict at 6000 -> "666" evicted, "草" remains
        win.evict_expired(6000);
        assert_eq!(win.active_count(), 1);
        assert!(!win.contains_text("666", &pool.items, &pool.arena));
        assert!(win.contains_text("草", &pool.items, &pool.arena));

        // Evict at 8000 -> empty
        win.evict_expired(8000);
        assert_eq!(win.active_count(), 0);
        assert!(!win.contains_text("草", &pool.items, &pool.arena));

        // Synthetic hash collision must be rejected by exact arena slice verification.
        let i_alpha = push_text(&mut pool, 0, "alpha");
        let beta_hash = ActiveWindow::hash_text("beta");
        win.insert(9000, i_alpha, Some(beta_hash));
        assert!(!win.contains_text_with_hash("beta", beta_hash, &pool.items, &pool.arena));
    }
}
