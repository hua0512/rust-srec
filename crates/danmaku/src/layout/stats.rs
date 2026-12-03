//! ASS vector statistics overlays (`HISTOGRAM` 212-bucket chart, `TABLE`, and 30s countdown toast).

use crate::config::{Config, ScrollSpeedMode, StatFlags};
use crate::layout::normal::compute_scroll_duration_ms;
use crate::layout::width::estimate_dimensions;
use crate::model::{
    AssEvent, AssEventBody, AssStyle, BASELINE_FONT_SIZE, MAX_ASS_MS, NormalMode, Pool,
    RecordPayload, duration_to_ass_ms, quantize_ass_ms,
};

/// Number of horizontal density buckets in the timeline histogram (`x = 21..=443`, step `2`).
const HISTOGRAM_BUCKETS: usize = 212;

/// Leftmost histogram bucket X coordinate.
const HIST_X_START: i32 = 21;

/// Rightmost histogram bucket X coordinate (`21 + 211 * 2`).
const HIST_X_END: i32 = 443;

/// Maximum bar height of the histogram polygon in pixels.
const HIST_MAX_HEIGHT: i32 = 110;

/// Baseline Y coordinate of the histogram when `TABLE` is enabled.
const HIST_BASE_Y_WITH_TABLE: i32 = 385;

/// Vertical shift applied to the histogram when `TABLE` is disabled (`385 - 255 = 130`).
const HIST_ONLY_Y_SHIFT: i32 = -255;

/// Duration of the closing countdown bar and toast in milliseconds.
const COUNTDOWN_MS: i64 = 30_000;

/// Maximum number of live table transition intervals emitted before adaptive coalescing kicks in.
const MAX_TABLE_INTERVALS: usize = 2_000;

/// Category index for the live statistics table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatCategory {
    R2L = 0,
    L2R = 1,
    Top = 2,
    Bottom = 3,
    Special = 4,
}

/// Active and blocked counters across all 5 danmaku categories plus `ALL`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct TableSnapshot {
    active_by_cat: [i64; 5],
    blocked_by_cat: [i64; 5],
}

impl TableSnapshot {
    fn total_active(&self) -> i64 {
        self.active_by_cat.iter().sum()
    }

    fn total_blocked(&self) -> i64 {
        self.blocked_by_cat.iter().sum()
    }
}

/// Normalized time span for one normal or Mode-7 special danmaku participating in statistics.
#[derive(Debug, Clone, Copy)]
struct StatItem {
    start_ms: i64,
    end_ms: i64,
    category: StatCategory,
    blocked: bool,
}

