//! Pool preparation: static block rules, `CompiledFilter` (`RegexSet` / UID / username / keyword),
//! font normalization, stable millisecond sorting, and same-centisecond gift merging.

use regex::RegexSet;
use rustc_hash::FxHashSet;
use smallvec::SmallVec;

use crate::config::{BlockRules, Config, FilterConfig};
use crate::error::{Error, Result};
use crate::model::{
    BASELINE_FONT_SIZE, BlockReasons, DanmakuRecord, NormalMode, Pool, RecordPayload, StringArena,
    WHITE_RGB, quantize_ass_ms,
};

/// Pre-compiled blacklist matcher evaluated in a single pass over a [`Pool`].
#[derive(Debug, Clone)]
pub(crate) enum CompiledFilter {
    /// No blacklist rules configured.
    Empty,
    /// Single-pass DFA/NFA regex set matched against non-empty item text.
    Regex(RegexSet),
    /// Exact 64-bit UID set, exact username set, and case-sensitive text substring keywords.
    Literal {
        uids: FxHashSet<u64>,
        usernames: FxHashSet<String>,
        keywords: Vec<String>,
    },
}

impl CompiledFilter {
    /// Compile `filter.blacklist_rules` according to `filter.blacklist_regex`.
    pub(crate) fn compile(filter: &FilterConfig) -> Result<Self> {
        let mut raw_rules: Vec<String> = Vec::new();
        for rule in &filter.blacklist_rules {
            let cleaned = rule.trim_matches(['\r', '\n']);
            if !cleaned.is_empty() {
                raw_rules.push(cleaned.to_string());
            }
        }

        if raw_rules.is_empty() {
            return Ok(Self::Empty);
        }

        if filter.blacklist_regex {
            match RegexSet::new(&raw_rules) {
                Ok(set) => return Ok(Self::Regex(set)),
                Err(set_err) => {
                    for pattern in &raw_rules {
                        if let Err(single_err) = regex::Regex::new(pattern) {
                            return Err(Error::InvalidRegex {
                                pattern: pattern.clone(),
                                source: single_err,
                            });
                        }
                    }
                    return Err(Error::InvalidRegex {
                        pattern: raw_rules.join("\n"),
                        source: set_err,
                    });
                }
            }
        }

        let mut uids = FxHashSet::default();
        let mut usernames = FxHashSet::default();
        let mut keywords = Vec::new();

        for rule in raw_rules {
            if let Some(inner) = rule.strip_prefix('<').and_then(|s| s.strip_suffix('>'))
                && !inner.is_empty()
                && inner.bytes().all(|b| b.is_ascii_digit())
                && let Ok(uid) = inner.parse::<u64>()
            {
                uids.insert(uid);
                continue;
            }

            if let Some(inner) = rule.strip_prefix('[').and_then(|s| s.strip_suffix(']'))
                && !inner.is_empty()
            {
                usernames.insert(inner.to_string());
                continue;
            }

            keywords.push(rule);
        }

        Ok(Self::Literal {
            uids,
            usernames,
            keywords,
        })
    }

    /// Return `true` if `item` matches any configured blacklist rule.
    #[inline]
    fn matches(&self, item: &DanmakuRecord, arena: &StringArena) -> bool {
        match self {
            Self::Empty => false,
            Self::Regex(set) => !item.text.is_empty() && set.is_match(arena.get(item.text)),
            Self::Literal {
                uids,
                usernames,
                keywords,
            } => {
                if !uids.is_empty()
                    && let Some(uid) = item.user_uid
                    && uids.contains(&uid)
                {
                    return true;
                }
                if !usernames.is_empty()
                    && !item.user_name.is_empty()
                    && usernames.contains(arena.get(item.user_name))
                {
                    return true;
                }
                if !keywords.is_empty() && !item.text.is_empty() {
                    let text = arena.get(item.text);
                    if keywords.iter().any(|kw| text.contains(kw.as_str())) {
                        return true;
                    }
                }
                false
            }
        }
    }
}

