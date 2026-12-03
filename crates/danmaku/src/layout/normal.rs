//! Normal (`R2L`, `L2R`, `Top`, `Bottom`), Mode-7 `Special`, and diagnostic comment layout pass.

use crate::config::{BlockRules, Config, DensityMode, ScrollSpeedMode};
use crate::escape::escape_ass_text;
use crate::layout::active::ActiveWindow;
use crate::layout::occupancy::{FixedOccupancy, LaneQuery, ScrollOccupancy};
use crate::layout::width::estimate_dimensions;
use crate::model::{
    AssEvent, AssEventBody, AssMotion, AssStyle, BASELINE_FONT_SIZE, BlockReasons, DanmakuRecord,
    MAX_ASS_MS, NormalMode, Pool, RecordPayload, SpecialRecord, WHITE_RGB, duration_to_ass_ms,
    quantize_ass_ms, seconds_to_ass_ms,
};

/// Output of the normal + Mode-7 special layout pass.
#[derive(Debug, Default)]
pub(crate) struct NormalLayoutOutput {
    /// Emitted ASS events.
    pub(crate) events: Vec<AssEvent>,
    /// Number of active (unblocked) normal + special danmaku.
    pub(crate) active_count: usize,
    /// Number of blocked normal + special danmaku.
    pub(crate) blocked_count: usize,
}

/// Compute the per-item scrolling survival duration in centisecond-quantized milliseconds (`10` ms steps)
/// according to [`ScrollSpeedMode`].
#[inline]
pub(crate) fn compute_scroll_duration_ms(
    base_roll_ms: i64,
    base_secs: f64,
    res_x: i32,
    text_w: i32,
    text_hei: i32,
    speed_mode: ScrollSpeedMode,
) -> i64 {
    match speed_mode {
        ScrollSpeedMode::ConstantDuration => base_roll_ms,
        ScrollSpeedMode::BilibiliSmooth => {
            let w_canvas = (res_x as f64).max(1.0);
            let w_text = (text_w as f64).max(0.0);
            let w_ref = 8.0 * (text_hei as f64).max(1.0);
            let ratio = (w_canvas + w_text) / (w_canvas + w_ref);
            seconds_to_ass_ms(base_secs * ratio.powf(0.65)).clamp(10, MAX_ASS_MS)
        }
    }
}