/// Generate ASS `danmakuFactory_stat` overlay events for `pool`.
pub(crate) fn build_stat_events(pool: &Pool, config: &Config) -> Vec<AssEvent> {
    if config.output.stat_mode.is_empty() {
        return Vec::new();
    }

    let scroll_ms = duration_to_ass_ms(config.scroll.scroll_time).max(10);
    let scroll_secs = scroll_ms as f64 / 1000.0;
    let fix_ms = duration_to_ass_ms(config.scroll.fix_time).max(10);
    let res_x = i32::try_from(config.canvas.resolution.width).unwrap_or(i32::MAX);
    let base_fs = i32::try_from(config.typography.font_size).unwrap_or(i32::MAX);

    // Filter strictly to Normal + Special items so `<gift>`, `<sc>`, and `<guard>` records
    // in live-stream pools never disable or corrupt `TABLE` / `HISTOGRAM`.
    let mut items = Vec::new();
    let mut max_end_ms = 0i64;

    for item in &pool.items {
        let (category, duration_ms) = match &item.payload {
            RecordPayload::Normal(mode @ (NormalMode::R2L | NormalMode::L2R)) => {
                let cat = match mode {
                    NormalMode::R2L => StatCategory::R2L,
                    NormalMode::L2R => StatCategory::L2R,
                    _ => unreachable!(),
                };
                let dur = if config.scroll.speed_mode == ScrollSpeedMode::ConstantDuration {
                    scroll_ms
                } else {
                    let text_hei = base_fs
                        .saturating_add(item.fontsize.saturating_sub(BASELINE_FONT_SIZE))
                        .max(1);
                    let user_prefix = if config.scroll.show_usernames && !item.user_name.is_empty()
                    {
                        Some(pool.arena.get(item.user_name))
                    } else {
                        None
                    };
                    let metrics = estimate_dimensions(
                        pool.arena.get(item.text),
                        user_prefix,
                        text_hei,
                        config.scroll.line_spacing,
                        config.scroll.width_mode,
                    );
                    compute_scroll_duration_ms(
                        scroll_ms,
                        scroll_secs,
                        res_x,
                        metrics.width,
                        text_hei,
                        config.scroll.speed_mode,
                    )
                };
                (cat, dur)
            }
            RecordPayload::Normal(NormalMode::Top) => (StatCategory::Top, fix_ms),
            RecordPayload::Normal(NormalMode::Bottom) => (StatCategory::Bottom, fix_ms),
            RecordPayload::Special(sp) => (
                StatCategory::Special,
                quantize_ass_ms(sp.params.exist_ms).max(10),
            ),
            _ => continue,
        };

        let start_ms = quantize_ass_ms(item.time_ms);
        let end_ms = start_ms.saturating_add(duration_ms).min(MAX_ASS_MS);
        if end_ms > max_end_ms {
            max_end_ms = end_ms;
        }
        items.push(StatItem {
            start_ms,
            end_ms,
            category,
            blocked: item.is_blocked(),
        });
    }

    if items.is_empty() || max_end_ms <= 0 {
        return Vec::new();
    }

    let show_table = config.output.stat_mode.contains(StatFlags::TABLE);
    let show_histogram = config.output.stat_mode.contains(StatFlags::HISTOGRAM);
    let y_shift = if show_table { 0 } else { HIST_ONLY_Y_SHIFT };

    let mut events = Vec::new();

    if show_table {
        build_table_events(&items, max_end_ms, &mut events);
    }

    if show_histogram {
        build_histogram_events(&items, max_end_ms, y_shift, &mut events);
    }

    let bottom_y = if show_histogram {
        HIST_BASE_Y_WITH_TABLE + y_shift
    } else {
        260
    };
    build_countdown_events(max_end_ms, bottom_y, &mut events);

    events
}

/// Emit the 212-bucket timeline density histogram (Layers 5, 6, 7, 8).
fn build_histogram_events(
    items: &[StatItem],
    max_end_ms: i64,
    y_shift: i32,
    events: &mut Vec<AssEvent>,
) {
    let mut all_diff = [0i64; HISTOGRAM_BUCKETS + 1];
    let mut blk_diff = [0i64; HISTOGRAM_BUCKETS + 1];

    for item in items {
        let start_b = bucket_index(item.start_ms, max_end_ms);
        let end_b = bucket_index(item.end_ms, max_end_ms).max(start_b);
        all_diff[start_b] += 1;
        all_diff[end_b + 1] -= 1;
        if item.blocked {
            blk_diff[start_b] += 1;
            blk_diff[end_b + 1] -= 1;
        }
    }

    let mut all_counts = [0i64; HISTOGRAM_BUCKETS];
    let mut blk_counts = [0i64; HISTOGRAM_BUCKETS];
    let mut running_all = 0i64;
    let mut running_blk = 0i64;
    let mut max_count = 0i64;
    let mut has_blocked = false;

    for i in 0..HISTOGRAM_BUCKETS {
        running_all += all_diff[i];
        running_blk += blk_diff[i];
        all_counts[i] = running_all.max(0);
        blk_counts[i] = running_blk.max(0);
        if all_counts[i] > max_count {
            max_count = all_counts[i];
        }
        if blk_counts[i] > 0 {
            has_blocked = true;
        }
    }

    let denom = max_count.max(1) as f64;
    let base_y = HIST_BASE_Y_WITH_TABLE + y_shift;
    let top_y = base_y - HIST_MAX_HEIGHT;

    // Layer 5: rounded translucent histogram backdrop.
    let panel_top = top_y - 5;
    let panel_btm = base_y + 5;
    let panel_path = rounded_rect_path(16, panel_top, 448, panel_btm, 8);
    events.push(AssEvent {
        is_comment: false,
        layer: 5,
        start_ms: 0,
        end_ms: max_end_ms,
        style: AssStyle::Stat,
        body: AssEventBody::Raw(format!(
            "{{\\an7\\pos(0,0)\\p1\\c&H202020\\1a&H55}}{panel_path}"
        )),
    });

    // Layer 6: all-danmaku filled density polygon closed at `base_y` (`385 + y_shift`).
    let all_poly = build_histogram_polygon(&all_counts, denom, base_y);
    events.push(AssEvent {
        is_comment: false,
        layer: 6,
        start_ms: 0,
        end_ms: max_end_ms,
        style: AssStyle::Stat,
        body: AssEventBody::Raw(format!(
            "{{\\an7\\pos(0,0)\\p1\\c&HE8A200\\1a&H33}}{all_poly}"
        )),
    });

    // Layer 7: blocked-danmaku filled density polygon closed at `base_y` (`385 + y_shift`).
    if has_blocked {
        let blk_poly = build_histogram_polygon(&blk_counts, denom, base_y);
        events.push(AssEvent {
            is_comment: false,
            layer: 7,
            start_ms: 0,
            end_ms: max_end_ms,
            style: AssStyle::Stat,
            body: AssEventBody::Raw(format!(
                "{{\\an7\\pos(0,0)\\p1\\c&H5050FF\\1a&H33}}{blk_poly}"
            )),
        });
    }

    // Layer 8: animated playhead cursor sweeping across `x = 21..=443`.
    events.push(AssEvent {
        is_comment: false,
        layer: 8,
        start_ms: 0,
        end_ms: max_end_ms,
        style: AssStyle::Stat,
        body: AssEventBody::Raw(format!(
            "{{\\an7\\move({HIST_X_START},{top_y},{HIST_X_END},{top_y})\\p1\\c&HFFFFFF\\1a&H22}}m 0 0 l 2 0 l 2 {HIST_MAX_HEIGHT} l 0 {HIST_MAX_HEIGHT}"
        )),
    });
}

