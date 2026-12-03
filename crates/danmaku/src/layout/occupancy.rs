//! Uniform discrete track fast-path ($O(T)$) and pixel-row segment tree ($O(\log H)$) occupancy engine.

/// Result of querying a lane in [`ScrollOccupancy`] or [`FixedOccupancy`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaneQuery {
    /// Non-overlapping lane found at the returned coordinate (`y` for top/scroll, bottom edge `pos_y` for bottom).
    Available(usize),
    /// No non-overlapping lane was free; returned coordinate is the earliest-clearing fallback lane.
    Fallback(usize),
}

impl LaneQuery {
    /// Extract the lane coordinate regardless of whether it was available or a fallback.
    #[inline]
    pub fn pos(self) -> usize {
        match self {
            Self::Available(y) | Self::Fallback(y) => y,
        }
    }

    /// Return `true` if a non-overlapping lane was found.
    #[cfg(test)]
    #[inline]
    pub fn is_available(self) -> bool {
        matches!(self, Self::Available(_))
    }
}

/// Dual-path scrolling occupancy tracker (`R2L` or `L2R`).
///
/// Tracks two timestamps per vertical pixel row `0..rows`:
/// - `enter_clear_ms`: earliest timestamp when the entry screen edge is clear of the prior tail.
/// - `exit_clear_ms`: timestamp when the prior tail finishes exiting the far screen edge.
///
/// While every active placed danmaku shares a single line height, occupancy stays in the L1-resident
/// `UniformScrollTracks` representation ($O(T)$ over ~20–30 tracks). On the first active write with
/// a differing height, it seamlessly materializes into [`ScrollSegTree`] ($O(\log H)$) with zero
/// state loss. Read-only queries never mutate state or break the uniform fast path.
#[derive(Debug, Clone)]
pub struct ScrollOccupancy {
    rows: usize,
    inner: ScrollInner,
}

#[derive(Debug, Clone)]
enum ScrollInner {
    Empty,
    Uniform(UniformScrollTracks),
    SegTree(ScrollSegTree),
}

#[derive(Debug, Clone)]
struct UniformScrollTracks {
    track_h: usize,
    tracks: Vec<(i64, i64)>,
}

impl ScrollOccupancy {
    /// Create an empty scrolling occupancy tracker covering pixel rows `0..rows` (`rows >= 1`).
    pub fn new(rows: usize) -> Self {
        Self {
            rows: rows.max(1),
            inner: ScrollInner::Empty,
        }
    }

    /// Find the lowest vertical start row `y` in `0..=(rows - h)` where every pixel row in
    /// `y..y + h` satisfies `enter_clear_ms <= need_enter_ms && exit_clear_ms <= need_exit_ms`.
    ///
    /// If no non-overlapping lane exists, returns [`LaneQuery::Fallback`] with the leftmost row in
    /// `0..=(rows - h)` having the minimum `enter_clear_ms`.
    pub fn find_lane(&self, height: usize, need_enter_ms: i64, need_exit_ms: i64) -> LaneQuery {
        let eff_h = height.clamp(1, self.rows);
        let max_start_y = self.rows - eff_h;

        match &self.inner {
            ScrollInner::Empty => LaneQuery::Available(0),
            ScrollInner::Uniform(uniform) => {
                if eff_h == uniform.track_h {
                    let mut best_track = 0usize;
                    let mut best_enter = i64::MAX;
                    for (t, &(enter, exit)) in uniform.tracks.iter().enumerate() {
                        if enter <= need_enter_ms && exit <= need_exit_ms {
                            return LaneQuery::Available(t * uniform.track_h);
                        }
                        if enter < best_enter {
                            best_enter = enter;
                            best_track = t;
                        }
                    }
                    LaneQuery::Fallback(best_track * uniform.track_h)
                } else {
                    uniform.find_lane_cross_height(self.rows, eff_h, need_enter_ms, need_exit_ms)
                }
            }
            ScrollInner::SegTree(tree) => {
                tree.find_lane(eff_h, max_start_y, need_enter_ms, need_exit_ms)
            }
        }
    }