/// Filter, normalize font sizes, sort by `(time_ms, seq)`, and merge same-centisecond gifts in `pool`
/// using a pre-compiled [`CompiledFilter`].
pub(crate) fn prepare_pool_with_filter(pool: &mut Pool, config: &Config, filter: &CompiledFilter) {
    apply_static_blocks(pool, config, filter);
    normalize_font_sizes(pool, config);
    sort_pool_stable(&mut pool.items);
    merge_same_timestamp_gifts(pool);
    pool.prepared = true;
}

#[inline]
fn is_normalizable_fontsize_target(item: &DanmakuRecord) -> bool {
    item.is_normal() || (matches!(item.payload, RecordPayload::Special(_)) && item.is_blocked())
}

/// Normalize font sizes on `Normal` and blocked `Special` items according to
/// `font_size_strict` / `font_size_norm`.
fn normalize_font_sizes(pool: &mut Pool, config: &Config) {
    if config.typography.font_size_strict {
        for item in &mut pool.items {
            if is_normalizable_fontsize_target(item) {
                item.fontsize = BASELINE_FONT_SIZE;
            }
        }
    } else if config.typography.font_size_norm {
        let res_y = i32::try_from(config.canvas.resolution.height).unwrap_or(i32::MAX);
        let needs_norm = pool
            .items
            .iter()
            .any(|item| item.is_normal() && (item.fontsize <= 0 || item.fontsize >= res_y));
        if needs_norm {
            for item in &mut pool.items {
                if is_normalizable_fontsize_target(item) {
                    item.fontsize = BASELINE_FONT_SIZE;
                }
            }
        }
    }
}

/// Apply static category, color, and blacklist block flags to items in `pool`.
fn apply_static_blocks(pool: &mut Pool, config: &Config, blacklist: &CompiledFilter) {
    let block_rules = config.filter.block_rules;
    let arena = &pool.arena;

    for item in &mut pool.items {
        match item.payload {
            RecordPayload::Normal(mode) => {
                let (rule, reason) = match mode {
                    NormalMode::R2L => (BlockRules::R2L, BlockReasons::R2L),
                    NormalMode::L2R => (BlockRules::L2R, BlockReasons::L2R),
                    NormalMode::Top => (BlockRules::TOP, BlockReasons::TOP),
                    NormalMode::Bottom => (BlockRules::BOTTOM, BlockReasons::BOTTOM),
                };
                if block_rules.contains(rule) {
                    item.blocked |= reason;
                }
                if block_rules.contains(BlockRules::COLOR) && (item.color & WHITE_RGB) != WHITE_RGB
                {
                    item.blocked |= BlockReasons::COLOR;
                }
                if blacklist.matches(item, arena) {
                    item.blocked |= BlockReasons::BLACKLIST;
                }
            }
            RecordPayload::Special(_) => {
                if block_rules.contains(BlockRules::SPECIAL) {
                    item.blocked |= BlockReasons::SPECIAL;
                }
                if blacklist.matches(item, arena) {
                    item.blocked |= BlockReasons::BLACKLIST;
                }
            }
            RecordPayload::SuperChat(_) | RecordPayload::Gift(_) | RecordPayload::Guard(_) => {
                if blacklist.matches(item, arena) {
                    item.blocked |= BlockReasons::BLACKLIST;
                }
            }
            RecordPayload::Code | RecordPayload::Unknown(_) => {}
        }
    }
}

/// Sort `items` by `(time_ms, seq)`, skipping work in $O(N)$ when already ordered.
fn sort_pool_stable(items: &mut [DanmakuRecord]) {
    let already_sorted = items
        .windows(2)
        .all(|w| (w[0].time_ms, w[0].seq) <= (w[1].time_ms, w[1].seq));
    if !already_sorted {
        items.sort_by_key(|item| (item.time_ms, item.seq));
    }
}

/// Return `true` when two gift records originate from the same sender, comparing non-zero UIDs
/// when both are present and falling back to non-empty display names otherwise.
#[inline]
pub(crate) fn same_gift_sender(
    uid_a: Option<u64>,
    name_a: &str,
    uid_b: Option<u64>,
    name_b: &str,
) -> bool {
    match (uid_a.filter(|&u| u != 0), uid_b.filter(|&u| u != 0)) {
        (Some(a), Some(b)) => a == b,
        _ => !name_a.is_empty() && name_a == name_b,
    }
}