fn bucket_index(time_ms: i64, max_end_ms: i64) -> usize {
    if time_ms <= 0 || max_end_ms <= 0 {
        return 0;
    }
    let scaled = (time_ms as i128 * HISTOGRAM_BUCKETS as i128) / max_end_ms as i128;
    scaled.clamp(0, (HISTOGRAM_BUCKETS - 1) as i128) as usize
}

fn build_histogram_polygon(counts: &[i64; HISTOGRAM_BUCKETS], denom: f64, base_y: i32) -> String {
    let mut path = String::with_capacity(HISTOGRAM_BUCKETS * 12 + 32);
    use std::fmt::Write as _;
    let _ = write!(path, "m {HIST_X_START} {base_y}");
    for (i, &cnt) in counts.iter().enumerate() {
        let x = HIST_X_START + (i as i32) * 2;
        let h = ((cnt as f64 / denom) * HIST_MAX_HEIGHT as f64)
            .round()
            .clamp(0.0, HIST_MAX_HEIGHT as f64) as i32;
        let y = base_y - h;
        let _ = write!(path, " l {x} {y}");
    }
    let _ = write!(path, " l {HIST_X_END} {base_y}");
    path
}

/// Emit the 8-row rounded alternating-color table (Layers 3, 4, 10) with live transition intervals.
fn build_table_events(items: &[StatItem], max_end_ms: i64, events: &mut Vec<AssEvent>) {
    const TABLE_X1: i32 = 16;
    const TABLE_X2: i32 = 448;
    const TABLE_Y0: i32 = 20;
    const ROW_H: i32 = 30;
    const NUM_ROWS: i32 = 8;

    let table_bottom = TABLE_Y0 + NUM_ROWS * ROW_H;

    // Layer 3: outer rounded frame.
    let outer_path = rounded_rect_path(TABLE_X1, TABLE_Y0, TABLE_X2, table_bottom, 8);
    events.push(AssEvent {
        is_comment: false,
        layer: 3,
        start_ms: 0,
        end_ms: max_end_ms,
        style: AssStyle::Stat,
        body: AssEventBody::Raw(format!(
            "{{\\an7\\pos(0,0)\\p1\\c&H202020\\1a&H44}}{outer_path}"
        )),
    });

    // Layer 4: 8 alternating-color row bands and static headers/labels.
    for row in 0..NUM_ROWS {
        let y1 = TABLE_Y0 + row * ROW_H;
        let y2 = y1 + ROW_H;
        let color = if row == 0 {
            "&H3C3C3C"
        } else if row % 2 == 1 {
            "&H2A2A2A"
        } else {
            "&H1E1E1E"
        };
        let row_path = if row == 0 {
            top_rounded_rect_path(TABLE_X1, y1, TABLE_X2, y2, 8)
        } else if row == NUM_ROWS - 1 {
            bottom_rounded_rect_path(TABLE_X1, y1, TABLE_X2, y2, 8)
        } else {
            format!("m {TABLE_X1} {y1} l {TABLE_X2} {y1} l {TABLE_X2} {y2} l {TABLE_X1} {y2}")
        };
        events.push(AssEvent {
            is_comment: false,
            layer: 4,
            start_ms: 0,
            end_ms: max_end_ms,
            style: AssStyle::Stat,
            body: AssEventBody::Raw(format!(
                "{{\\an7\\pos(0,0)\\p1\\c{color}\\1a&H55}}{row_path}"
            )),
        });
    }

    // Static column headers (row 0) and category labels (rows 1..=7).
    let header_y = TABLE_Y0 + ROW_H / 2;
    events.push(AssEvent {
        is_comment: false,
        layer: 4,
        start_ms: 0,
        end_ms: max_end_ms,
        style: AssStyle::Stat,
        body: AssEventBody::Raw(format!("{{\\an4\\pos(28,{header_y})\\b1\\c&HFFFFFF}}TYPE")),
    });
    events.push(AssEvent {
        is_comment: false,
        layer: 4,
        start_ms: 0,
        end_ms: max_end_ms,
        style: AssStyle::Stat,
        body: AssEventBody::Raw(format!(
            "{{\\an6\\pos(240,{header_y})\\b1\\c&HFFFFFF}}ACTIVE"
        )),
    });
    events.push(AssEvent {
        is_comment: false,
        layer: 4,
        start_ms: 0,
        end_ms: max_end_ms,
        style: AssStyle::Stat,
        body: AssEventBody::Raw(format!(
            "{{\\an6\\pos(340,{header_y})\\b1\\c&HFFFFFF}}BLOCKED"
        )),
    });
    events.push(AssEvent {
        is_comment: false,
        layer: 4,
        start_ms: 0,
        end_ms: max_end_ms,
        style: AssStyle::Stat,
        body: AssEventBody::Raw(format!(
            "{{\\an6\\pos(436,{header_y})\\b1\\c&HFFFFFF}}TOTAL"
        )),
    });

    let row_labels = [
        "ALL", "R to L", "L to R", "TOP", "BOTTOM", "SPECIAL", "PEAK",
    ];
    for (i, label) in row_labels.iter().enumerate() {
        let cy = TABLE_Y0 + (i as i32 + 1) * ROW_H + ROW_H / 2;
        events.push(AssEvent {
            is_comment: false,
            layer: 4,
            start_ms: 0,
            end_ms: max_end_ms,
            style: AssStyle::Stat,
            body: AssEventBody::Raw(format!("{{\\an4\\pos(28,{cy})\\c&HEEEEEE}}{label}")),
        });
    }

    // Build sorted transition deltas for all Normal + Special items.
    let mut transitions: Vec<(i64, StatCategory, bool, i64)> = Vec::with_capacity(items.len() * 2);
    for item in items {
        transitions.push((item.start_ms, item.category, item.blocked, 1));
        transitions.push((item.end_ms, item.category, item.blocked, -1));
    }
    transitions.sort_unstable_by_key(|t| t.0);

    // Apply deltas at each distinct timestamp to collect raw intervals.
    let mut raw_intervals: Vec<(i64, i64, TableSnapshot)> = Vec::new();
    let mut cur = TableSnapshot::default();
    if let Some(&(first_t, _, _, _)) = transitions.first()
        && first_t > 0
    {
        raw_intervals.push((0, first_t, cur));
    }
    let mut idx = 0usize;
    let mut peak_active = 0i64;
    let mut peak_blocked = 0i64;
    let mut peak_total = 0i64;

    while idx < transitions.len() {
        let t = transitions[idx].0;
        while idx < transitions.len() && transitions[idx].0 == t {
            let (_, cat, blocked, delta) = transitions[idx];
            if blocked {
                cur.blocked_by_cat[cat as usize] += delta;
            } else {
                cur.active_by_cat[cat as usize] += delta;
            }
            idx += 1;
        }
        peak_active = peak_active.max(cur.total_active());
        peak_blocked = peak_blocked.max(cur.total_blocked());
        peak_total = peak_total.max(cur.total_active() + cur.total_blocked());

        let next_t = if idx < transitions.len() {
            transitions[idx].0
        } else {
            max_end_ms
        };
        if next_t > t {
            if let Some(last) = raw_intervals.last_mut()
                && last.2 == cur
                && last.1 == t
            {
                last.1 = next_t;
            } else {
                raw_intervals.push((t, next_t, cur));
            }
        }
    }

    // Static peak summary row (Row 7) on Layer 10.
    let peak_y = TABLE_Y0 + 7 * ROW_H + ROW_H / 2;
    events.push(AssEvent {
        is_comment: false,
        layer: 10,
        start_ms: 0,
        end_ms: max_end_ms,
        style: AssStyle::Stat,
        body: AssEventBody::Raw(format!(
            "{{\\an6\\pos(240,{peak_y})\\c&H99FF99}}{peak_active}"
        )),
    });
    events.push(AssEvent {
        is_comment: false,
        layer: 10,
        start_ms: 0,
        end_ms: max_end_ms,
        style: AssStyle::Stat,
        body: AssEventBody::Raw(format!(
            "{{\\an6\\pos(340,{peak_y})\\c&H8080FF}}{peak_blocked}"
        )),
    });
    events.push(AssEvent {
        is_comment: false,
        layer: 10,
        start_ms: 0,
        end_ms: max_end_ms,
        style: AssStyle::Stat,
        body: AssEventBody::Raw(format!(
            "{{\\an6\\pos(436,{peak_y})\\c&HFFFFFF}}{peak_total}"
        )),
    });

    // Coalesce ultra-dense transition intervals if a massive stream exceeds MAX_TABLE_INTERVALS.
    let intervals = coalesce_table_intervals(raw_intervals, max_end_ms);

    // Layer 10: live counts per category across each transition interval.
    for (start_ms, end_ms, snap) in intervals {
        let rows: [(i32, i64, i64); 6] = [
            (1, snap.total_active(), snap.total_blocked()),
            (
                2,
                snap.active_by_cat[StatCategory::R2L as usize],
                snap.blocked_by_cat[StatCategory::R2L as usize],
            ),
            (
                3,
                snap.active_by_cat[StatCategory::L2R as usize],
                snap.blocked_by_cat[StatCategory::L2R as usize],
            ),
            (
                4,
                snap.active_by_cat[StatCategory::Top as usize],
                snap.blocked_by_cat[StatCategory::Top as usize],
            ),
            (
                5,
                snap.active_by_cat[StatCategory::Bottom as usize],
                snap.blocked_by_cat[StatCategory::Bottom as usize],
            ),
            (
                6,
                snap.active_by_cat[StatCategory::Special as usize],
                snap.blocked_by_cat[StatCategory::Special as usize],
            ),
        ];

        for (row_idx, active_cnt, blocked_cnt) in rows {
            let cy = TABLE_Y0 + row_idx * ROW_H + ROW_H / 2;
            let total_cnt = active_cnt + blocked_cnt;
            events.push(AssEvent {
                is_comment: false,
                layer: 10,
                start_ms,
                end_ms,
                style: AssStyle::Stat,
                body: AssEventBody::Raw(format!("{{\\an6\\pos(240,{cy})\\c&HFFFFFF}}{active_cnt}")),
            });
            events.push(AssEvent {
                is_comment: false,
                layer: 10,
                start_ms,
                end_ms,
                style: AssStyle::Stat,
                body: AssEventBody::Raw(format!(
                    "{{\\an6\\pos(340,{cy})\\c&H8080FF}}{blocked_cnt}"
                )),
            });
            events.push(AssEvent {
                is_comment: false,
                layer: 10,
                start_ms,
                end_ms,
                style: AssStyle::Stat,
                body: AssEventBody::Raw(format!("{{\\an6\\pos(436,{cy})\\c&HDDDDDD}}{total_cnt}")),
            });
        }
    }
}