    /// Record occupancy over pixel rows `start_y..start_y + height` with `(new_enter_ms, new_exit_ms)`.
    ///
    /// When `is_fallback` is `true` and every candidate window across `0..=(rows - height)` shares
    /// the exact same window-maximum `enter_clear_ms`, occupancy is cleared first so simultaneous
    /// equal-width bursts cascade across all tracks instead of stacking onto track `0`.
    ///
    /// Callers must only invoke this for active (unblocked) danmaku.
    pub fn occupy(
        &mut self,
        start_y: usize,
        height: usize,
        new_enter_ms: i64,
        new_exit_ms: i64,
        is_fallback: bool,
    ) {
        let eff_h = height.clamp(1, self.rows);
        let start = start_y.min(self.rows - eff_h);
        let end = start + eff_h;

        match &mut self.inner {
            ScrollInner::Empty => {
                if start.is_multiple_of(eff_h) {
                    let track_count = (self.rows / eff_h).max(1);
                    let mut tracks = vec![(i64::MIN, i64::MIN); track_count];
                    let slot = start / eff_h;
                    if slot < tracks.len() {
                        tracks[slot] = (new_enter_ms, new_exit_ms);
                        self.inner = ScrollInner::Uniform(UniformScrollTracks {
                            track_h: eff_h,
                            tracks,
                        });
                        return;
                    }
                }
                let mut tree = ScrollSegTree::new(self.rows);
                tree.range_set(start, end, new_enter_ms, new_exit_ms);
                self.inner = ScrollInner::SegTree(tree);
            }
            ScrollInner::Uniform(uniform) => {
                if eff_h == uniform.track_h && start.is_multiple_of(uniform.track_h) {
                    let slot = start / uniform.track_h;
                    if slot < uniform.tracks.len() {
                        if is_fallback
                            && let Some(&(first_enter, _)) = uniform.tracks.first()
                            && uniform.tracks.iter().all(|&(e, _)| e == first_enter)
                        {
                            uniform.tracks.fill((i64::MIN, i64::MIN));
                        }
                        uniform.tracks[slot] = (new_enter_ms, new_exit_ms);
                        return;
                    }
                }
                let mut tree = uniform.materialize(self.rows);
                if is_fallback && tree.all_windows_tied(eff_h, self.rows - eff_h) {
                    tree.range_set(0, self.rows, i64::MIN, i64::MIN);
                }
                tree.range_set(start, end, new_enter_ms, new_exit_ms);
                self.inner = ScrollInner::SegTree(tree);
            }
            ScrollInner::SegTree(tree) => {
                if is_fallback && tree.all_windows_tied(eff_h, self.rows - eff_h) {
                    tree.range_set(0, self.rows, i64::MIN, i64::MIN);
                }
                tree.range_set(start, end, new_enter_ms, new_exit_ms);
            }
        }
    }

    /// Return `true` when currently backed by the general pixel-row segment tree.
    #[cfg(test)]
    fn is_segtree(&self) -> bool {
        matches!(self.inner, ScrollInner::SegTree(_))
    }
}

impl UniformScrollTracks {
    /// Query a uniform-track state with an arbitrary `eff_h != track_h` without materializing.
    ///
    /// Because every pixel inside `[t * track_h, (t + 1) * track_h)` has identical occupancy,
    /// the smallest valid `y` and the smallest fallback `y` always align to `t * track_h`.
    fn find_lane_cross_height(
        &self,
        rows: usize,
        eff_h: usize,
        need_enter_ms: i64,
        need_exit_ms: i64,
    ) -> LaneQuery {
        let th = self.track_h;
        let num_tracks = self.tracks.len();
        let mut t = 0usize;

        while t * th + eff_h <= rows {
            let y = t * th;
            let end_track = (y + eff_h).div_ceil(th).min(num_tracks);
            let mut blocked_at = None;
            for (k, &(enter, exit)) in self.tracks.iter().enumerate().take(end_track).skip(t) {
                if enter > need_enter_ms || exit > need_exit_ms {
                    blocked_at = Some(k);
                }
            }
            match blocked_at {
                None => return LaneQuery::Available(y),
                Some(k) => t = k + 1,
            }
        }

        // Fallback: leftmost track boundary in `0..=(rows - eff_h)` minimizing window max enter_clear_ms.
        let mut best_y = 0usize;
        let mut best_enter = i64::MAX;
        let mut candidate_t = 0usize;
        while candidate_t * th + eff_h <= rows {
            let y = candidate_t * th;
            let end_track = (y + eff_h).div_ceil(th).min(num_tracks);
            let mut win_max = i64::MIN;
            for &(enter, _) in self.tracks.iter().take(end_track).skip(candidate_t) {
                win_max = win_max.max(enter);
            }
            if win_max < best_enter {
                best_enter = win_max;
                best_y = y;
            }
            candidate_t += 1;
        }
        LaneQuery::Fallback(best_y)
    }

    /// Materialize the discrete uniform tracks into a full pixel-row [`ScrollSegTree`].
    fn materialize(&self, rows: usize) -> ScrollSegTree {
        let mut tree = ScrollSegTree::new(rows);
        for (t, &(enter, exit)) in self.tracks.iter().enumerate() {
            if enter != i64::MIN || exit != i64::MIN {
                let start = t * self.track_h;
                let end = (start + self.track_h).min(rows);
                tree.range_set(start, end, enter, exit);
            }
        }
        tree
    }
}