/// Lay out all normal, special, and code/unknown items in `pool`.
pub(crate) fn layout_normal_and_special(pool: &mut Pool, config: &Config) -> NormalLayoutOutput {
    let base_roll_ms = duration_to_ass_ms(config.scroll.scroll_time).max(10);
    let hold_time_ms = duration_to_ass_ms(config.scroll.fix_time).max(10);
    let base_secs = base_roll_ms as f64 / 1000.0;

    let res_w = config.canvas.resolution.width;
    let res_h = config.canvas.resolution.height;
    let res_x = i32::try_from(res_w).unwrap_or(i32::MAX);
    let res_y = i32::try_from(res_h).unwrap_or(i32::MAX);
    let base_font_size = i32::try_from(config.typography.font_size).unwrap_or(i32::MAX);

    let display_area = config.canvas.display_area.clamp(0.0, 1.0);
    let scroll_area = config.canvas.scroll_area.clamp(0.0, 1.0).min(display_area);
    let hold_rows = ((res_y as f64 * display_area).floor() as i32).max(1) as usize;
    let roll_rows = ((res_y as f64 * scroll_area).floor() as i32).max(1) as usize;

    let has_blur = config.typography.outline > 0.0 && config.typography.outline_blur > 0.0;
    let track_repeat = config.filter.block_rules.contains(BlockRules::REPEAT);
    let max_active_cap = match config.scroll.density {
        DensityMode::MaxActive(cap) => Some(cap.get()),
        DensityMode::NoOverlap | DensityMode::Unlimited => None,
    };
    let track_active = track_repeat || max_active_cap.is_some();
    let save_blocked = config.output.save_blocked;

    let mut r2l_occ = ScrollOccupancy::new(roll_rows);
    let mut l2r_occ = ScrollOccupancy::new(roll_rows);
    let mut fixed_occ = FixedOccupancy::new(hold_rows);
    let mut active = ActiveWindow::new();

    let mut events = Vec::with_capacity(pool.items.len());
    let mut active_count = 0usize;
    let mut blocked_count = 0usize;

    for idx in 0..pool.items.len() {
        let now_ms = quantize_ass_ms(pool.items[idx].time_ms);

        match pool.items[idx].payload {
            RecordPayload::Normal(mode) => {
                // Reset dynamic layout-pass block bits so repeated layout passes remain idempotent.
                pool.items[idx]
                    .blocked
                    .remove(BlockReasons::REPEAT | BlockReasons::DENSITY);

                if track_active {
                    active.evict_expired(now_ms);
                }

                let text_span = pool.items[idx].text;
                let text_hash = if track_repeat {
                    Some(ActiveWindow::hash_text(pool.arena.get(text_span)))
                } else {
                    None
                };

                if !pool.items[idx].is_blocked() {
                    if let Some(hash) = text_hash
                        && active.contains_text_with_hash(
                            pool.arena.get(text_span),
                            hash,
                            &pool.items,
                            &pool.arena,
                        )
                    {
                        pool.items[idx].blocked |= BlockReasons::REPEAT;
                    } else if let Some(cap) = max_active_cap
                        && active.active_count() >= cap
                    {
                        pool.items[idx].blocked |= BlockReasons::DENSITY;
                    }
                }

                if pool.items[idx].is_blocked() && !save_blocked {
                    blocked_count += 1;
                    continue;
                }

                let item_fontsize = pool.items[idx].fontsize;
                let item_color = pool.items[idx].color & WHITE_RGB;
                let user_span = pool.items[idx].user_name;
                let user_name_opt = if config.scroll.show_usernames && !user_span.is_empty() {
                    Some(user_span)
                } else {
                    None
                };

                let text_hei = base_font_size
                    .saturating_add(item_fontsize.saturating_sub(BASELINE_FONT_SIZE))
                    .max(1);
                let user_prefix = user_name_opt.map(|span| pool.arena.get(span));
                let metrics = estimate_dimensions(
                    pool.arena.get(text_span),
                    user_prefix,
                    text_hei,
                    config.scroll.line_spacing,
                    config.scroll.width_mode,
                );
                let line_h = metrics.total_height.max(1) as usize;
                let text_w = metrics.width.max(0);
                let half_w = text_w / 2;

                let (motion, style, end_ms) = match mode {
                    NormalMode::R2L | NormalMode::L2R => {
                        let w_canvas = (res_x as f64).max(1.0);
                        let w_text = (text_w as f64).max(0.0);
                        let denom = (w_canvas + w_text).max(1.0);
                        let item_roll_ms = compute_scroll_duration_ms(
                            base_roll_ms,
                            base_secs,
                            res_x,
                            text_w,
                            text_hei,
                            config.scroll.speed_mode,
                        );
                        let item_secs = item_roll_ms as f64 / 1000.0;
                        let total_cs = (item_roll_ms / 10) as f64;
                        let enter_cs = ((item_secs * 100.0 * (w_text / denom)) - 1e-9)
                            .ceil()
                            .clamp(0.0, total_cs) as i64;
                        let enter_delta_ms = (enter_cs * 10).min(item_roll_ms);
                        let reach_delta_ms = item_roll_ms - enter_delta_ms;
                        let need_enter_ms = now_ms;
                        let need_exit_ms = now_ms.saturating_add(reach_delta_ms);

                        let occ = match mode {
                            NormalMode::R2L => &mut r2l_occ,
                            NormalMode::L2R => &mut l2r_occ,
                            _ => unreachable!(),
                        };

                        let query = occ.find_lane(line_h, need_enter_ms, need_exit_ms);
                        let is_fallback = matches!(query, LaneQuery::Fallback(_));
                        if is_fallback
                            && !pool.items[idx].is_blocked()
                            && config.scroll.density == DensityMode::NoOverlap
                        {
                            pool.items[idx].blocked |= BlockReasons::DENSITY;
                            if !save_blocked {
                                blocked_count += 1;
                                continue;
                            }
                        }

                        let lane_y = query.pos();
                        let end_ms = now_ms.saturating_add(item_roll_ms).min(MAX_ASS_MS);

                        if !pool.items[idx].is_blocked() {
                            let new_enter_ms = now_ms.saturating_add(enter_delta_ms);
                            occ.occupy(lane_y, line_h, new_enter_ms, end_ms, is_fallback);
                        }

                        let y_coord = (lane_y as i32).saturating_add(config.canvas.top_margin);
                        let (motion, style) = match mode {
                            NormalMode::R2L => (
                                AssMotion::Move {
                                    x1: res_x.saturating_add(half_w),
                                    y1: y_coord,
                                    x2: -half_w,
                                    y2: y_coord,
                                },
                                AssStyle::R2L,
                            ),
                            NormalMode::L2R => (
                                AssMotion::Move {
                                    x1: -half_w,
                                    y1: y_coord,
                                    x2: res_x.saturating_add(half_w),
                                    y2: y_coord,
                                },
                                AssStyle::L2R,
                            ),
                            _ => unreachable!(),
                        };
                        (motion, style, end_ms)
                    }
                    NormalMode::Top => {
                        let query = fixed_occ.find_top(line_h, now_ms);
                        let is_fallback = matches!(query, LaneQuery::Fallback(_));
                        if is_fallback
                            && !pool.items[idx].is_blocked()
                            && config.scroll.density == DensityMode::NoOverlap
                        {
                            pool.items[idx].blocked |= BlockReasons::DENSITY;
                            if !save_blocked {
                                blocked_count += 1;
                                continue;
                            }
                        }

                        let lane_y = query.pos();
                        let end_ms = now_ms.saturating_add(hold_time_ms).min(MAX_ASS_MS);

                        if !pool.items[idx].is_blocked() {
                            fixed_occ.occupy(lane_y, line_h, end_ms, is_fallback);
                        }

                        let y_coord = (lane_y as i32).saturating_add(config.canvas.top_margin);
                        (
                            AssMotion::Pos {
                                x: res_x / 2,
                                y: y_coord,
                            },
                            AssStyle::Top,
                            end_ms,
                        )
                    }
                    NormalMode::Bottom => {
                        let query = fixed_occ.find_bottom(line_h, now_ms);
                        let is_fallback = matches!(query, LaneQuery::Fallback(_));
                        if is_fallback
                            && !pool.items[idx].is_blocked()
                            && config.scroll.density == DensityMode::NoOverlap
                        {
                            pool.items[idx].blocked |= BlockReasons::DENSITY;
                            if !save_blocked {
                                blocked_count += 1;
                                continue;
                            }
                        }

                        let pos_y = query.pos();
                        let end_ms = now_ms.saturating_add(hold_time_ms).min(MAX_ASS_MS);
                        let eff_h = line_h.clamp(1, hold_rows);

                        if !pool.items[idx].is_blocked() {
                            let top_row = pos_y.saturating_sub(eff_h);
                            fixed_occ.occupy(top_row, eff_h, end_ms, is_fallback);
                        }

                        let clamped_h = metrics.total_height.min(hold_rows as i32);
                        let y_coord = (pos_y as i32)
                            .saturating_sub(clamped_h)
                            .saturating_sub(config.canvas.bottom_margin);
                        (
                            AssMotion::Pos {
                                x: res_x / 2,
                                y: y_coord,
                            },
                            AssStyle::Bottom,
                            end_ms,
                        )
                    }
                };

                let is_blocked = pool.items[idx].is_blocked();
                if !is_blocked {
                    if track_active && end_ms > now_ms {
                        active.insert(end_ms, idx, text_hash);
                    }
                    active_count += 1;
                } else {
                    blocked_count += 1;
                }

                let layer = if is_blocked {
                    0
                } else {
                    match mode {
                        NormalMode::R2L | NormalMode::L2R => 0,
                        NormalMode::Top | NormalMode::Bottom => 1,
                    }
                };

                let font_size_override = if text_hei != base_font_size {
                    Some(text_hei)
                } else {
                    None
                };

                events.push(AssEvent {
                    is_comment: is_blocked,
                    layer,
                    start_ms: now_ms,
                    end_ms,
                    style,
                    body: AssEventBody::Normal {
                        motion,
                        font_size_override,
                        apply_blur: has_blur,
                        user_name: user_name_opt,
                        color_rgb: item_color,
                        force_color_tag: user_name_opt.is_some(),
                        text: text_span,
                    },
                });
            }
            RecordPayload::Special(ref sp) => {
                if track_active {
                    active.evict_expired(now_ms);
                }

                let is_blocked = pool.items[idx].is_blocked();
                if is_blocked && !save_blocked {
                    blocked_count += 1;
                    continue;
                }

                let exist_ms = sp.params.exist_ms.max(0);
                let end_ms = quantize_ass_ms(now_ms.saturating_add(exist_ms));

                if !is_blocked {
                    if track_active && end_ms > now_ms {
                        active.insert(end_ms, idx, None);
                    }
                    active_count += 1;
                } else {
                    blocked_count += 1;
                }

                let event = build_special_event(
                    &pool.items[idx],
                    sp,
                    now_ms,
                    end_ms,
                    exist_ms,
                    res_w,
                    res_h,
                );
                events.push(event);
            }
            RecordPayload::Code => {
                if save_blocked {
                    let escaped = escape_ass_text(
                        pool.arena.get(pool.items[idx].text),
                        config.output.escape_spaces_as_hard,
                    );
                    events.push(AssEvent {
                        is_comment: true,
                        layer: 0,
                        start_ms: now_ms,
                        end_ms: now_ms,
                        style: AssStyle::R2L,
                        body: AssEventBody::Raw(format!("; [mode 8] {escaped}")),
                    });
                }
            }
            RecordPayload::Unknown(mode_num) => {
                if save_blocked {
                    let escaped = escape_ass_text(
                        pool.arena.get(pool.items[idx].text),
                        config.output.escape_spaces_as_hard,
                    );
                    events.push(AssEvent {
                        is_comment: true,
                        layer: 0,
                        start_ms: now_ms,
                        end_ms: now_ms,
                        style: AssStyle::R2L,
                        body: AssEventBody::Raw(format!("; [unknown mode {mode_num}] {escaped}")),
                    });
                }
            }
            RecordPayload::SuperChat(_) | RecordPayload::Gift(_) | RecordPayload::Guard(_) => {}
        }
    }

    NormalLayoutOutput {
        events,
        active_count,
        blocked_count,
    }
}