fn coalesce_table_intervals(
    raw: Vec<(i64, i64, TableSnapshot)>,
    max_end_ms: i64,
) -> Vec<(i64, i64, TableSnapshot)> {
    if raw.len() <= MAX_TABLE_INTERVALS {
        return raw;
    }

    let min_step_ms = quantize_ass_ms((max_end_ms / MAX_TABLE_INTERVALS as i64).max(10)).max(10);
    let mut merged: Vec<(i64, i64, TableSnapshot)> = Vec::with_capacity(MAX_TABLE_INTERVALS);

    for (start_ms, end_ms, snap) in raw {
        if let Some(last) = merged.last_mut()
            && (last.2 == snap || (end_ms - last.0) < min_step_ms)
        {
            last.1 = end_ms;
            last.2 = snap;
            continue;
        }
        merged.push((start_ms, end_ms, snap));
    }
    merged
}

/// Emit the 30-second closing countdown toast and shrinking bar using [`AssStyle::Stat`].
fn build_countdown_events(max_end_ms: i64, bottom_y: i32, events: &mut Vec<AssEvent>) {
    let start_ms = (max_end_ms - COUNTDOWN_MS).max(0);
    if max_end_ms <= start_ms {
        return;
    }

    let bar_y = bottom_y + 10;
    let bar_h = 24;
    let bar_x1 = 16;
    let bar_x2 = 448;
    let bar_w = bar_x2 - bar_x1;

    // Backdrop bar (Layer 9)
    let bg_path = rounded_rect_path(bar_x1, bar_y, bar_x2, bar_y + bar_h, 6);
    events.push(AssEvent {
        is_comment: false,
        layer: 9,
        start_ms,
        end_ms: max_end_ms,
        style: AssStyle::Stat,
        body: AssEventBody::Raw(format!(
            "{{\\an7\\pos(0,0)\\p1\\c&H202020\\1a&H44}}{bg_path}"
        )),
    });

    // Animated shrinking progress bar (Layer 10)
    let duration_ms = max_end_ms - start_ms;
    events.push(AssEvent {
        is_comment: false,
        layer: 10,
        start_ms,
        end_ms: max_end_ms,
        style: AssStyle::Stat,
        body: AssEventBody::Raw(format!(
            "{{\\an7\\pos({bar_x1},{bar_y})\\clip({bar_x1},{bar_y},{bar_x2},{bar_btm})\\t(0,{duration_ms},\\clip({bar_x1},{bar_y},{bar_x1},{bar_btm}))\\p1\\c&HE8A200\\1a&H33}}m 0 0 l {bar_w} 0 l {bar_w} {bar_h} l 0 {bar_h}",
            bar_btm = bar_y + bar_h,
        )),
    });

    // Closing countdown toast text (Layer 10, explicitly using `AssStyle::Stat` — never `Default`).
    let text_x = (bar_x1 + bar_x2) / 2;
    let text_y = bar_y + bar_h / 2;
    let secs = (duration_ms + 999) / 1000;
    events.push(AssEvent {
        is_comment: false,
        layer: 10,
        start_ms,
        end_ms: max_end_ms,
        style: AssStyle::Stat,
        body: AssEventBody::Raw(format!(
            "{{\\an5\\pos({text_x},{text_y})\\fs16\\c&HFFFFFF}}Stat overlay closing in {secs}s"
        )),
    });
}