#[derive(Debug, Clone, Copy)]
struct ScrollNode {
    max_enter: i64,
    max_exit: i64,
    min_enter: i64,
    min_exit: i64,
    lazy: Option<(i64, i64)>,
}

impl ScrollNode {
    const EMPTY: Self = Self {
        max_enter: i64::MIN,
        max_exit: i64::MIN,
        min_enter: i64::MIN,
        min_exit: i64::MIN,
        lazy: None,
    };
}

/// Power-of-two lazy max/min segment tree over `0..rows` for scrolling danmaku occupancy.
#[derive(Debug, Clone)]
pub struct ScrollSegTree {
    rows: usize,
    size: usize,
    nodes: Vec<ScrollNode>,
}

impl ScrollSegTree {
    /// Construct an empty segment tree covering `0..rows` (`rows >= 1`).
    pub fn new(rows: usize) -> Self {
        let rows = rows.max(1);
        let size = rows.next_power_of_two();
        Self {
            rows,
            size,
            nodes: vec![ScrollNode::EMPTY; size * 2],
        }
    }

    /// Assign `(enter_ms, exit_ms)` to all pixel rows in `l..r`.
    pub fn range_set(&mut self, l: usize, r: usize, enter_ms: i64, exit_ms: i64) {
        let qr = r.min(self.rows);
        if l >= qr {
            return;
        }
        self.set_rec(1, 0, self.size, l, qr, enter_ms, exit_ms);
    }

    /// Find the lowest `y` in `0..=max_start_y` where `range_max(y..y + h)` satisfies both
    /// `need_enter_ms` and `need_exit_ms`, or return [`LaneQuery::Fallback`] via
    /// [`Self::find_min_window_enter_y`].
    pub fn find_lane(
        &self,
        height: usize,
        max_start_y: usize,
        need_enter_ms: i64,
        need_exit_ms: i64,
    ) -> LaneQuery {
        // Fast reject when every pixel row on screen is blocked.
        let root = self.nodes[1];
        if self.rows == self.size
            && (root.min_enter > need_enter_ms || root.min_exit > need_exit_ms)
        {
            return LaneQuery::Fallback(self.find_min_window_enter_y(height, max_start_y));
        }

        let mut y = 0usize;
        while y <= max_start_y {
            match self.find_rightmost_bad(
                1,
                0,
                self.size,
                y,
                y + height,
                need_enter_ms,
                need_exit_ms,
            ) {
                None => return LaneQuery::Available(y),
                Some(bad_row) => {
                    y = bad_row + 1;
                }
            }
        }
        LaneQuery::Fallback(self.find_min_window_enter_y(height, max_start_y))
    }

    /// Find the leftmost pixel row `y` in `0..=max_start_y` minimizing the window maximum
    /// `enter_clear_ms` across `y..(y + height)`.
    pub fn find_min_window_enter_y(&self, height: usize, max_start_y: usize) -> usize {
        self.find_min_window_enter(height, max_start_y).0
    }

    /// Return `true` when every candidate window `y..(y + height)` for `y in 0..=max_start_y`
    /// shares the exact same window-maximum `enter_clear_ms`.
    ///
    /// Because the union of `[y, y + eff_h)` over `y in 0..=(rows - eff_h)` covers `[0, rows)`,
    /// the maximum of `win_max(y)` across all candidate windows equals `nodes[1].max_enter`,
    /// while the minimum is achieved at a run boundary returned by `find_min_window_enter`.
    pub fn all_windows_tied(&self, height: usize, max_start_y: usize) -> bool {
        self.find_min_window_enter(height, max_start_y).1 == self.nodes[1].max_enter
    }

    fn find_min_window_enter(&self, height: usize, max_start_y: usize) -> (usize, i64) {
        let eff_h = height.clamp(1, self.rows);
        let mut runs = Vec::new();
        self.collect_enter_runs(1, 0, self.size, &mut runs);
        let mut best_y = 0usize;
        let mut best_max = i64::MAX;
        let mut right_idx = 0usize;
        for left_idx in 0..runs.len() {
            let cand_y = runs[left_idx].0;
            if cand_y > max_start_y || cand_y + eff_h > self.rows {
                break;
            }
            let win_end = cand_y + eff_h;
            if right_idx < left_idx {
                right_idx = left_idx;
            }
            while right_idx + 1 < runs.len() && runs[right_idx].1 < win_end {
                right_idx += 1;
            }
            let mut win_max = i64::MIN;
            for run in &runs[left_idx..=right_idx] {
                if run.2 > win_max {
                    win_max = run.2;
                }
            }
            if win_max < best_max {
                best_max = win_max;
                best_y = cand_y;
            }
        }
        (best_y, best_max)
    }