/// Build an [`AssEvent`] for a Mode-7 `Special` danmaku.
fn build_special_event(
    item: &DanmakuRecord,
    sp: &SpecialRecord,
    start_ms: i64,
    end_ms: i64,
    exist_ms: i64,
    res_w: u32,
    res_h: u32,
) -> AssEvent {
    let p = &sp.params;
    let is_proportional = [p.start_x, p.start_y, p.end_x, p.end_y]
        .into_iter()
        .all(|c| c.is_finite() && c < 1.0 + 1e-4);
    let (fx1, fy1, fx2, fy2) = if is_proportional {
        (
            p.start_x * res_w as f64,
            p.start_y * res_h as f64,
            p.end_x * res_w as f64,
            p.end_y * res_h as f64,
        )
    } else {
        (p.start_x, p.start_y, p.end_x, p.end_y)
    };

    let x1 = round_special_coord(fx1);
    let y1 = round_special_coord(fy1);
    let x2 = round_special_coord(fx2);
    let y2 = round_special_coord(fy2);

    let pause_ms = p.pause_ms.max(0);
    let move_ms = p.move_ms.max(0);

    let motion = if x1 == x2 && y1 == y2 {
        AssMotion::Pos { x: x1, y: y1 }
    } else if pause_ms == 0 && (move_ms == 0 || move_ms == exist_ms) {
        AssMotion::Move { x1, y1, x2, y2 }
    } else {
        let t2_ms = if move_ms > 0 {
            pause_ms.saturating_add(move_ms)
        } else {
            exist_ms.max(pause_ms)
        };
        AssMotion::MoveTimed {
            x1,
            y1,
            x2,
            y2,
            t1_ms: pause_ms,
            t2_ms,
        }
    };

    let font_size_override = if item.fontsize > 0 && item.fontsize != BASELINE_FONT_SIZE {
        Some(item.fontsize)
    } else {
        None
    };

    let rgb = item.color & WHITE_RGB;
    let color_rgb = if rgb != WHITE_RGB { Some(rgb) } else { None };

    let fade = if p.fade_start == 0 && p.fade_end == 0 {
        None
    } else {
        Some((p.fade_start, p.fade_end, pause_ms, exist_ms))
    };

    AssEvent {
        is_comment: item.is_blocked(),
        layer: 0,
        start_ms,
        end_ms,
        style: AssStyle::Special,
        body: AssEventBody::Special {
            motion,
            font_size_override,
            color_rgb,
            fr_y: p.fr_y,
            fr_z: p.fr_z,
            fade,
            font_name: sp.font_name,
            text: item.text,
        },
    }
}

