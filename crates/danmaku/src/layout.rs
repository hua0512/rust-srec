//! Layout orchestration across normal danmaku, Mode-7 special danmaku, MsgBox cards, and statistics.

pub(crate) mod active;
pub(crate) mod msgbox;
pub(crate) mod normal;
pub(crate) mod occupancy;
pub(crate) mod stats;
pub(crate) mod width;

use crate::config::Config;
use crate::model::{ConvertStats, LayoutPlan, Pool};

/// Compute screen positions, dynamic density/repeat blocking, MsgBox card animations,
/// and optional statistics charts for a prepared [`Pool`].
pub(crate) fn layout_pool(pool: &mut Pool, config: &Config) -> LayoutPlan {
    let normal_out = normal::layout_normal_and_special(pool, config);
    let msgbox_out = msgbox::layout_msgbox(pool, config);
    let include_stat_style = !config.output.stat_mode.is_empty();
    let stat_events = if include_stat_style {
        stats::build_stat_events(pool, config)
    } else {
        Vec::new()
    };

    let mut events =
        Vec::with_capacity(normal_out.events.len() + msgbox_out.events.len() + stat_events.len());
    events.extend(normal_out.events);
    events.extend(msgbox_out.events);
    events.extend(stat_events);

    let emitted_records = events.len();
    LayoutPlan {
        events,
        include_stat_style,
        stats: ConvertStats {
            total_parsed: pool.parsed_count,
            skipped_records: pool.skipped_records,
            active_danmaku: normal_out.active_count,
            blocked_danmaku: normal_out.blocked_count,
            msgbox_rendered: msgbox_out.rendered_count,
            msgbox_filtered: msgbox_out.filtered_count,
            emitted_records,
        },
    }
}