    fn collect_enter_runs(
        &self,
        idx: usize,
        nl: usize,
        nr: usize,
        out: &mut Vec<(usize, usize, i64)>,
    ) {
        if nl >= self.rows {
            return;
        }
        let clamped_nr = nr.min(self.rows);
        let node = self.nodes[idx];
        if node.lazy.is_some() || nl + 1 == nr || node.min_enter == node.max_enter {
            if let Some(last) = out.last_mut()
                && last.2 == node.max_enter
            {
                last.1 = clamped_nr;
            } else {
                out.push((nl, clamped_nr, node.max_enter));
            }
            return;
        }
        let mid = (nl + nr) / 2;
        self.collect_enter_runs(idx * 2, nl, mid, out);
        if mid < self.rows {
            self.collect_enter_runs(idx * 2 + 1, mid, nr, out);
        }
    }

    #[inline]
    fn apply_node(&mut self, idx: usize, enter_ms: i64, exit_ms: i64) {
        let n = &mut self.nodes[idx];
        n.max_enter = enter_ms;
        n.max_exit = exit_ms;
        n.min_enter = enter_ms;
        n.min_exit = exit_ms;
        n.lazy = Some((enter_ms, exit_ms));
    }

    #[inline]
    fn push(&mut self, idx: usize) {
        if let Some((enter_ms, exit_ms)) = self.nodes[idx].lazy.take() {
            self.apply_node(idx * 2, enter_ms, exit_ms);
            self.apply_node(idx * 2 + 1, enter_ms, exit_ms);
        }
    }

    #[inline]
    fn pull(&mut self, idx: usize) {
        let left = self.nodes[idx * 2];
        let right = self.nodes[idx * 2 + 1];
        let n = &mut self.nodes[idx];
        n.max_enter = left.max_enter.max(right.max_enter);
        n.max_exit = left.max_exit.max(right.max_exit);
        n.min_enter = left.min_enter.min(right.min_enter);
        n.min_exit = left.min_exit.min(right.min_exit);
    }

    #[allow(clippy::too_many_arguments)]
    fn set_rec(
        &mut self,
        idx: usize,
        nl: usize,
        nr: usize,
        ql: usize,
        qr: usize,
        enter_ms: i64,
        exit_ms: i64,
    ) {
        if ql <= nl && nr <= qr {
            self.apply_node(idx, enter_ms, exit_ms);
            return;
        }
        self.push(idx);
        let mid = (nl + nr) / 2;
        if ql < mid {
            self.set_rec(idx * 2, nl, mid, ql, qr, enter_ms, exit_ms);
        }
        if qr > mid {
            self.set_rec(idx * 2 + 1, mid, nr, ql, qr, enter_ms, exit_ms);
        }
        self.pull(idx);
    }

    #[allow(clippy::too_many_arguments)]
    fn find_rightmost_bad(
        &self,
        idx: usize,
        nl: usize,
        nr: usize,
        ql: usize,
        qr: usize,
        need_enter_ms: i64,
        need_exit_ms: i64,
    ) -> Option<usize> {
        let node = self.nodes[idx];
        if node.max_enter <= need_enter_ms && node.max_exit <= need_exit_ms {
            return None;
        }
        // When every row in this node is bad (which also covers any lazy or leaf bad node),
        // the rightmost bad row in `[nl, nr) ∩ [ql, qr)` is `min(nr, qr) - 1`.
        if node.min_enter > need_enter_ms || node.min_exit > need_exit_ms {
            return Some(nr.min(qr) - 1);
        }
        let mid = (nl + nr) / 2;
        if qr > mid
            && let Some(pos) =
                self.find_rightmost_bad(idx * 2 + 1, mid, nr, ql, qr, need_enter_ms, need_exit_ms)
        {
            return Some(pos);
        }
        if ql < mid {
            return self.find_rightmost_bad(idx * 2, nl, mid, ql, qr, need_enter_ms, need_exit_ms);
        }
        None
    }
}

#[derive(Debug, Clone, Copy)]
struct FixedNode {
    max_end: i64,
    min_end: i64,
    lazy: Option<i64>,
}

impl FixedNode {
    const EMPTY: Self = Self {
        max_end: i64::MIN,
        min_end: i64::MIN,
        lazy: None,
    };
}

/// Shared pixel-row occupancy tracker for `Top` and `Bottom` stationary danmaku over `0..hold_rows`.
///
/// Lazily allocates its segment tree on the first active write so streams without fixed danmaku
/// incur zero allocation overhead.
#[derive(Debug, Clone)]
pub struct FixedOccupancy {
    rows: usize,
    tree: Option<FixedSegTree>,
}