/// Merge unblocked `Gift` items within each contiguous `quantize_ass_ms(time_ms)` centisecond
/// group when they share the same sender and gift name, even when non-gift records sit between them.
fn merge_same_timestamp_gifts(pool: &mut Pool) {
    if pool.items.len() <= 1 {
        return;
    }

    let mut write_idx = 0usize;
    let mut group_q_ms = i64::MIN;
    let mut group_gift_indices: SmallVec<[usize; 8]> = SmallVec::new();

    for read_idx in 0..pool.items.len() {
        let q_ms = quantize_ass_ms(pool.items[read_idx].time_ms);
        if q_ms != group_q_ms {
            group_q_ms = q_ms;
            group_gift_indices.clear();
        }

        if !pool.items[read_idx].is_blocked()
            && let RecordPayload::Gift(src_gift) = pool.items[read_idx].payload
        {
            let curr_uid = pool.items[read_idx].user_uid;
            let curr_user = pool.arena.get(pool.items[read_idx].user_name);
            let curr_gift_name = pool.arena.get(src_gift.name);

            let merge_target = group_gift_indices.iter().copied().find(|&cand_idx| {
                let cand = &pool.items[cand_idx];
                let RecordPayload::Gift(cand_gift) = cand.payload else {
                    return false;
                };
                same_gift_sender(
                    cand.user_uid,
                    pool.arena.get(cand.user_name),
                    curr_uid,
                    curr_user,
                ) && pool.arena.get(cand_gift.name) == curr_gift_name
            });

            if let Some(target_idx) = merge_target
                && let RecordPayload::Gift(dst) = &mut pool.items[target_idx].payload
            {
                dst.count = dst.count.saturating_add(src_gift.count);
                dst.price_milli = dst.price_milli.saturating_add(src_gift.price_milli);
                dst.duration_ms = dst.duration_ms.max(src_gift.duration_ms);
                continue;
            }

            if write_idx != read_idx {
                pool.items.swap(write_idx, read_idx);
            }
            group_gift_indices.push(write_idx);
            write_idx += 1;
            continue;
        }

        if write_idx != read_idx {
            pool.items.swap(write_idx, read_idx);
        }
        write_idx += 1;
    }

    pool.items.truncate(write_idx);
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use tempfile::NamedTempFile;

    use super::*;
    use crate::model::{
        GiftRecord, GuardLevel, GuardRecord, SpecialParams, SpecialRecord, SuperChat, TextSpan,
    };

    fn run_prepare(pool: &mut Pool, config: &Config) -> Result<usize> {
        let total = pool.parsed_count;
        let compiled = CompiledFilter::compile(&config.filter)?;
        prepare_pool_with_filter(pool, config, &compiled);
        Ok(total)
    }

    #[allow(clippy::too_many_arguments)]
    fn make_normal(
        pool: &mut Pool,
        time_ms: i64,
        mode: NormalMode,
        text: &str,
        user: Option<&str>,
        uid: Option<u64>,
        color: u32,
        fontsize: i32,
    ) {
        let text_span = pool.arena.intern(text).unwrap();
        let user_span = match user {
            Some(u) => pool.arena.intern(u).unwrap(),
            None => TextSpan::EMPTY,
        };
        pool.push_record(DanmakuRecord {
            time_ms,
            seq: 0,
            fontsize,
            color,
            blocked: BlockReasons::empty(),
            has_user: user.is_some(),
            user_uid: uid,
            user_id_raw: TextSpan::EMPTY,
            user_name: user_span,
            text: text_span,
            payload: RecordPayload::Normal(mode),
        })
        .unwrap();
    }

    #[allow(clippy::too_many_arguments)]
    fn make_gift(
        pool: &mut Pool,
        time_ms: i64,
        user: &str,
        uid: Option<u64>,
        gift_name: &str,
        count: u32,
        price_milli: i64,
        duration_ms: i64,
    ) {
        let user_span = pool.arena.intern(user).unwrap();
        let gift_span = pool.arena.intern(gift_name).unwrap();
        pool.push_record(DanmakuRecord {
            time_ms,
            seq: 0,
            fontsize: BASELINE_FONT_SIZE,
            color: WHITE_RGB,
            blocked: BlockReasons::empty(),
            has_user: true,
            user_uid: uid,
            user_id_raw: TextSpan::EMPTY,
            user_name: user_span,
            text: TextSpan::EMPTY,
            payload: RecordPayload::Gift(GiftRecord {
                name: gift_span,
                count,
                price_milli,
                duration_ms,
            }),
        })
        .unwrap();
    }

    #[test]
    fn blacklist_uid_64bit_username_keyword_and_crlf_file() {
        let mut file = NamedTempFile::new().unwrap();
        file.write_all(b"\xEF\xBB\xBF<5000000000>\r\n[Spammer]\r\n\r\nbadword\r\n")
            .unwrap();

        let mut config = Config::default();
        config.filter.extend_from_file(file.path()).unwrap();
        config
            .filter
            .blacklist_rules
            .push("extra_bad\r\n".to_string());

        let mut pool = Pool::default();
        // 0: 64-bit UID match (> 32-bit range)
        make_normal(
            &mut pool,
            1000,
            NormalMode::R2L,
            "hello",
            Some("NormalUser"),
            Some(5_000_000_000),
            WHITE_RGB,
            25,
        );
        // 1: Lower-32-bit collision must NOT match 5_000_000_000
        make_normal(
            &mut pool,
            1010,
            NormalMode::R2L,
            "hello",
            Some("NormalUser"),
            Some(5_000_000_000u64 & 0xFFFF_FFFF),
            WHITE_RGB,
            25,
        );
        // 2: Username match
        make_normal(
            &mut pool,
            1020,
            NormalMode::R2L,
            "clean text",
            Some("Spammer"),
            Some(123),
            WHITE_RGB,
            25,
        );
        // 3: Keyword substring match (with CRLF stripped from rule)
        make_normal(
            &mut pool,
            1030,
            NormalMode::R2L,
            "contains badword inside",
            Some("Bob"),
            Some(456),
            WHITE_RGB,
            25,
        );
        // 4: In-memory rule match
        make_normal(
            &mut pool,
            1040,
            NormalMode::R2L,
            "this is extra_bad!",
            Some("Carol"),
            Some(789),
            WHITE_RGB,
            25,
        );
        // 5: MsgBox SuperChat blocked by username
        let sc_text = pool.arena.intern("nice stream").unwrap();
        let sc_user = pool.arena.intern("Spammer").unwrap();
        pool.push_record(DanmakuRecord {
            time_ms: 1050,
            seq: 0,
            fontsize: 25,
            color: WHITE_RGB,
            blocked: BlockReasons::empty(),
            has_user: true,
            user_uid: Some(99),
            user_id_raw: TextSpan::EMPTY,
            user_name: sc_user,
            text: sc_text,
            payload: RecordPayload::SuperChat(SuperChat {
                price_milli: 30_000,
                duration_ms: 60_000,
            }),
        })
        .unwrap();
        // 6: Guard blocked by 64-bit UID
        let g_name = pool.arena.intern("舰长").unwrap();
        pool.push_record(DanmakuRecord {
            time_ms: 1060,
            seq: 0,
            fontsize: 25,
            color: WHITE_RGB,
            blocked: BlockReasons::empty(),
            has_user: true,
            user_uid: Some(5_000_000_000),
            user_id_raw: TextSpan::EMPTY,
            user_name: TextSpan::EMPTY,
            text: TextSpan::EMPTY,
            payload: RecordPayload::Guard(GuardRecord {
                name: g_name,
                level: GuardLevel::Captain,
                count: 1,
                price_milli: 198_000,
                duration_ms: 5_000,
            }),
        })
        .unwrap();

        let total = run_prepare(&mut pool, &config).unwrap();
        assert_eq!(total, 7);
        assert!(pool.items[0].blocked.contains(BlockReasons::BLACKLIST));
        assert!(!pool.items[1].is_blocked());
        assert!(pool.items[2].blocked.contains(BlockReasons::BLACKLIST));
        assert!(pool.items[3].blocked.contains(BlockReasons::BLACKLIST));
        assert!(pool.items[4].blocked.contains(BlockReasons::BLACKLIST));
        assert!(pool.items[5].blocked.contains(BlockReasons::BLACKLIST));
        assert!(pool.items[6].blocked.contains(BlockReasons::BLACKLIST));
    }

    #[test]
    fn blacklist_regex_set_and_invalid_pattern_error() {
        let mut config = Config::default();
        config.filter.blacklist_regex = true;
        config.filter.blacklist_rules = vec![r"^spam\d+$".to_string(), r"(?i)promo".to_string()];

        let mut pool = Pool::default();
        make_normal(
            &mut pool,
            100,
            NormalMode::R2L,
            "spam42",
            None,
            None,
            WHITE_RGB,
            25,
        );
        make_normal(
            &mut pool,
            200,
            NormalMode::R2L,
            "Buy PROMO now",
            None,
            None,
            WHITE_RGB,
            25,
        );
        make_normal(
            &mut pool,
            300,
            NormalMode::R2L,
            "normal chat",
            None,
            None,
            WHITE_RGB,
            25,
        );

        run_prepare(&mut pool, &config).unwrap();
        assert!(pool.items[0].blocked.contains(BlockReasons::BLACKLIST));
        assert!(pool.items[1].blocked.contains(BlockReasons::BLACKLIST));
        assert!(!pool.items[2].is_blocked());

        config.filter.blacklist_rules.push("[unclosed".to_string());
        let err = run_prepare(&mut pool, &config).unwrap_err();
        match err {
            Error::InvalidRegex { pattern, .. } => assert_eq!(pattern, "[unclosed"),
            other => panic!("expected InvalidRegex, got {other:?}"),
        }
    }

    fn make_special(pool: &mut Pool, time_ms: i64, text: &str, fontsize: i32) {
        let sp_text = pool.arena.intern(text).unwrap();
        pool.push_record(DanmakuRecord {
            time_ms,
            seq: 0,
            fontsize,
            color: WHITE_RGB,
            blocked: BlockReasons::empty(),
            has_user: false,
            user_uid: None,
            user_id_raw: TextSpan::EMPTY,
            user_name: TextSpan::EMPTY,
            text: sp_text,
            payload: RecordPayload::Special(Box::new(SpecialRecord {
                params: SpecialParams {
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
                font_name: TextSpan::EMPTY,
            })),
        })
        .unwrap();
    }

    #[test]
    fn static_block_modes_and_font_normalization() {
        let mut config = Config::default();
        config.filter.block_rules = BlockRules::TOP | BlockRules::COLOR | BlockRules::SPECIAL;
        config.typography.font_size_norm = true;

        let mut pool = Pool::default();
        make_normal(
            &mut pool,
            2000,
            NormalMode::R2L,
            "a",
            None,
            None,
            0xFF0000,
            0,
        );
        make_normal(
            &mut pool,
            1000,
            NormalMode::Top,
            "b",
            None,
            None,
            WHITE_RGB,
            36,
        );
        make_special(&mut pool, 500, "sp_blocked_mode", 50);

        run_prepare(&mut pool, &config).unwrap();
        assert_eq!(pool.items[0].time_ms, 500);
        assert_eq!(pool.items[0].fontsize, BASELINE_FONT_SIZE);
        assert!(pool.items[0].blocked.contains(BlockReasons::SPECIAL));

        assert_eq!(pool.items[1].time_ms, 1000);
        assert_eq!(pool.items[1].fontsize, BASELINE_FONT_SIZE);
        assert!(pool.items[1].blocked.contains(BlockReasons::TOP));

        assert_eq!(pool.items[2].time_ms, 2000);
        assert_eq!(pool.items[2].fontsize, BASELINE_FONT_SIZE);
        assert!(pool.items[2].blocked.contains(BlockReasons::COLOR));

        let mut neg_cfg = Config::default();
        neg_cfg.typography.font_size_norm = true;
        neg_cfg.filter.blacklist_rules = vec!["bad_sp".to_string()];

        let mut neg_pool = Pool::default();
        make_normal(
            &mut neg_pool,
            100,
            NormalMode::R2L,
            "neg",
            None,
            None,
            WHITE_RGB,
            -5,
        );
        make_special(&mut neg_pool, 200, "bad_sp", 60);
        make_special(&mut neg_pool, 300, "keep_sp", 48);

        run_prepare(&mut neg_pool, &neg_cfg).unwrap();
        assert_eq!(neg_pool.items[0].fontsize, BASELINE_FONT_SIZE);
        assert!(neg_pool.items[1].is_blocked());
        assert_eq!(neg_pool.items[1].fontsize, BASELINE_FONT_SIZE);
        assert!(!neg_pool.items[2].is_blocked());
        assert_eq!(neg_pool.items[2].fontsize, 48);

        let mut strict_cfg = Config::default();
        strict_cfg.typography.font_size_strict = true;
        strict_cfg.filter.blacklist_rules = vec!["bad_sp".to_string()];

        let mut strict_pool = Pool::default();
        make_normal(
            &mut strict_pool,
            100,
            NormalMode::R2L,
            "big",
            None,
            None,
            WHITE_RGB,
            36,
        );
        make_special(&mut strict_pool, 200, "bad_sp", 60);
        make_special(&mut strict_pool, 300, "keep_sp", 48);

        run_prepare(&mut strict_pool, &strict_cfg).unwrap();
        assert_eq!(strict_pool.items[0].fontsize, BASELINE_FONT_SIZE);
        assert_eq!(strict_pool.items[1].fontsize, BASELINE_FONT_SIZE);
        assert_eq!(strict_pool.items[2].fontsize, 48);
    }

    #[test]
    fn sort_preserves_millisecond_stability_and_merges_same_centisecond_gifts() {
        let config = Config::default();

        let mut sub_pool = Pool::default();
        make_normal(
            &mut sub_pool,
            1004,
            NormalMode::R2L,
            "late",
            None,
            None,
            WHITE_RGB,
            25,
        );
        make_normal(
            &mut sub_pool,
            1001,
            NormalMode::R2L,
            "early_a",
            None,
            None,
            WHITE_RGB,
            25,
        );
        make_normal(
            &mut sub_pool,
            1001,
            NormalMode::R2L,
            "early_b",
            None,
            None,
            WHITE_RGB,
            25,
        );

        run_prepare(&mut sub_pool, &config).unwrap();
        let order: Vec<(i64, u32, &str)> = sub_pool
            .items
            .iter()
            .map(|it| (it.time_ms, it.seq, sub_pool.arena.get(it.text)))
            .collect();
        assert_eq!(
            order,
            vec![
                (1001, 1, "early_a"),
                (1001, 2, "early_b"),
                (1004, 0, "late")
            ]
        );

        let mut split_pool = Pool::default();
        make_gift(
            &mut split_pool,
            1501,
            "Alice",
            Some(42),
            "Rocket",
            2,
            2000,
            5000,
        );
        make_normal(
            &mut split_pool,
            1502,
            NormalMode::R2L,
            "intervening chat",
            None,
            None,
            WHITE_RGB,
            25,
        );
        make_gift(
            &mut split_pool,
            1504,
            "Alice",
            Some(42),
            "Rocket",
            3,
            3000,
            7000,
        );

        let split_total = run_prepare(&mut split_pool, &config).unwrap();
        assert_eq!(split_total, 3);
        assert_eq!(split_pool.items.len(), 2);
        assert_eq!(split_pool.items[0].time_ms, 1501);
        match split_pool.items[0].payload {
            RecordPayload::Gift(g) => {
                assert_eq!(split_pool.arena.get(g.name), "Rocket");
                assert_eq!(g.count, 5);
                assert_eq!(g.price_milli, 5000);
                assert_eq!(g.duration_ms, 7000);
            }
            ref other => panic!("expected merged gift, got {other:?}"),
        }
        assert_eq!(split_pool.items[1].time_ms, 1502);
        assert!(split_pool.items[1].is_normal());
    }
}