fn rounded_rect_path(x1: i32, y1: i32, x2: i32, y2: i32, r: i32) -> String {
    let hr = r / 2;
    format!(
        "m {x1} {y1_r} b {x1} {y1_hr} {x1_hr} {y1} {x1_r} {y1} l {x2_r} {y1} b {x2_hr} {y1} {x2} {y1_hr} {x2} {y1_r} l {x2} {y2_r} b {x2} {y2_hr} {x2_hr} {y2} {x2_r} {y2} l {x1_r} {y2} b {x1_hr} {y2} {x1} {y2_hr} {x1} {y2_r}",
        x1_r = x1 + r,
        x1_hr = x1 + hr,
        x2_r = x2 - r,
        x2_hr = x2 - hr,
        y1_r = y1 + r,
        y1_hr = y1 + hr,
        y2_r = y2 - r,
        y2_hr = y2 - hr,
    )
}

fn top_rounded_rect_path(x1: i32, y1: i32, x2: i32, y2: i32, r: i32) -> String {
    let hr = r / 2;
    format!(
        "m {x1} {y1_r} b {x1} {y1_hr} {x1_hr} {y1} {x1_r} {y1} l {x2_r} {y1} b {x2_hr} {y1} {x2} {y1_hr} {x2} {y1_r} l {x2} {y2} l {x1} {y2}",
        x1_r = x1 + r,
        x1_hr = x1 + hr,
        x2_r = x2 - r,
        x2_hr = x2 - hr,
        y1_r = y1 + r,
        y1_hr = y1 + hr,
    )
}