impl FixedOccupancy {
    /// Create an empty fixed-danmaku occupancy tracker over `0..hold_rows` (`hold_rows >= 1`).
    pub fn new(hold_rows: usize) -> Self {
        Self {
            rows: hold_rows.max(1),
            tree: None,
        }
    }

    /// Find the lowest top edge `y` in `0..=(hold_rows - h)` where `range_max(y..y + h) <= now_ms`.
    ///
    /// If full, returns [`LaneQuery::Fallback`] with the leftmost `y` in `0..=(hold_rows - h)`
    /// having the earliest `end_ms`.
    pub fn find_top(&self, height: usize, now_ms: i64) -> LaneQuery {
        let eff_h = height.clamp(1, self.rows);
        match &self.tree {
            None => LaneQuery::Available(0),
            Some(tree) => tree.find_top(eff_h, now_ms),
        }
    }

    /// Find the highest bottom edge `pos_y` in `h..=hold_rows` (occupying `(pos_y - h)..pos_y`)
    /// where `range_max((pos_y - h)..pos_y) <= now_ms`.
    ///
    /// If full, scans from the bottom and returns [`LaneQuery::Fallback`] with the highest
    /// `pos_y` in `h..=hold_rows` having the earliest `end_ms`.
    pub fn find_bottom(&self, height: usize, now_ms: i64) -> LaneQuery {
        let eff_h = height.clamp(1, self.rows);
        match &self.tree {
            None => LaneQuery::Available(self.rows),
            Some(tree) => tree.find_bottom(eff_h, now_ms),
        }
    }

    /// Record occupancy over pixel rows `top_row..top_row + height` with expiration `end_ms`.
    ///
    /// When `is_fallback` is `true` and every candidate window across `0..hold_rows` shares the
    /// exact same window-maximum expiration time, occupancy is cleared first so simultaneous
    /// bursts cascade across all tracks instead of stacking onto a single lane.
    ///
    /// Callers must only invoke this for active (unblocked) danmaku.
    pub fn occupy(&mut self, top_row: usize, height: usize, end_ms: i64, is_fallback: bool) {
        let eff_h = height.clamp(1, self.rows);
        let start = top_row.min(self.rows - eff_h);
        let end = start + eff_h;
        let tree = self
            .tree
            .get_or_insert_with(|| FixedSegTree::new(self.rows));
        if is_fallback && tree.all_windows_tied(eff_h) {
            tree.range_set(0, self.rows, i64::MIN);
        }
        tree.range_set(start, end, end_ms);
    }
}

#[derive(Debug, Clone)]
struct FixedSegTree {
    rows: usize,
    size: usize,
    nodes: Vec<FixedNode>,
}

impl FixedSegTree {
    fn new(rows: usize) -> Self {
        let rows = rows.max(1);
        let size = rows.next_power_of_two();
        Self {
            rows,
            size,
            nodes: vec![FixedNode::EMPTY; size * 2],
        }
    }

    fn range_set(&mut self, l: usize, r: usize, end_ms: i64) {
        let qr = r.min(self.rows);
        if l >= qr {
            return;
        }
        self.set_rec(1, 0, self.size, l, qr, end_ms);
    }

    fn find_top(&self, eff_h: usize, now_ms: i64) -> LaneQuery {
        let max_start_y = self.rows - eff_h;
        let mut y = 0usize;
        while y <= max_start_y {
            match self.find_rightmost_gt(1, 0, self.size, y, y + eff_h, now_ms) {
                None => return LaneQuery::Available(y),
                Some(bad_row) => {
                    y = bad_row + 1;
                }
            }
        }
        LaneQuery::Fallback(self.find_min_top_window(eff_h).0)
    }

    fn find_min_top_window(&self, eff_h: usize) -> (usize, i64) {
        let mut runs = Vec::new();
        self.collect_runs(1, 0, self.size, &mut runs);
        let mut best_y = 0usize;
        let mut best_max = i64::MAX;
        let mut right_idx = 0usize;
        for left_idx in 0..runs.len() {
            let cand_y = runs[left_idx].0;
            let win_end = cand_y + eff_h;
            if win_end > self.rows {
                break;
            }
            if right_idx < left_idx {
                right_idx = left_idx;
            }
            while right_idx + 1 < runs.len() && runs[right_idx].1 < win_end {
                right_idx += 1;
            }
            let mut win_max = i64::MIN;
            for run in &runs[left_idx..=right_idx] {
                if run.2 > win_max {
                    win_max = run.2;
                }
            }
            if win_max < best_max {
                best_max = win_max;
                best_y = cand_y;
            }
        }
        (best_y, best_max)
    }