/// Round a scaled or pixel Mode-7 coordinate to `i32`, returning `0` when non-finite.
#[inline]
fn round_special_coord(coord: f64) -> i32 {
    if !coord.is_finite() {
        return 0;
    }
    coord.round().clamp(i32::MIN as f64, i32::MAX as f64) as i32
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::model::{SpecialParams, TextSpan};

    fn push_normal(
        pool: &mut Pool,
        time_ms: i64,
        mode: NormalMode,
        text: &str,
        blocked: BlockReasons,
    ) {
        let span = pool.arena.intern(text).unwrap();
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
            text: span,
            payload: RecordPayload::Normal(mode),
        })
        .unwrap();
    }

    fn push_special(pool: &mut Pool, time_ms: i64, params: SpecialParams, blocked: BlockReasons) {
        let span = pool.arena.intern("sp text").unwrap();
        pool.push_record(DanmakuRecord {
            time_ms,
            seq: 0,
            fontsize: 40,
            color: 0x00FF00,
            blocked,
            has_user: false,
            user_uid: None,
            user_id_raw: TextSpan::EMPTY,
            user_name: TextSpan::EMPTY,
            text: span,
            payload: RecordPayload::Special(Box::new(SpecialRecord {
                params,
                font_name: TextSpan::EMPTY,
            })),
        })
        .unwrap();
    }

    #[test]
    fn r2l_catchup_collision_forces_next_lane() {
        let config = Config::default(); // 1920x1080, scroll_time = 12s, fs = 38
        let mut pool = Pool::default();
        push_normal(&mut pool, 0, NormalMode::R2L, "短", BlockReasons::empty());
        let long_text = "非常非常非常长的一条高速弹幕测试文本用于验证追尾碰撞检测逻辑是否准确";
        push_normal(
            &mut pool,
            1000,
            NormalMode::R2L,
            long_text,
            BlockReasons::empty(),
        );

        let out = layout_normal_and_special(&mut pool, &config);
        assert_eq!(out.active_count, 2);
        assert_eq!(out.events.len(), 2);

        let y0 = match out.events[0].body {
            AssEventBody::Normal {
                motion: AssMotion::Move { y1, .. },
                ..
            } => y1,
            _ => panic!("expected Move"),
        };
        let y1 = match out.events[1].body {
            AssEventBody::Normal {
                motion: AssMotion::Move { y1, .. },
                ..
            } => y1,
            _ => panic!("expected Move"),
        };
        assert_eq!(y0, 0);
        assert_eq!(y1, 38);
    }

    #[test]
    fn bilibili_smooth_vs_constant_duration_and_no_overlap_entry_exit_safety() {
        // 1. Compare BilibiliSmooth vs ConstantDuration on reference-width and 35-char danmaku.
        let smooth_cfg = Config::default();
        let mut const_cfg = Config::default();
        const_cfg.scroll.speed_mode = ScrollSpeedMode::ConstantDuration;

        // Reference width `w_ref = 8 * 38 = 304` px (`WidthMode::LegacyCompat` on 9 chars: floor(9*38/1.2) = 285,
        // or 8-char CJK danmaku vs 35-char CJK danmaku).
        let mut smooth_const_w = smooth_cfg.clone();
        smooth_const_w.typography.font_size = 30; // w_ref = 240; in LegacyCompat 9 chars -> floor(9*30/1.2) = 225; in Proportional 9 CJK -> round(9*0.84*30)=227, 10 CJK -> round(10*0.84*30)=252; for fs=50: w_ref=400, 10*0.84*50=420; for fs=25: w_ref=200, "AAAAAAAAAA" in LegacyCompat -> floor(10*24/1.2)=200!
        let eight_char = "一二三四五六七八";
        let thirty_five_char = "一".repeat(35);

        let mut pool_smooth = Pool::default();
        push_normal(
            &mut pool_smooth,
            0,
            NormalMode::R2L,
            eight_char,
            BlockReasons::empty(),
        );
        push_normal(
            &mut pool_smooth,
            0,
            NormalMode::R2L,
            &thirty_five_char,
            BlockReasons::empty(),
        );
        // Exact `w_text == w_ref` (`8 * 38 = 304` px -> 16 '0's + 1 'i' = 16*470 + 235? Wait: 9 CJK + 1 space = 9*840 + 440: 9*840*38 = 287_280; let's check fs=25, LegacyCompat, 10 chars: floor(10*24/1.2)? No, w_ref = 8*fs: at fs=30, w_ref=240; in LegacyCompat, floor(N * 30 / 1.2) = N * 25; at fs=15, w_ref=120, LegacyCompat 6 chars -> 6*15/1.2 = 75; at fs=36, w_ref=288, LegacyCompat 12 chars -> 12*36/1.2 = 360; wait: floor(N * fs / 1.2) = 8 * fs => N / 1.2 = 8 => N = 9.6; at fs=30, N=10 -> 250; at fs=15? Wait: in Proportional, 10 digits '0' = 4700 milli, 17 digits '0' = 7990 milli -> (7990*38 + 500)/1000 = 304 px == 8 * 38!!).
        let exact_w_ref_str = "0".repeat(17); // 17 * 470 = 7990 milli -> round(7.99 * 38) = 304 px == 8 * 38!
        push_normal(
            &mut pool_smooth,
            0,
            NormalMode::R2L,
            &exact_w_ref_str,
            BlockReasons::empty(),
        );

        let mut pool_const = pool_smooth.clone();
        let out_smooth = layout_normal_and_special(&mut pool_smooth, &smooth_cfg);
        let out_const = layout_normal_and_special(&mut pool_const, &const_cfg);

        // ConstantDuration gives exact 12_000ms to every length.
        for ev in &out_const.events {
            assert_eq!(ev.end_ms - ev.start_ms, 12_000);
        }

        // BilibiliSmooth: exact w_ref (304px) traverses in 12_000ms, 8 CJK chars (~255px) is ~11.83s,
        // and 35 CJK chars (~1117px) gets extended survival duration (~14.7s > 14_000ms) so velocity stays readable!
        let dur_8 = out_smooth.events[0].end_ms - out_smooth.events[0].start_ms;
        let dur_35 = out_smooth.events[1].end_ms - out_smooth.events[1].start_ms;
        let dur_ref = out_smooth.events[2].end_ms - out_smooth.events[2].start_ms;
        assert_eq!(dur_ref, 12_000);
        assert!((11_700..=12_000).contains(&dur_8), "dur_8={dur_8}");
        assert!(
            dur_35 > 14_000,
            "expected extended duration for 35-char danmaku, got {dur_35}"
        );

        // 2. Rapid mixed-length stream in DensityMode::NoOverlap must NEVER overlap on the same track
        // at entry (x = W) or exit (x = 0).
        let mut no_ov_cfg = Config::default();
        no_ov_cfg.canvas.resolution = (1280, 160).into(); // 4 tracks at fs = 38
        no_ov_cfg.scroll.density = DensityMode::NoOverlap;
        no_ov_cfg.output.save_blocked = false;

        let samples = [
            "短",
            "一二三四五六七八",
            "这是一条中等长度的测试弹幕内容",
            "非常非常非常长的一条高速追尾弹幕测试文本用于验证平滑速度曲线下的零碰撞保证",
            "666",
            "哈哈哈哈哈哈哈哈哈哈哈哈哈哈哈哈哈哈哈哈哈哈",
        ];
        let mut rapid_pool = Pool::default();
        let mut widths_by_seq = Vec::new();
        for i in 0..120 {
            let text = samples[(i * 7 + 3) % samples.len()];
            let m = estimate_dimensions(text, None, 38, 0, no_ov_cfg.scroll.width_mode);
            widths_by_seq.push((i as i64 * 120, m.width));
            push_normal(
                &mut rapid_pool,
                i as i64 * 120,
                NormalMode::R2L,
                text,
                BlockReasons::empty(),
            );
        }

        let rapid_out = layout_normal_and_special(&mut rapid_pool, &no_ov_cfg);
        assert!(rapid_out.active_count > 10);
        assert!(rapid_out.blocked_count > 0);

        let w_screen = no_ov_cfg.canvas.resolution.width as f64;
        // Group emitted active events by track `y1` and verify pairwise non-overlap across [0, W].
        let mut by_track: std::collections::BTreeMap<i32, Vec<(i64, i64, f64)>> =
            std::collections::BTreeMap::new();
        let mut active_idx = 0usize;
        for (item_idx, item) in rapid_pool.items.iter().enumerate() {
            if item.is_blocked() {
                continue;
            }
            let ev = &rapid_out.events[active_idx];
            active_idx += 1;
            let AssEventBody::Normal {
                motion: AssMotion::Move { y1, .. },
                ..
            } = ev.body
            else {
                panic!("expected Move");
            };
            let text_w = widths_by_seq[item_idx].1 as f64;
            by_track
                .entry(y1)
                .or_default()
                .push((ev.start_ms, ev.end_ms, text_w));
        }

        for (track_y, track_events) in by_track {
            for pair in track_events.windows(2) {
                let (t_a, end_a, w_a) = pair[0];
                let (t_b, end_b, w_b) = pair[1];
                assert!(t_b >= t_a);
                let dur_a = (end_a - t_a) as f64;
                let dur_b = (end_b - t_b) as f64;

                // At B's entry `t = t_b` (`x_lead_b = W`), A's trailing edge must be `<= W`.
                let a_trail_at_b_entry = (w_screen + w_a) * (1.0 - (t_b - t_a) as f64 / dur_a);
                assert!(
                    a_trail_at_b_entry <= w_screen + 1e-6,
                    "entry overlap on track {track_y}: a_trail={a_trail_at_b_entry} > W={w_screen}"
                );

                // When B's leading edge reaches `x = 0`, A's trailing edge must be `<= 0`.
                let t_b_reaches_zero = t_b as f64 + dur_b * (w_screen / (w_screen + w_b));
                let a_trail_at_b_exit =
                    (w_screen + w_a) * (1.0 - (t_b_reaches_zero - t_a as f64) / dur_a);
                assert!(
                    a_trail_at_b_exit <= 1e-6,
                    "exit catch-up overlap on track {track_y}: a_trail={a_trail_at_b_exit} > 0"
                );
            }
        }
    }

    #[test]
    fn blocked_danmaku_never_mutates_occupancy() {
        let mut config = Config::default();
        config.output.save_blocked = true;
        let mut pool = Pool::default();
        push_normal(
            &mut pool,
            0,
            NormalMode::R2L,
            "blocked",
            BlockReasons::BLACKLIST,
        );
        push_normal(
            &mut pool,
            0,
            NormalMode::R2L,
            "active",
            BlockReasons::empty(),
        );

        let out = layout_normal_and_special(&mut pool, &config);
        assert_eq!(out.active_count, 1);
        assert_eq!(out.blocked_count, 1);
        assert_eq!(out.events.len(), 2);
        assert!(out.events[0].is_comment);
        assert!(!out.events[1].is_comment);

        let y_active = match out.events[1].body {
            AssEventBody::Normal {
                motion: AssMotion::Move { y1, .. },
                ..
            } => y1,
            _ => panic!("expected Move"),
        };
        assert_eq!(y_active, 0);
    }

    #[test]
    fn density_no_overlap_and_max_active_and_repeat_dedup() {
        let mut cfg_no_ov = Config::default();
        cfg_no_ov.canvas.resolution.height = 40;
        cfg_no_ov.scroll.density = DensityMode::NoOverlap;
        cfg_no_ov.output.save_blocked = false;

        let mut pool = Pool::default();
        push_normal(
            &mut pool,
            0,
            NormalMode::R2L,
            "弹幕一",
            BlockReasons::empty(),
        );
        push_normal(
            &mut pool,
            100,
            NormalMode::R2L,
            "弹幕二",
            BlockReasons::empty(),
        );

        let out = layout_normal_and_special(&mut pool, &cfg_no_ov);
        assert_eq!(out.active_count, 1);
        assert_eq!(out.blocked_count, 1);
        assert_eq!(out.events.len(), 1);
        assert!(pool.items[1].blocked.contains(BlockReasons::DENSITY));

        let mut cfg_cap = Config::default();
        cfg_cap.scroll.density = DensityMode::max_active(2).unwrap();
        cfg_cap.filter.block_rules = BlockRules::REPEAT;
        cfg_cap.output.save_blocked = true;
        cfg_cap.scroll.fix_time = Duration::from_secs(2);

        let mut pool2 = Pool::default();
        push_normal(
            &mut pool2,
            0,
            NormalMode::Top,
            "same",
            BlockReasons::empty(),
        );
        push_normal(
            &mut pool2,
            500,
            NormalMode::Top,
            "same",
            BlockReasons::empty(),
        );
        push_normal(
            &mut pool2,
            600,
            NormalMode::Top,
            "other",
            BlockReasons::empty(),
        );
        push_normal(
            &mut pool2,
            700,
            NormalMode::Top,
            "third",
            BlockReasons::empty(),
        );
        push_normal(
            &mut pool2,
            2000,
            NormalMode::Top,
            "same",
            BlockReasons::empty(),
        );

        let out2 = layout_normal_and_special(&mut pool2, &cfg_cap);
        assert_eq!(out2.active_count, 3);
        assert_eq!(out2.blocked_count, 2);
        assert!(pool2.items[1].blocked.contains(BlockReasons::REPEAT));
        assert!(pool2.items[3].blocked.contains(BlockReasons::DENSITY));
        assert!(!pool2.items[4].is_blocked());
        assert_eq!(out2.events[0].layer, 1);
        assert_eq!(out2.events[1].layer, 0);

        let mut cfg_sp_cap = Config::default();
        cfg_sp_cap.scroll.density = DensityMode::max_active(1).unwrap();
        cfg_sp_cap.output.save_blocked = false;
        let mut pool3 = Pool::default();
        push_special(
            &mut pool3,
            0,
            SpecialParams {
                exist_ms: 3000,
                move_ms: 0,
                pause_ms: 0,
                start_x: 0.5,
                start_y: 0.5,
                end_x: 0.5,
                end_y: 0.5,
                fade_start: 0,
                fade_end: 0,
                fr_y: 0,
                fr_z: 0,
            },
            BlockReasons::empty(),
        );
        push_normal(
            &mut pool3,
            1000,
            NormalMode::R2L,
            "blocked",
            BlockReasons::empty(),
        );
        push_normal(
            &mut pool3,
            3000,
            NormalMode::R2L,
            "allowed",
            BlockReasons::empty(),
        );

        let out3 = layout_normal_and_special(&mut pool3, &cfg_sp_cap);
        assert_eq!(out3.active_count, 2);
        assert_eq!(out3.blocked_count, 1);
        assert!(pool3.items[1].blocked.contains(BlockReasons::DENSITY));
        assert!(!pool3.items[2].is_blocked());
    }

    #[test]
    fn mode7_special_survives_save_blocked_false_and_scales_coords() {
        let mut config = Config::default();
        config.output.save_blocked = false;
        config.canvas.resolution.width = 1920;
        config.canvas.resolution.height = 1080;

        let mut pool = Pool::default();
        push_special(
            &mut pool,
            1000,
            SpecialParams {
                exist_ms: 4000,
                move_ms: 2000,
                pause_ms: 500,
                start_x: 0.25,
                start_y: 0.5,
                end_x: 0.75,
                end_y: 0.5,
                fade_start: 0,
                fade_end: 255,
                fr_y: 15,
                fr_z: 30,
            },
            BlockReasons::empty(),
        );
        push_special(
            &mut pool,
            2000,
            SpecialParams {
                exist_ms: 3000,
                move_ms: 0,
                pause_ms: 0,
                start_x: 0.5,
                start_y: 0.5,
                end_x: 0.5,
                end_y: 0.5,
                fade_start: 0,
                fade_end: 0,
                fr_y: 0,
                fr_z: 0,
            },
            BlockReasons::SPECIAL,
        );
        push_special(
            &mut pool,
            3000,
            SpecialParams {
                exist_ms: 3000,
                move_ms: 3000,
                pause_ms: 0,
                start_x: -0.2,
                start_y: 0.5,
                end_x: 0.8,
                end_y: 0.5,
                fade_start: 0,
                fade_end: 0,
                fr_y: 0,
                fr_z: 0,
            },
            BlockReasons::empty(),
        );
        push_special(
            &mut pool,
            4000,
            SpecialParams {
                exist_ms: 3000,
                move_ms: 3000,
                pause_ms: 0,
                start_x: 1.0,
                start_y: 200.0,
                end_x: 500.0,
                end_y: 200.0,
                fade_start: 0,
                fade_end: 0,
                fr_y: 0,
                fr_z: 0,
            },
            BlockReasons::empty(),
        );

        let out = layout_normal_and_special(&mut pool, &config);
        assert_eq!(out.active_count, 3);
        assert_eq!(out.blocked_count, 1);
        assert_eq!(out.events.len(), 3);

        let ev = &out.events[0];
        assert!(!ev.is_comment);
        assert_eq!(ev.style, AssStyle::Special);
        assert_eq!(ev.layer, 0);
        assert_eq!(ev.start_ms, 1000);
        assert_eq!(ev.end_ms, 5000);
        match ev.body {
            AssEventBody::Special {
                motion,
                font_size_override,
                color_rgb,
                fr_y,
                fr_z,
                fade,
                ..
            } => {
                assert_eq!(
                    motion,
                    AssMotion::MoveTimed {
                        x1: 480,
                        y1: 540,
                        x2: 1440,
                        y2: 540,
                        t1_ms: 500,
                        t2_ms: 2500,
                    }
                );
                assert_eq!(font_size_override, Some(40));
                assert_eq!(color_rgb, Some(0x00FF00));
                assert_eq!(fr_y, 15);
                assert_eq!(fr_z, 30);
                assert_eq!(fade, Some((0, 255, 500, 4000)));
            }
            _ => panic!("expected Special event body"),
        }

        match out.events[1].body {
            AssEventBody::Special { motion, .. } => assert_eq!(
                motion,
                AssMotion::Move {
                    x1: -384,
                    y1: 540,
                    x2: 1536,
                    y2: 540,
                }
            ),
            _ => panic!("expected Special event body"),
        }
        match out.events[2].body {
            AssEventBody::Special { motion, .. } => assert_eq!(
                motion,
                AssMotion::Move {
                    x1: 1,
                    y1: 200,
                    x2: 500,
                    y2: 200,
                }
            ),
            _ => panic!("expected Special event body"),
        }
    }

    #[test]
    fn bottom_coordinates_and_blur_and_code_comment() {
        let mut config = Config::default();
        config.canvas.resolution.width = 1920;
        config.canvas.resolution.height = 1080;
        config.canvas.bottom_margin = 10;
        config.typography.outline = 1.5;
        config.typography.outline_blur = 0.8;
        config.output.save_blocked = true;

        let mut pool = Pool::default();
        push_normal(
            &mut pool,
            504,
            NormalMode::Bottom,
            "底部弹幕",
            BlockReasons::empty(),
        );
        let code_span = pool.arena.intern("println!(\"hi\");\nnext").unwrap();
        pool.push_record(DanmakuRecord {
            time_ms: 600,
            seq: 0,
            fontsize: 25,
            color: WHITE_RGB,
            blocked: BlockReasons::empty(),
            has_user: false,
            user_uid: None,
            user_id_raw: TextSpan::EMPTY,
            user_name: TextSpan::EMPTY,
            text: code_span,
            payload: RecordPayload::Code,
        })
        .unwrap();

        let out = layout_normal_and_special(&mut pool, &config);
        assert_eq!(out.active_count, 1);
        assert_eq!(out.events.len(), 2);
        assert_eq!(out.events[0].start_ms, 500);

        match &out.events[0].body {
            AssEventBody::Normal {
                motion, apply_blur, ..
            } => {
                assert_eq!(*motion, AssMotion::Pos { x: 960, y: 1032 });
                assert!(*apply_blur);
            }
            _ => panic!("expected Normal body"),
        }
        assert_eq!(out.events[0].layer, 1);
        assert_eq!(out.events[0].style, AssStyle::Bottom);

        assert!(out.events[1].is_comment);
        assert_eq!(out.events[1].style, AssStyle::R2L);
        match &out.events[1].body {
            AssEventBody::Raw(s) => {
                assert!(s.starts_with("; [mode 8] "));
                assert!(!s.contains('\n'));
            }
            _ => panic!("expected Raw body for Code danmaku"),
        }

        let mut tiny_cfg1 = Config::default();
        tiny_cfg1.canvas.resolution.width = 4;
        tiny_cfg1.canvas.resolution.height = 1;
        tiny_cfg1.canvas.display_area = 0.5;
        let mut tiny_pool1 = Pool::default();
        push_normal(
            &mut tiny_pool1,
            0,
            NormalMode::Bottom,
            "底",
            BlockReasons::empty(),
        );
        let tiny_out1 = layout_normal_and_special(&mut tiny_pool1, &tiny_cfg1);
        match tiny_out1.events[0].body {
            AssEventBody::Normal { motion, .. } => {
                assert_eq!(motion, AssMotion::Pos { x: 2, y: 0 });
            }
            _ => panic!("expected Normal body"),
        }

        let mut tiny_cfg2 = Config::default();
        tiny_cfg2.canvas.resolution.width = 96;
        tiny_cfg2.canvas.resolution.height = 64;
        tiny_cfg2.canvas.display_area = 0.05;
        tiny_cfg2.typography.font_size = 8;
        let mut tiny_pool2 = Pool::default();
        push_normal(
            &mut tiny_pool2,
            0,
            NormalMode::Bottom,
            "底",
            BlockReasons::empty(),
        );
        let tiny_out2 = layout_normal_and_special(&mut tiny_pool2, &tiny_cfg2);
        match tiny_out2.events[0].body {
            AssEventBody::Normal { motion, .. } => {
                assert_eq!(motion, AssMotion::Pos { x: 48, y: 0 });
            }
            _ => panic!("expected Normal body"),
        }
    }
}