fn bottom_rounded_rect_path(x1: i32, y1: i32, x2: i32, y2: i32, r: i32) -> String {
    let hr = r / 2;
    format!(
        "m {x1} {y1} l {x2} {y1} l {x2} {y2_r} b {x2} {y2_hr} {x2_hr} {y2} {x2_r} {y2} l {x1_r} {y2} b {x1_hr} {y2} {x1} {y2_hr} {x1} {y2_r}",
        x1_r = x1 + r,
        x1_hr = x1 + hr,
        x2_r = x2 - r,
        x2_hr = x2 - hr,
        y2_r = y2 - r,
        y2_hr = y2 - hr,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        BASELINE_FONT_SIZE, BlockReasons, DanmakuRecord, GiftRecord, SpecialParams, SpecialRecord,
        SuperChat, TextSpan, WHITE_RGB,
    };

    fn raw_body(ev: &AssEvent) -> &str {
        match &ev.body {
            AssEventBody::Raw(s) => s.as_str(),
            _ => panic!("expected Raw Stat body"),
        }
    }

    fn push_normal(pool: &mut Pool, time_ms: i64, mode: NormalMode, blocked: BlockReasons) {
        let text = pool.arena.intern("hello").unwrap();
        pool.push_record(DanmakuRecord {
            time_ms,
            seq: 0,
            fontsize: BASELINE_FONT_SIZE,
            color: WHITE_RGB,
            blocked,
            has_user: false,
            user_uid: None,
            user_id_raw: TextSpan::EMPTY,
            user_name: TextSpan::EMPTY,
            text,
            payload: RecordPayload::Normal(mode),
        })
        .unwrap();
    }

    fn push_special(pool: &mut Pool, time_ms: i64, exist_ms: i64) {
        let text = pool.arena.intern("sp").unwrap();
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
            text,
            payload: RecordPayload::Special(Box::new(SpecialRecord {
                params: SpecialParams {
                    exist_ms,
                    move_ms: exist_ms,
                    pause_ms: 0,
                    start_x: 0.1,
                    start_y: 0.1,
                    end_x: 0.9,
                    end_y: 0.9,
                    fade_start: 0,
                    fade_end: 0,
                    fr_y: 0,
                    fr_z: 0,
                },
                font_name: TextSpan::EMPTY,
            })),
        })
        .unwrap();
    }

    #[test]
    fn empty_or_msgbox_only_pool_returns_empty_safely() {
        let mut config = Config::default();
        config.output.stat_mode = StatFlags::TABLE | StatFlags::HISTOGRAM;

        let empty_pool = Pool::default();
        assert!(build_stat_events(&empty_pool, &config).is_empty());

        let mut msgbox_only = Pool::default();
        let sc_text = msgbox_only.arena.intern("sc").unwrap();
        msgbox_only
            .push_record(DanmakuRecord {
                time_ms: 1_000,
                seq: 0,
                fontsize: BASELINE_FONT_SIZE,
                color: WHITE_RGB,
                blocked: BlockReasons::empty(),
                has_user: false,
                user_uid: None,
                user_id_raw: TextSpan::EMPTY,
                user_name: TextSpan::EMPTY,
                text: sc_text,
                payload: RecordPayload::SuperChat(SuperChat {
                    price_milli: 30_000,
                    duration_ms: 5_000,
                }),
            })
            .unwrap();
        assert!(build_stat_events(&msgbox_only, &config).is_empty());
    }

    #[test]
    fn mixed_stream_with_msgbox_renders_table_and_histogram_with_true_max_end() {
        let mut pool = Pool::default();
        push_special(&mut pool, 1_000, 60_000); // ends at 61_000
        push_normal(&mut pool, 5_000, NormalMode::R2L, BlockReasons::empty());
        push_normal(&mut pool, 6_000, NormalMode::Top, BlockReasons::R2L);
        let gift_name = pool.arena.intern("Flower").unwrap();
        pool.push_record(DanmakuRecord {
            time_ms: 3_000,
            seq: 0,
            fontsize: BASELINE_FONT_SIZE,
            color: WHITE_RGB,
            blocked: BlockReasons::empty(),
            has_user: false,
            user_uid: None,
            user_id_raw: TextSpan::EMPTY,
            user_name: TextSpan::EMPTY,
            text: TextSpan::EMPTY,
            payload: RecordPayload::Gift(GiftRecord {
                name: gift_name,
                count: 1,
                price_milli: 1_000,
                duration_ms: 5_000,
            }),
        })
        .unwrap();

        let mut config = Config::default();
        config.output.stat_mode = StatFlags::TABLE | StatFlags::HISTOGRAM;

        let events = build_stat_events(&pool, &config);
        assert!(!events.is_empty());
        // Every event (including countdown toast) must use `AssStyle::Stat`.
        assert!(
            events
                .iter()
                .all(|e| e.style == AssStyle::Stat && !e.is_comment)
        );

        // Verify true max_end_ms = 61_000 is used on histogram backdrop and countdown bar.
        let hist_bg = events.iter().find(|e| e.layer == 5).expect("histogram bg");
        assert_eq!(hist_bg.end_ms, 61_000);

        let all_poly = events.iter().find(|e| e.layer == 6).expect("allCnt poly");
        assert!(raw_body(all_poly).contains("m 21 385"));
        assert!(raw_body(all_poly).ends_with("l 443 385"));

        // Blocked polygon present on layer 7 and cursor on layer 8.
        let blk_poly = events.iter().find(|e| e.layer == 7).expect("blockCnt poly");
        assert!(raw_body(blk_poly).ends_with("l 443 385"));
        assert!(
            events
                .iter()
                .any(|e| e.layer == 8 && raw_body(e).contains("\\move(21,275,443,275)"))
        );

        // Table rows exist on layers 3, 4, and 10.
        assert!(events.iter().any(|e| e.layer == 3));
        assert!(
            events
                .iter()
                .any(|e| e.layer == 4 && raw_body(e).contains("R to L"))
        );
        assert!(
            events
                .iter()
                .any(|e| e.layer == 4 && raw_body(e).contains("SPECIAL"))
        );
        assert!(
            events
                .iter()
                .any(|e| e.layer == 10 && e.start_ms == 5_000 && e.end_ms == 6_000)
        );

        // 30s closing countdown toast runs from 31_000..61_000 on AssStyle::Stat.
        assert!(events.iter().any(|e| {
            e.start_ms == 31_000
                && e.end_ms == 61_000
                && raw_body(e).contains("Stat overlay closing")
        }));
    }

    #[test]
    fn histogram_only_mode_closes_polygons_at_130_not_385() {
        let mut pool = Pool::default();
        push_normal(&mut pool, 0, NormalMode::R2L, BlockReasons::empty());
        push_normal(&mut pool, 2_000, NormalMode::Bottom, BlockReasons::COLOR);

        let mut config = Config::default();
        config.output.stat_mode = StatFlags::HISTOGRAM;

        let events = build_stat_events(&pool, &config);
        assert!(!events.is_empty());
        // No table layers (3, 4) in histogram-only mode.
        assert!(!events.iter().any(|e| e.layer == 3 || e.layer == 4));

        let all_poly = events.iter().find(|e| e.layer == 6).expect("allCnt poly");
        let blk_poly = events.iter().find(|e| e.layer == 7).expect("blockCnt poly");
        for poly in [all_poly, blk_poly] {
            let body = raw_body(poly);
            assert!(body.contains("m 21 130"), "body={body}");
            assert!(body.ends_with("l 443 130"), "body={body}");
            assert!(!body.ends_with("l 443 385"), "diagonal spike bug: {body}");
            // Verify every polygon vertex Y coordinate stays within `20..=130`.
            let path = body.split_once('}').expect("closing brace").1;
            let tokens: Vec<&str> = path.split_whitespace().collect();
            for chunk in tokens.as_chunks::<3>().0 {
                let y: i32 = chunk[2].parse().expect("vertex Y coordinate");
                assert!(
                    (20..=130).contains(&y),
                    "polygon vertex Y={y} out of [20, 130] in {body}"
                );
            }
        }
    }
}