    fn all_windows_tied(&self, eff_h: usize) -> bool {
        self.find_min_top_window(eff_h).1 == self.nodes[1].max_end
    }

    fn find_bottom(&self, eff_h: usize, now_ms: i64) -> LaneQuery {
        let mut pos_y = self.rows;
        while pos_y >= eff_h {
            match self.find_leftmost_gt(1, 0, self.size, pos_y - eff_h, pos_y, now_ms) {
                None => return LaneQuery::Available(pos_y),
                Some(bad_row) => {
                    pos_y = bad_row;
                }
            }
        }
        let mut runs = Vec::new();
        self.collect_runs(1, 0, self.size, &mut runs);
        let mut best_pos_y = self.rows;
        let mut best_max = i64::MAX;
        let mut left_idx = runs.len().saturating_sub(1);
        for right_idx in (0..runs.len()).rev() {
            let cand_pos_y = runs[right_idx].1;
            if cand_pos_y < eff_h {
                break;
            }
            let win_start = cand_pos_y - eff_h;
            if left_idx > right_idx {
                left_idx = right_idx;
            }
            while left_idx > 0 && runs[left_idx].0 > win_start {
                left_idx -= 1;
            }
            let mut win_max = i64::MIN;
            for run in &runs[left_idx..=right_idx] {
                if run.2 > win_max {
                    win_max = run.2;
                }
            }
            if win_max < best_max {
                best_max = win_max;
                best_pos_y = cand_pos_y;
            }
        }
        LaneQuery::Fallback(best_pos_y)
    }

    fn collect_runs(&self, idx: usize, nl: usize, nr: usize, out: &mut Vec<(usize, usize, i64)>) {
        if nl >= self.rows {
            return;
        }
        let clamped_nr = nr.min(self.rows);
        let node = self.nodes[idx];
        if node.lazy.is_some() || nl + 1 == nr || node.min_end == node.max_end {
            if let Some(last) = out.last_mut()
                && last.2 == node.max_end
            {
                last.1 = clamped_nr;
            } else {
                out.push((nl, clamped_nr, node.max_end));
            }
            return;
        }
        let mid = (nl + nr) / 2;
        self.collect_runs(idx * 2, nl, mid, out);
        if mid < self.rows {
            self.collect_runs(idx * 2 + 1, mid, nr, out);
        }
    }

    #[inline]
    fn apply_node(&mut self, idx: usize, end_ms: i64) {
        let n = &mut self.nodes[idx];
        n.max_end = end_ms;
        n.min_end = end_ms;
        n.lazy = Some(end_ms);
    }

    #[inline]
    fn push(&mut self, idx: usize) {
        if let Some(end_ms) = self.nodes[idx].lazy.take() {
            self.apply_node(idx * 2, end_ms);
            self.apply_node(idx * 2 + 1, end_ms);
        }
    }

    #[inline]
    fn pull(&mut self, idx: usize) {
        let left = self.nodes[idx * 2];
        let right = self.nodes[idx * 2 + 1];
        let n = &mut self.nodes[idx];
        n.max_end = left.max_end.max(right.max_end);
        n.min_end = left.min_end.min(right.min_end);
    }

    fn set_rec(&mut self, idx: usize, nl: usize, nr: usize, ql: usize, qr: usize, end_ms: i64) {
        if ql <= nl && nr <= qr {
            self.apply_node(idx, end_ms);
            return;
        }
        self.push(idx);
        let mid = (nl + nr) / 2;
        if ql < mid {
            self.set_rec(idx * 2, nl, mid, ql, qr, end_ms);
        }
        if qr > mid {
            self.set_rec(idx * 2 + 1, mid, nr, ql, qr, end_ms);
        }
        self.pull(idx);
    }

    fn find_rightmost_gt(
        &self,
        idx: usize,
        nl: usize,
        nr: usize,
        ql: usize,
        qr: usize,
        now_ms: i64,
    ) -> Option<usize> {
        let node = self.nodes[idx];
        if node.max_end <= now_ms {
            return None;
        }
        if node.min_end > now_ms {
            return Some(nr.min(qr) - 1);
        }
        let mid = (nl + nr) / 2;
        if qr > mid
            && let Some(pos) = self.find_rightmost_gt(idx * 2 + 1, mid, nr, ql, qr, now_ms)
        {
            return Some(pos);
        }
        if ql < mid {
            return self.find_rightmost_gt(idx * 2, nl, mid, ql, qr, now_ms);
        }
        None
    }

    fn find_leftmost_gt(
        &self,
        idx: usize,
        nl: usize,
        nr: usize,
        ql: usize,
        qr: usize,
        now_ms: i64,
    ) -> Option<usize> {
        let node = self.nodes[idx];
        if node.max_end <= now_ms {
            return None;
        }
        if node.min_end > now_ms {
            return Some(ql.max(nl));
        }
        let mid = (nl + nr) / 2;
        if ql < mid
            && let Some(pos) = self.find_leftmost_gt(idx * 2, nl, mid, ql, qr, now_ms)
        {
            return Some(pos);
        }
        if qr > mid {
            return self.find_leftmost_gt(idx * 2 + 1, mid, nr, ql, qr, now_ms);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uniform_fast_path_and_segtree_transition_are_equivalent() {
        let rows = 120;
        let mut dual = ScrollOccupancy::new(rows);
        let mut ref_tree = ScrollSegTree::new(rows);

        // Uniform height 38 placements keep dual in the fast path.
        let steps = [
            (38usize, 0i64, 5000i64, 2000i64, 12000i64),
            (38, 100, 5100, 1500, 12100),
            (38, 200, 5200, 3000, 12200),
            // Full screen (3 tracks of 38 = 114 <= 120): fallback picks earliest enter (track 1 = y 38, enter 1500)
            (38, 500, 5500, 2500, 12500),
            // Cross-height query BEFORE mutating must match segtree AND stay in uniform mode
        ];

        for &(h, need_e, need_x, new_e, new_x) in &steps {
            let d = dual.find_lane(h, need_e, need_x);
            let r = ref_tree.find_lane(h, rows - h, need_e, need_x);
            assert_eq!(d, r);
            dual.occupy(d.pos(), h, new_e, new_x, !d.is_available());
            ref_tree.range_set(r.pos(), r.pos() + h, new_e, new_x);
            assert!(!dual.is_segtree());
        }

        // Cross-height read-only query does not trigger segtree materialization
        let probe_d = dual.find_lane(20, 1600, 13000);
        let probe_r = ref_tree.find_lane(20, rows - 20, 1600, 13000);
        assert_eq!(probe_d, probe_r);
        assert!(!dual.is_segtree());

        // Active mixed-height write triggers seamless materialization into segtree
        let mixed_h = 20usize;
        let d_mixed = dual.find_lane(mixed_h, 2100, 13000);
        let r_mixed = ref_tree.find_lane(mixed_h, rows - mixed_h, 2100, 13000);
        assert_eq!(d_mixed, r_mixed);
        dual.occupy(d_mixed.pos(), mixed_h, 4000, 14100, !d_mixed.is_available());
        ref_tree.range_set(r_mixed.pos(), r_mixed.pos() + mixed_h, 4000, 14100);
        assert!(dual.is_segtree());

        // Subsequent queries of varying heights remain 100% identical to reference segtree
        for &(h, need_e, need_x, new_e, new_x) in &[
            (18usize, 2200i64, 13000i64, 3500i64, 14200i64),
            (50, 2300, 13000, 6000, 14300),
            (38, 1000, 1000, 7000, 15000),
        ] {
            let d = dual.find_lane(h, need_e, need_x);
            let r = ref_tree.find_lane(h, rows - h, need_e, need_x);
            assert_eq!(d, r);
            dual.occupy(d.pos(), h, new_e, new_x, !d.is_available());
            ref_tree.range_set(r.pos(), r.pos() + h, new_e, new_x);
        }

        // Non-monotonic track sequence `[2000, 1000, 9000]` with cross-height fallback `eff_h = 50`:
        // window `[0..50)` has max 2000 while `[38..88)` spans into track 2 (`max = 9000`),
        // so both Uniform and SegTree must pick `Fallback(0)`.
        let mut nm_dual = ScrollOccupancy::new(120);
        let mut nm_tree = ScrollSegTree::new(120);
        for (y, enter) in [(0usize, 2000i64), (38, 1000), (76, 9000)] {
            nm_dual.occupy(y, 38, enter, 15000, false);
            nm_tree.range_set(y, y + 38, enter, 15000);
        }
        assert!(!nm_dual.is_segtree());
        assert_eq!(nm_dual.find_lane(50, 500, 500), LaneQuery::Fallback(0));
        assert_eq!(
            nm_tree.find_lane(50, 120 - 50, 500, 500),
            LaneQuery::Fallback(0)
        );
    }

    #[test]
    fn fixed_occupancy_shared_top_bottom_and_exact_bottom_bounds() {
        let hold_rows = 100;
        let mut fixed = FixedOccupancy::new(hold_rows);

        // Top 1 occupies 0..38 until 6000
        let t1 = fixed.find_top(38, 1000);
        assert_eq!(t1, LaneQuery::Available(0));
        fixed.occupy(0, 38, 6000, false);

        // Bottom 1 occupies 62..100 (pos_y = 100) until 5000
        let b1 = fixed.find_bottom(38, 1000);
        assert_eq!(b1, LaneQuery::Available(100));
        fixed.occupy(100 - 38, 38, 5000, false);

        // Remaining gap is 38..62 (24px): a 38px Bottom item cannot fit, must fallback to pos_y = 100 (end=5000 < 6000)
        let b2 = fixed.find_bottom(38, 1500);
        assert_eq!(b2, LaneQuery::Fallback(100));
        assert!((38..=hold_rows).contains(&b2.pos()));

        // A 24px Top item fits cleanly into the shared middle gap 38..62
        let t2 = fixed.find_top(24, 1500);
        assert_eq!(t2, LaneQuery::Available(38));
        fixed.occupy(38, 24, 7000, false);

        // After b1 expires at t = 5000, rows 62..100 become free for BOTH Top and Bottom!
        let t3 = fixed.find_top(38, 5000);
        assert_eq!(t3, LaneQuery::Available(62));
        let b3 = fixed.find_bottom(38, 5000);
        assert_eq!(b3, LaneQuery::Available(100));

        // Exact top-edge bottom fallback (`pos_y == eff_h`, no underflow):
        let mut full_fixed = FixedOccupancy::new(80);
        full_fixed.occupy(0, 40, 2000, false);
        full_fixed.occupy(40, 40, 9000, false);
        let bf = full_fixed.find_bottom(40, 500);
        assert_eq!(bf, LaneQuery::Fallback(40));
        assert_eq!(bf.pos() - 40, 0);
    }

    #[test]
    fn tied_fallback_bursts_cascade_across_uniform_segtree_and_fixed_tracks() {
        // 1. UniformScrollTracks: 9 simultaneous equal-width items across 3 tracks (`0, 38, 76`).
        let mut uniform_occ = ScrollOccupancy::new(120);
        let mut uniform_lanes = Vec::new();
        for _ in 0..9 {
            let q = uniform_occ.find_lane(38, 0, 5000);
            uniform_occ.occupy(q.pos(), 38, 2000, 12000, !q.is_available());
            assert!(!uniform_occ.is_segtree());
            uniform_lanes.push(q);
        }
        assert_eq!(
            uniform_lanes,
            vec![
                LaneQuery::Available(0),
                LaneQuery::Available(38),
                LaneQuery::Available(76),
                LaneQuery::Fallback(0),
                LaneQuery::Available(38),
                LaneQuery::Available(76),
                LaneQuery::Fallback(0),
                LaneQuery::Available(38),
                LaneQuery::Available(76),
            ]
        );

        // 2. ScrollSegTree: force materialization via an off-grid expired placement, then send
        // 9 simultaneous equal-width items at `t = 1000`.
        let mut seg_occ = ScrollOccupancy::new(120);
        seg_occ.occupy(1, 20, 100, 200, false);
        assert!(seg_occ.is_segtree());

        let mut seg_lanes = Vec::new();
        for _ in 0..9 {
            let q = seg_occ.find_lane(38, 1000, 6000);
            seg_occ.occupy(q.pos(), 38, 3000, 13000, !q.is_available());
            assert!(seg_occ.is_segtree());
            seg_lanes.push(q.pos());
        }
        assert_eq!(seg_lanes, vec![0, 38, 76, 0, 38, 76, 0, 38, 76]);

        // 3. FixedOccupancy `Top`: 6 simultaneous items on `hold_rows = 100`, `h = 30` (`0, 30, 60`).
        let mut top_occ = FixedOccupancy::new(100);
        let mut top_lanes = Vec::new();
        for _ in 0..6 {
            let q = top_occ.find_top(30, 0);
            top_occ.occupy(q.pos(), 30, 5000, !q.is_available());
            top_lanes.push(q.pos());
        }
        assert_eq!(top_lanes, vec![0, 30, 60, 0, 30, 60]);

        // 4. FixedOccupancy `Bottom`: 6 simultaneous items on `hold_rows = 100`, `h = 30`
        // cascade bottom-up across `pos_y = 100, 70, 40`.
        let mut btm_occ = FixedOccupancy::new(100);
        let mut btm_lanes = Vec::new();
        for _ in 0..6 {
            let q = btm_occ.find_bottom(30, 0);
            btm_occ.occupy(q.pos() - 30, 30, 5000, !q.is_available());
            btm_lanes.push(q.pos());
        }
        assert_eq!(btm_lanes, vec![100, 70, 40, 100, 70, 40]);
    }
}
