//! The manifest planner: snapshot -> normalized segment descriptors.
//!
//! `plan` is a deterministic function over `(snapshot, ctx)` — no I/O, no
//! clock reads. It owns *all* playlist-specific normalization (URI resolution,
//! query inheritance, identity, BYTERANGE offsets, encryption metadata, ad
//! filtering); later stages compare keys, never URLs, and never inspect raw
//! `MediaSegment` fields to decide identity.
//!
//! `PlannerContext` is owned by the reactor and threaded through every call,
//! because two pieces of normalization are inherently cross-snapshot: the
//! BYTERANGE inference chain (a snapshot's first BYTERANGE segment may
//! continue a chain started in the previous snapshot) and the decision
//! watermark used for window-slide gap detection.

use std::sync::Arc;

use tracing::{debug, trace, warn};
use url::Url;

use crate::DownloadError;
use crate::hls::twitch_processor::{PREFETCH_SEGMENT_TITLE, TwitchPlaylistProcessor};
use crate::redact::{redact_url_for_log, redact_url_str};
use crate::segment_engine::control::{
    EngineNotice, PlanOutcome, PruneWindow, ResetKind, SegmentPlanner, SourceFailure, TerminalCause,
};

use super::super::soop_processor::is_preloading_segment;
use super::super::twitcasting_processor::is_preroll_segment;
use super::super::web_protection;

use super::descriptor::{
    EffectiveIv, EncryptionDescriptor, EncryptionMethod, KeyFormat, SegmentDescriptor, SegmentMeta,
    SegmentSource, inherit_query_params, query_params,
};
use super::identity::{
    ByteRangeKey, IdentityPolicy, SegmentIdentityPolicy, SegmentKey, SegmentKind,
};
use super::watcher::PlaylistSnapshot;

/// Inclusive MSN range.
pub type MsnRange = (u64, u64);

#[derive(Debug, Default)]
pub struct Planned {
    /// Every plannable segment in the window — including already-known keys,
    /// which `SegmentStateStore::ingest` uses to refresh volatile fetch
    /// metadata (re-discovery is not a no-op).
    pub descriptors: Vec<SegmentDescriptor>,
    /// MSNs proven gone: the window slid past them before they were ever
    /// decided (including across coalesced snapshots). Forwarded as explicit
    /// `AssemblerInput::Skipped`, never a silent stall.
    pub missing: Vec<MsnRange>,
    /// MSNs that will never be planned because they are unusable: empty
    /// URIs, uninferable BYTERANGEs, malformed URLs. Decided exactly once
    /// (watermark-gated).
    pub skipped: Vec<MsnRange>,
    /// MSNs dropped by policy although the source served them: ads and
    /// placeholder segments. Kept apart from `skipped` because the source is
    /// delivering, so they count as liveness. Decided exactly once.
    pub filtered: Vec<MsnRange>,
    /// A media-sequence reset was detected: the window regressed too far to
    /// be a stale edge response. Output continuity cannot be preserved across
    /// a reset (every re-based payload would sit below the assembler's emit
    /// cursor and be stale-rejected forever), so the reactor surfaces this as
    /// a pipeline error and the stream must restart as a new session.
    pub reset: bool,
}

#[derive(Debug)]
pub struct PlannerContext {
    policy: SegmentIdentityPolicy,
    /// First MSN for which no plan/skip decision has been made yet. The
    /// baseline for window-slide gap detection and the guard that makes skip
    /// decisions one-shot across refreshes.
    next_undecided_msn: Option<u64>,
    /// BYTERANGE inference anchor, keyed by the MSN it applies to. A segment
    /// at `next_msn` with `uri` and no explicit offset starts at
    /// `next_offset`. Keying on MSN (not just URI) keeps re-derivation
    /// deterministic when an overlapping window is re-scanned: each segment
    /// re-anchors the chain for *its own* successor, so a new tail segment
    /// infers from the true end of the segment before it rather than a stale
    /// anchor. It also survives refresh boundaries (the predecessor sliding
    /// out of the window) because the anchor is carried across plan() calls.
    byterange_chain: Option<ByteChain>,
    /// Last non-empty segment URI, for BYTERANGE entries that omit the URI.
    last_non_empty_segment_uri: Option<String>,
    /// Active `EXT-X-KEY` scope. The parser attaches a key tag only to the
    /// segment immediately following it, but per RFC 8216 §4.3.2.4 a key
    /// applies to every later segment until the next key tag — including
    /// across refresh boundaries.
    current_key: Option<hls::Key>,
    /// All active sample-level DRM `#EXT-X-KEY` tags on the current scope
    /// (FairPlay/Widevine/PlayReady sidecars) so multi-DRM metadata survives
    /// across segments and playlist refreshes.
    current_drm_keys: Vec<hls::Key>,
    /// Active `EXT-X-MAP` scope, propagated for the same reason as
    /// `current_key`: a map applies to every following segment until the next
    /// map tag (RFC 8216 §4.3.2.5).
    current_map: Option<hls::Map>,
    /// Stateful Twitch ad detection (stitched-ad dateranges span snapshots).
    twitch: Option<TwitchPlaylistProcessor>,
    /// When true, SOOP `preloading` placeholder segments are skipped at plan
    /// time without removing them from the playlist (MSN indices stay stable).
    soop: bool,
    /// When true, the loading screen TwitCasting serves before a broadcast's
    /// own segments is left out, along with its init map.
    twitcasting: bool,
    /// When true, `SAMPLE-AES` / `SAMPLE-AES-CTR` / `SAMPLE-AES-CENC` on fMP4
    /// segments (accompanied by `EXT-X-MAP`) is accepted for post-assembly CENC
    /// decryption instead of rejected as unsupported.
    drm_enabled: bool,
    /// Set by the first plan: the stream is a finished playlist, one that
    /// carries `EXT-X-ENDLIST` from its first fetch. Its media is then
    /// identified by MSN as well as URI, because a finished playlist may list
    /// the same resource at several positions and each is its own segment. A
    /// live playlist is identified by URI alone: its window is re-listed on
    /// every refresh, and a server that renumbers it must not make the same
    /// segment download twice.
    finished: Option<bool>,
}

impl PlannerContext {
    pub fn new(policy: SegmentIdentityPolicy, twitch: bool, soop: bool) -> Self {
        Self {
            policy,
            next_undecided_msn: None,
            byterange_chain: None,
            last_non_empty_segment_uri: None,
            current_key: None,
            current_drm_keys: Vec::new(),
            current_map: None,
            twitch: twitch.then(TwitchPlaylistProcessor::new),
            soop,
            twitcasting: false,
            drm_enabled: false,
            finished: None,
        }
    }

    pub fn with_twitcasting(mut self, enabled: bool) -> Self {
        self.twitcasting = enabled;
        self
    }

    pub fn with_drm(mut self, enabled: bool) -> Self {
        self.drm_enabled = enabled;
        self
    }
}

impl SegmentPlanner for PlannerContext {
    type Snapshot = PlaylistSnapshot;

    fn plan(&mut self, snapshot: &PlaylistSnapshot) -> PlanOutcome {
        let mut outcome = PlanOutcome {
            generation: snapshot.generation,
            terminal: snapshot.terminal.clone(),
            ..PlanOutcome::default()
        };
        // A failed snapshot ends the stream; planning it would only advance
        // the context.
        if matches!(snapshot.terminal, Some(TerminalCause::Failed(_))) {
            return outcome;
        }
        let planned = plan(snapshot, self);
        let playlist = snapshot.playlist.as_ref();
        let committed_len = playlist
            .segments
            .iter()
            .filter(|s| s.title.as_deref() != Some(PREFETCH_SEGMENT_TITLE))
            .count();
        outcome.descriptors = planned.descriptors;
        outcome.missing = planned.missing;
        outcome.skipped = planned.skipped;
        outcome.filtered = planned.filtered;
        outcome.reset = planned.reset.then_some(ResetKind::SequenceRegressed);
        outcome.prune = Some(PruneWindow {
            start: playlist.media_sequence,
            len: committed_len,
        });
        outcome.notices.push(EngineNotice::ManifestRefreshed {
            sequence_base: playlist.media_sequence,
            target_duration: clamp_target_duration(playlist.target_duration as f64),
        });
        if matches!(snapshot.terminal, Some(TerminalCause::End)) {
            outcome.notices.push(EngineNotice::End);
        }
        outcome
    }

    fn failure_error(&self, failure: SourceFailure) -> DownloadError {
        let reason = match failure {
            SourceFailure::Reset(ResetKind::SequenceRegressed) => {
                "media-sequence reset on the playlist; stream must restart".to_string()
            }
            SourceFailure::Lost => {
                "playlist watcher stopped without signalling a cause".to_string()
            }
        };
        DownloadError::Playlist { reason }
    }
}

/// One segment as the planner iterates it, after optional Twitch processing.
struct ScanSegment<'a> {
    segment: &'a hls::MediaSegment,
    is_ad: bool,
    discontinuity: bool,
}

/// BYTERANGE inference anchor. `next_offset` is where a segment at `next_msn`
/// with matching `uri` and no explicit offset begins.
#[derive(Debug, Clone)]
struct ByteChain {
    uri: String,
    next_offset: u64,
    next_msn: u64,
}

/// Smallest regression below the watermark treated as a media-sequence reset
/// rather than a stale window, however short the window is.
const MIN_RESET_REGRESSION: u64 = 16;

/// Clamp `#EXT-X-TARGETDURATION` to a sane finite bound (`0.0..=3600.0` seconds)
/// so hostile or corrupt playlists cannot overflow `Duration` conversions.
pub(crate) fn clamp_target_duration(secs: f64) -> f64 {
    if secs.is_nan() || secs < 0.0 {
        0.0
    } else {
        secs.min(3600.0)
    }
}

pub fn plan(snapshot: &PlaylistSnapshot, ctx: &mut PlannerContext) -> Planned {
    let mut planned = Planned::default();
    let playlist = snapshot.playlist.as_ref();
    let first_plan = ctx.next_undecided_msn.is_none();
    let finished = *ctx.finished.get_or_insert(first_plan && playlist.end_list);
    let window_start = playlist.media_sequence;
    let committed_count = playlist
        .segments
        .iter()
        .filter(|s| s.title.as_deref() != Some(PREFETCH_SEGMENT_TITLE))
        .count() as u64;
    let committed_end = window_start.saturating_add(committed_count);

    // MSN-base gap: the window slid past undecided MSNs (possibly across
    // coalesced snapshot generations). Mark them missing — explicitly.
    // Speculative `#EXT-X-TWITCH-PREFETCH` tail entries are excluded from
    // `committed_end` so their count never advances the decision watermark or
    // triggers false stale-window / sequence-reset branches.
    if let Some(next_undecided) = ctx.next_undecided_msn {
        if window_start > next_undecided {
            debug!(
                from = next_undecided,
                to = window_start - 1,
                generation = snapshot.generation,
                "window slid past unplanned MSNs"
            );
            planned.missing.push((next_undecided, window_start - 1));
        } else if committed_end < next_undecided {
            let regression = next_undecided - committed_end;
            // An empty window has nothing to re-base, so it cannot prove a
            // reset; a short one gets a floor so one lagging edge serving a
            // 1-2 segment window does not end the recording.
            let reset_threshold = committed_count.saturating_mul(4).max(MIN_RESET_REGRESSION);
            if committed_count > 0 && regression > reset_threshold {
                // A genuine media-sequence reset (playlist restart). The
                // assembler's emit cursor cannot regress, so every re-based
                // payload would be stale-rejected and the stream would
                // silently download-and-discard forever. Surface a pipeline
                // error instead; the caller restarts a new session.
                warn!(
                    window_start,
                    window_end = committed_end,
                    watermark = next_undecided,
                    "media-sequence reset detected; surfacing as pipeline error"
                );
                planned.reset = true;
            } else {
                // A stale window from a lagging CDN edge: nothing new can be
                // decided, and re-scanning would re-anchor the BYTERANGE
                // chain to old ranges and regress fetch URLs to older
                // generations. Plan nothing and wait for a fresh window.
                debug!(
                    window_start,
                    window_end = committed_end,
                    watermark = next_undecided,
                    generation = snapshot.generation,
                    "stale playlist window; planning nothing"
                );
            }
            return planned;
        }
    }

    let base_url = Url::parse(snapshot.base_url.as_ref()).ok();
    let parent_params = query_params(snapshot.parent_query.as_deref());
    // The seed may change between refreshes; each segment uses the one from
    // the snapshot that listed it.
    let scramble_seed = web_protection::playlist_seed(playlist);

    let scan: Vec<ScanSegment<'_>> = match ctx.twitch.as_mut() {
        Some(twitch) => twitch
            .process_playlist(playlist)
            .into_iter()
            .map(|p| ScanSegment {
                segment: p.segment,
                is_ad: p.is_ad,
                discontinuity: p.discontinuity,
            })
            .collect(),
        None => playlist
            .segments
            .iter()
            .map(|segment| ScanSegment {
                segment,
                is_ad: false,
                discontinuity: segment.discontinuity,
            })
            .collect(),
    };

    // Emit an init descriptor whenever the active map key changes (URI plus
    // byte range — a same-URI different-range map rotation is a distinct
    // resource), including when a playlist rotates A -> B -> A.
    let mut last_emitted_init_key: Option<SegmentKey> = None;
    let watermark = ctx.next_undecided_msn;
    let skip = |ranges: &mut Vec<MsnRange>, msn: u64| {
        // Coalesce contiguous MSNs produced within this scan.
        if let Some((_, to)) = ranges.last_mut()
            && to.checked_add(1) == Some(msn)
        {
            *to = msn;
        } else {
            ranges.push((msn, msn));
        }
    };

    for (idx, scanned) in scan.iter().enumerate() {
        let msn = window_start.saturating_add(idx as u64);
        let deciding = watermark.is_none_or(|w| msn >= w);
        let segment = scanned.segment;
        let is_prefetch = segment.title.as_deref() == Some(PREFETCH_SEGMENT_TITLE);

        // --- Init map (EXT-X-MAP) ---
        // A map tag opens a scope covering every following segment until the
        // next map tag (RFC 8216 §4.3.2.5); the parser attaches it only to
        // the segment it precedes, so the scope is propagated via current_map.
        // A playlist-level X-MAP re-seeds current_map at the start of each
        // snapshot; if a refresh omits it, the carried scope remains active.
        if !is_prefetch && segment.map.is_some() {
            ctx.current_map = segment.map.clone();
        }
        let scoped_map = if is_prefetch {
            segment.map.as_ref().or(ctx.current_map.as_ref())
        } else {
            ctx.current_map.as_ref()
        };

        // --- Encryption normalization (shared by init + media) ---
        // A key tag opens a scope covering every following segment until the
        // next tag with the same KEYFORMAT (RFC 8216 §4.3.2.4). Walk all key
        // tags attached to this segment in playlist order so `METHOD=NONE`
        // clears an active `identity` scope even when a DRM-only key follows on
        // the same segment, while a non-identity DRM sidecar key never clobbers
        // an active `identity` scope. Speculative prefetch entries do not
        // mutate cross-segment scopes.
        let segment_keys: &[hls::Key] = if !segment.keys.is_empty() {
            &segment.keys
        } else {
            segment.key.as_slice()
        };
        let prefetch_key;
        let prefetch_drm_keys;
        let (scoped_key, scoped_drm_keys): (Option<&hls::Key>, &[hls::Key]) =
            if segment_keys.is_empty() {
                (ctx.current_key.as_ref(), ctx.current_drm_keys.as_slice())
            } else {
                let mut working_key = ctx.current_key.clone();
                let mut working_drm_keys = ctx.current_drm_keys.clone();
                for key in segment_keys {
                    apply_drm_key_tag(&mut working_drm_keys, key);
                    if key.method == hls::KeyMethod::None {
                        working_key = None;
                    } else if key.is_identity_format()
                        || !working_key
                            .as_ref()
                            .is_some_and(|existing| existing.is_identity_format())
                    {
                        working_key = Some(key.clone());
                    }
                }
                if !is_prefetch {
                    ctx.current_key = working_key;
                    ctx.current_drm_keys = working_drm_keys;
                    (ctx.current_key.as_ref(), ctx.current_drm_keys.as_slice())
                } else {
                    prefetch_key = working_key;
                    prefetch_drm_keys = working_drm_keys;
                    (prefetch_key.as_ref(), prefetch_drm_keys.as_slice())
                }
            };
        let encryption = scoped_key.and_then(|key| {
            normalize_encryption(
                key,
                msn,
                &base_url,
                &parent_params,
                &ctx.policy,
                ctx.drm_enabled,
                scoped_map.is_some(),
            )
        });
        let resolve_hls_key = |key: &hls::Key| {
            let mut key = key.clone();
            if let Some(uri) = key.uri.as_deref()
                && !uri.starts_with("data:")
                && !uri.starts_with("skd:")
            {
                let absolute = resolve_uri(&base_url, uri).unwrap_or_else(|| uri.to_string());
                key.uri = Some(merge_params(&parent_params, &absolute));
            }
            key
        };
        let resolved_key = scoped_key.map(&resolve_hls_key);
        let resolved_drm_keys: Vec<hls::Key> =
            if scoped_key.is_some_and(|key| key.method.is_sample_aes_cenc()) {
                scoped_drm_keys.iter().map(resolve_hls_key).collect()
            } else {
                Vec::new()
            };

        // Dropped before the init map is planned: the loading screen has its
        // own map, and an init without media would still reach the output.
        if ctx.twitcasting && is_preroll_segment(segment, scoped_map) {
            if deciding {
                debug!(msn, uri = %redact_url_for_log(&segment.uri), "dropping TwitCasting preroll segment");
                skip(&mut planned.filtered, msn);
            }
            continue;
        }

        // The init key the media segments below this map depend on, so the
        // assembler can gate media emission on its arrival.
        let mut active_init_key: Option<SegmentKey> = None;
        if let Some(map_info) = scoped_map
            && let Some(absolute_map_uri) = resolve_uri(&base_url, &map_info.uri)
        {
            let final_map_uri = merge_params(&parent_params, &absolute_map_uri);
            if let Some(descriptor) = build_init_descriptor(
                &final_map_uri,
                map_info,
                msn,
                scanned.discontinuity,
                init_map_encryption(encryption.clone()),
                resolved_key.clone(),
                resolved_drm_keys.clone(),
                &ctx.policy,
            ) {
                active_init_key = Some(descriptor.key.clone());
                if last_emitted_init_key.as_ref() != Some(&descriptor.key) {
                    last_emitted_init_key = Some(descriptor.key.clone());
                    planned.descriptors.push(descriptor);
                }
            } else {
                warn!(msn, uri = %redact_url_for_log(&final_map_uri), "unparseable init map URI");
            }
        }

        // --- Effective URI (BYTERANGE entries may omit the URI) ---
        let effective_uri: Option<String> = if segment.uri.trim().is_empty() {
            if segment.byte_range.is_some() {
                ctx.last_non_empty_segment_uri.clone()
            } else {
                None
            }
        } else {
            if !is_prefetch {
                ctx.last_non_empty_segment_uri = Some(segment.uri.clone());
            }
            Some(segment.uri.clone())
        };
        let Some(effective_uri) = effective_uri.filter(|u| !u.trim().is_empty()) else {
            if deciding && !is_prefetch {
                warn!(msn, "skipping segment with empty URI");
                skip(&mut planned.skipped, msn);
            }
            continue;
        };

        // --- BYTERANGE offset resolution ---
        // The chain is keyed by MSN, so it advances deterministically through
        // every segment in the window — including already-decided ones below
        // the watermark — and a new tail segment infers from the true end of
        // its immediate predecessor, never a stale anchor. Re-emitting an
        // already-decided segment's descriptor is intentional: the store uses
        // it to refresh volatile fetch metadata (re-discovery is not a no-op).
        // Speculative prefetch entries never mutate `ctx.byterange_chain` or
        // record permanent skips.
        let mut byte_range_key: Option<ByteRangeKey> = None;
        match segment.byte_range.as_ref() {
            Some(range) => {
                let offset = match range.offset {
                    Some(offset) => Some(offset),
                    None => ctx
                        .byterange_chain
                        .as_ref()
                        .filter(|chain| chain.uri == effective_uri && chain.next_msn == msn)
                        .map(|chain| chain.next_offset),
                };
                match offset {
                    Some(offset) => {
                        byte_range_key = Some(ByteRangeKey {
                            length: range.length,
                            offset,
                        });
                        if !is_prefetch {
                            ctx.byterange_chain = Some(ByteChain {
                                uri: effective_uri.clone(),
                                next_offset: offset.saturating_add(range.length),
                                next_msn: msn.saturating_add(1),
                            });
                        }
                    }
                    None => {
                        // Uninferable here: no explicit offset and no anchor
                        // matching this MSN. Only break the chain when it is
                        // not a *future* anchor (next_msn > msn). When an
                        // overlapping window is re-scanned and an already-
                        // decided offset-less segment leads while its explicit
                        // predecessor has slid out, the carried anchor points at
                        // a later MSN and the genuinely-new segment there still
                        // depends on it — clobbering it would skip that segment
                        // permanently. A stale anchor (next_msn <= msn) is
                        // genuinely broken and is cleared.
                        if !is_prefetch {
                            let chain_is_future_anchor = ctx
                                .byterange_chain
                                .as_ref()
                                .is_some_and(|chain| chain.next_msn > msn);
                            if !chain_is_future_anchor {
                                ctx.byterange_chain = None;
                            }
                            // Record the skip only while deciding so refresh does
                            // not re-emit it.
                            if deciding {
                                warn!(
                                    msn,
                                    uri = %redact_url_for_log(&effective_uri),
                                    "skipping BYTERANGE segment with no explicit offset and no prior range to infer from"
                                );
                                skip(&mut planned.skipped, msn);
                            }
                        }
                        continue;
                    }
                }
            }
            None => {
                if !is_prefetch {
                    ctx.byterange_chain = None;
                }
            }
        }

        // --- Ad filtering (planner policy; the watcher only preprocesses) ---
        // Speculative prefetch entries are dropped silently when classified as
        // ads; emitting `planned.filtered` for a prefetch MSN would poison
        // `SequenceAssembler::DeadRanges` and drop the real live segment that
        // later commits at that MSN.
        if scanned.is_ad {
            if deciding && !is_prefetch {
                debug!(msn, uri = %redact_url_for_log(&segment.uri), "dropping ad segment");
                skip(&mut planned.filtered, msn);
            }
            continue;
        }

        // SOOP CDN playlists interleave placeholder segments whose URI contains
        // "preloading". They carry no broadcast content; skip download but keep
        // the playlist row so MSN = window_start + idx stays consistent.
        if ctx.soop && is_preloading_segment(segment) {
            if deciding && !is_prefetch {
                debug!(msn, uri = %redact_url_for_log(&segment.uri), "dropping SOOP preloading placeholder");
                skip(&mut planned.filtered, msn);
            }
            continue;
        }

        // --- Resolve, inherit query params, build identity ---
        let Some(absolute_uri) = resolve_uri(&base_url, &effective_uri) else {
            if deciding && !is_prefetch {
                warn!(msn, uri = %redact_url_for_log(&effective_uri), "skipping segment with unresolvable URI");
                skip(&mut planned.skipped, msn);
            }
            continue;
        };
        let final_uri = merge_params(&parent_params, &absolute_uri);
        let Ok(parsed_url) = Url::parse(&final_uri) else {
            // A malformed URL never produces a job (terminal by construction).
            if deciding && !is_prefetch {
                warn!(msn, uri = %redact_url_for_log(&final_uri), "skipping segment with malformed URL");
                skip(&mut planned.skipped, msn);
            }
            continue;
        };

        let source = if is_prefetch {
            SegmentSource::PlaylistPrefetch
        } else {
            SegmentSource::Playlist
        };

        let mut media_segment = segment.clone();
        media_segment.uri = final_uri;
        media_segment.key = resolved_key;
        media_segment.keys = resolved_drm_keys;
        media_segment.byte_range = byte_range_key.map(|br| hls::ByteRange {
            length: br.length,
            offset: Some(br.offset),
        });
        media_segment.discontinuity = scanned.discontinuity;

        trace!(msn, uri = %redact_url_for_log(&media_segment.uri), ?source, "planned segment");
        planned.descriptors.push(SegmentDescriptor {
            key: SegmentKey {
                kind: SegmentKind::Media,
                uri: ctx.policy.canonical_uri(&parsed_url),
                byte_range: byte_range_key,
                scope: finished.then(|| Arc::from(msn.to_string())),
            },
            msn,
            source,
            parsed_url: Arc::new(parsed_url),
            discontinuity: scanned.discontinuity,
            encryption,
            init_key: active_init_key,
            scramble_seed,
            meta: SegmentMeta::Hls(Arc::new(media_segment)),
        });
    }

    ctx.next_undecided_msn = Some(ctx.next_undecided_msn.unwrap_or(0).max(committed_end));
    planned
}

#[allow(clippy::too_many_arguments)]
fn build_init_descriptor(
    final_map_uri: &str,
    map_info: &hls::Map,
    msn: u64,
    discontinuity: bool,
    encryption: Option<EncryptionDescriptor>,
    resolved_key: Option<hls::Key>,
    resolved_keys: Vec<hls::Key>,
    policy: &SegmentIdentityPolicy,
) -> Option<SegmentDescriptor> {
    let parsed_url = Url::parse(final_map_uri).ok()?;
    // EXT-X-MAP BYTERANGE: a missing offset means "from the start of the
    // resource" (RFC 8216 §4.3.2.5), unlike media-segment BYTERANGE where it
    // means "continue the previous sub-range".
    let byte_range_key = map_info.byte_range.as_ref().map(|range| ByteRangeKey {
        length: range.length,
        offset: range.offset.unwrap_or(0),
    });
    let media_segment = hls::MediaSegment {
        uri: final_map_uri.to_string(),
        duration: 0.0,
        byte_range: byte_range_key.map(|br| hls::ByteRange {
            length: br.length,
            offset: Some(br.offset),
        }),
        discontinuity,
        key: resolved_key,
        keys: resolved_keys,
        map: None,
        ..Default::default()
    };
    Some(SegmentDescriptor {
        key: SegmentKey {
            kind: SegmentKind::Init,
            uri: policy.canonical_uri(&parsed_url),
            byte_range: byte_range_key,
            scope: None,
        },
        // For init, msn is the MSN of the first segment the map covers —
        // assembler ordering metadata, never identity.
        msn,
        source: SegmentSource::Playlist,
        parsed_url: Arc::new(parsed_url),
        discontinuity,
        encryption,
        init_key: None,
        scramble_seed: None,
        meta: SegmentMeta::Hls(Arc::new(media_segment)),
    })
}

fn init_map_encryption(encryption: Option<EncryptionDescriptor>) -> Option<EncryptionDescriptor> {
    encryption.and_then(|mut enc| {
        // CENC / SAMPLE-AES fMP4 initialization segments (`ftyp`+`moov`) are
        // unencrypted at the transport layer; only AES-128 encrypts the map.
        if enc.method == EncryptionMethod::SampleAesCenc {
            return None;
        }
        if enc.method == EncryptionMethod::Aes128Cbc
            && matches!(enc.iv, EffectiveIv::MediaSequenceDerived(_))
        {
            // AES-128 encrypted init maps require an explicit IV. Treat a
            // missing IV as terminal unsupported crypto instead of deriving a
            // media-sequence IV that cannot decrypt the init section.
            enc.method =
                EncryptionMethod::Unsupported(Arc::from("AES-128 EXT-X-MAP without explicit IV"));
        }
        Some(enc)
    })
}

/// Normalize `KEYFORMAT` for RFC 8216 §4.3.2.4 per-format key scoping.
fn normalized_keyformat(key: &hls::Key) -> String {
    key.keyformat
        .as_deref()
        .map(|kf| kf.trim().to_ascii_lowercase())
        .filter(|kf| !kf.is_empty())
        .unwrap_or_else(|| "identity".to_owned())
}

/// Update the active CENC DRM key list per RFC 8216 §4.3.2.4:
/// - `METHOD=NONE` clears all active DRM scopes.
/// - A CENC key replaces any prior entry sharing its normalized `KEYFORMAT`
///   without disturbing unrelated DRM systems.
/// - A non-CENC key removes any superseded DRM entry sharing its `KEYFORMAT`.
fn apply_drm_key_tag(active: &mut Vec<hls::Key>, key: &hls::Key) {
    if key.method == hls::KeyMethod::None {
        active.clear();
        return;
    }
    let fmt = normalized_keyformat(key);
    if key.method.is_sample_aes_cenc() {
        if let Some(slot) = active.iter_mut().find(|k| normalized_keyformat(k) == fmt) {
            *slot = key.clone();
        } else {
            active.push(key.clone());
        }
    } else {
        active.retain(|k| normalized_keyformat(k) != fmt);
    }
}

/// Normalize a playlist key tag into the typed encryption descriptor.
/// `KeyMethod::None` yields `None` (clear segment); anything the processor
/// cannot decrypt maps to `Unsupported`, which terminalizes the segment.
fn normalize_encryption(
    key: &hls::Key,
    msn: u64,
    base_url: &Option<Url>,
    parent_params: &[(String, String)],
    policy: &SegmentIdentityPolicy,
    drm_enabled: bool,
    has_init_map: bool,
) -> Option<EncryptionDescriptor> {
    let unsupported = |reason: String, fetch_url: Arc<Url>| EncryptionDescriptor {
        method: EncryptionMethod::Unsupported(Arc::from(reason)),
        key_identity_uri: Arc::from(""),
        key_fetch_url: fetch_url,
        iv: EffectiveIv::MediaSequenceDerived(msn),
        key_format: KeyFormat::Identity,
    };
    // A placeholder URL for unsupported descriptors that never fetch.
    let placeholder =
        || Arc::new(Url::parse("data:,unsupported").expect("static placeholder URL parses"));

    match &key.method {
        hls::KeyMethod::None => None,
        hls::KeyMethod::Aes128 => {
            let Some(uri) = key.uri.as_deref().filter(|u| !u.trim().is_empty()) else {
                return Some(unsupported(
                    "AES-128 key tag without URI".to_string(),
                    placeholder(),
                ));
            };
            let absolute = resolve_uri(base_url, uri).unwrap_or_else(|| uri.to_string());
            let merged = merge_params(parent_params, &absolute);
            let Ok(fetch_url) = Url::parse(&merged) else {
                return Some(unsupported(
                    format!("unparseable key URI {}", redact_url_str(&merged)),
                    placeholder(),
                ));
            };

            let iv = match key.iv.as_deref() {
                None => EffectiveIv::MediaSequenceDerived(msn),
                Some(iv_hex) => match parse_iv(iv_hex) {
                    Some(iv) => EffectiveIv::Explicit(iv),
                    None => {
                        return Some(unsupported(
                            format!("malformed AES-128 IV {iv_hex}"),
                            Arc::new(fetch_url),
                        ));
                    }
                },
            };

            let key_format = if key.is_identity_format() {
                KeyFormat::Identity
            } else {
                KeyFormat::Unsupported(Arc::from(key.keyformat.as_deref().unwrap_or_default()))
            };

            let fetch_url = Arc::new(fetch_url);
            Some(EncryptionDescriptor {
                method: EncryptionMethod::Aes128Cbc,
                key_identity_uri: policy.canonical_uri(&fetch_url),
                key_fetch_url: fetch_url,
                iv,
                key_format,
            })
        }
        hls::KeyMethod::SampleAes | hls::KeyMethod::SampleAesCtr => normalize_sample_aes_cenc(
            &key.method,
            msn,
            drm_enabled,
            has_init_map,
            &unsupported,
            &placeholder,
        ),
        hls::KeyMethod::Other(name) if key.method.is_sample_aes_cenc() => {
            normalize_sample_aes_cenc(
                &key.method,
                msn,
                drm_enabled,
                has_init_map,
                &unsupported,
                &placeholder,
            )
        }
        hls::KeyMethod::Other(name) => Some(unsupported(name.clone(), placeholder())),
    }
}

fn normalize_sample_aes_cenc(
    method: &hls::KeyMethod,
    msn: u64,
    drm_enabled: bool,
    has_init_map: bool,
    unsupported: &impl Fn(String, Arc<Url>) -> EncryptionDescriptor,
    placeholder: &impl Fn() -> Arc<Url>,
) -> Option<EncryptionDescriptor> {
    if !drm_enabled {
        return Some(unsupported(method.to_string(), placeholder()));
    }
    if !has_init_map {
        return Some(unsupported(
            format!("{method} on MPEG-TS (only fMP4 CENC is supported)"),
            placeholder(),
        ));
    }
    Some(EncryptionDescriptor {
        method: EncryptionMethod::SampleAesCenc,
        key_identity_uri: Arc::from(""),
        key_fetch_url: placeholder(),
        iv: EffectiveIv::MediaSequenceDerived(msn),
        key_format: KeyFormat::Identity,
    })
}

/// Parse an RFC 8216 §4.2 hexadecimal-sequence IV (`0x` or `0X` followed by
/// 1..=32 ASCII hex digits) into a big-endian 16-octet initialization vector.
/// A full 32-digit IV is accepted without the prefix too: it is unambiguous,
/// and rejecting it would fail every segment of such a playlist.
fn parse_iv(iv_hex: &str) -> Option<[u8; 16]> {
    let hex_digits = match iv_hex
        .strip_prefix("0x")
        .or_else(|| iv_hex.strip_prefix("0X"))
    {
        Some(digits) => digits,
        None if iv_hex.len() == 32 => iv_hex,
        None => return None,
    };
    if hex_digits.is_empty()
        || hex_digits.len() > 32
        || !hex_digits.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    u128::from_str_radix(hex_digits, 16)
        .ok()
        .map(u128::to_be_bytes)
}

fn resolve_uri(base_url: &Option<Url>, relative: &str) -> Option<String> {
    if relative.starts_with("http://") || relative.starts_with("https://") {
        return Some(relative.to_string());
    }
    base_url
        .as_ref()
        .and_then(|base| base.join(relative).ok())
        .map(|u| u.to_string())
}

/// Inherit query params from the media-playlist URL when the segment URL does
/// not already carry them.
fn merge_params(parent_params: &[(String, String)], uri: &str) -> String {
    if parent_params.is_empty() {
        return uri.to_string();
    }
    let Ok(mut url) = Url::parse(uri) else {
        return uri.to_string();
    };
    inherit_query_params(&mut url, parent_params);
    url.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hls::engine::identity::StripQueryIdentity;

    fn snapshot(generation: u64, input: &str) -> PlaylistSnapshot {
        snapshot_with_query(generation, input, None)
    }

    fn snapshot_with_query(
        generation: u64,
        input: &str,
        parent_query: Option<&str>,
    ) -> PlaylistSnapshot {
        let playlist = hls::parse_media_playlist(input.as_bytes()).expect("parses");
        PlaylistSnapshot {
            generation,
            playlist: Arc::new(playlist),
            base_url: Arc::from("https://example.com/path/"),
            parent_query: parent_query.map(Arc::from),
            terminal: None,
        }
    }

    fn ctx() -> PlannerContext {
        PlannerContext::new(SegmentIdentityPolicy::default(), false, false)
    }

    #[test]
    fn plans_media_segments_with_resolved_urls() {
        let snap = snapshot(
            0,
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:10\n#EXTINF:2.0,\nseg10.ts\n#EXTINF:2.0,\nseg11.ts\n",
        );
        let mut ctx = ctx();
        let planned = plan(&snap, &mut ctx);
        assert_eq!(planned.descriptors.len(), 2);
        assert_eq!(planned.descriptors[0].msn, 10);
        assert_eq!(
            planned.descriptors[0].parsed_url.as_str(),
            "https://example.com/path/seg10.ts"
        );
        assert!(planned.missing.is_empty());
        assert!(planned.skipped.is_empty());
    }

    #[test]
    fn a_finished_playlist_tells_repeated_segments_apart() {
        let body = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:0\n#EXTINF:2.0,\na.ts\n#EXTINF:2.0,\na.ts\n";
        let keys = |input: String| {
            let planned = plan(&snapshot(0, &input), &mut ctx());
            planned
                .descriptors
                .into_iter()
                .map(|d| d.key)
                .collect::<Vec<_>>()
        };

        let finished = keys(format!("{body}#EXT-X-ENDLIST\n"));
        assert_ne!(finished[0], finished[1]);

        // A live playlist is identified by URI alone.
        let live = keys(body.to_owned());
        assert_eq!(live[0], live[1]);
    }

    #[test]
    fn a_live_playlist_that_ends_keeps_the_identities_it_had() {
        let live = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:0\n#EXTINF:2.0,\na.ts\n";
        let mut c = ctx();
        let before = plan(&snapshot(0, live), &mut c).descriptors;
        let after = plan(&snapshot(1, &format!("{live}#EXT-X-ENDLIST\n")), &mut c).descriptors;
        assert_eq!(before[0].key, after[0].key);
    }

    #[test]
    fn detects_window_slide_as_missing_range() {
        let mut c = ctx();
        let snap1 = snapshot(
            0,
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:10\n#EXTINF:2.0,\nseg10.ts\n",
        );
        plan(&snap1, &mut c);
        // Coalesced refreshes: window jumped from 11 to 15.
        let snap2 = snapshot(
            3,
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:15\n#EXTINF:2.0,\nseg15.ts\n",
        );
        let planned = plan(&snap2, &mut c);
        assert_eq!(planned.missing, vec![(11, 14)]);
        assert_eq!(planned.descriptors.len(), 1);
        assert_eq!(planned.descriptors[0].msn, 15);
    }

    #[test]
    fn byterange_offsets_resolve_and_chain_within_snapshot() {
        let snap = snapshot(
            0,
            "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:1\n#EXTINF:2.0,\n#EXT-X-BYTERANGE:10@0\nfile.ts\n#EXTINF:2.0,\n#EXT-X-BYTERANGE:5\nfile.ts\n",
        );
        let mut c = ctx();
        let planned = plan(&snap, &mut c);
        assert_eq!(planned.descriptors.len(), 2);
        assert_eq!(
            planned.descriptors[0].key.byte_range,
            Some(ByteRangeKey {
                length: 10,
                offset: 0
            })
        );
        assert_eq!(
            planned.descriptors[1].key.byte_range,
            Some(ByteRangeKey {
                length: 5,
                offset: 10
            })
        );
        // Distinct ranges at one URI are distinct keys.
        assert_ne!(planned.descriptors[0].key, planned.descriptors[1].key);
    }

    #[test]
    fn byterange_chain_survives_refresh_boundary() {
        let mut c = ctx();
        let snap1 = snapshot(
            0,
            "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:1\n#EXTINF:2.0,\n#EXT-X-BYTERANGE:10@0\nfile.ts\n",
        );
        plan(&snap1, &mut c);
        // The next snapshot's first segment continues the chain with no
        // explicit offset.
        let snap2 = snapshot(
            1,
            "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:2\n#EXTINF:2.0,\n#EXT-X-BYTERANGE:5\nfile.ts\n",
        );
        let planned = plan(&snap2, &mut c);
        assert_eq!(planned.descriptors.len(), 1);
        assert_eq!(
            planned.descriptors[0].key.byte_range,
            Some(ByteRangeKey {
                length: 5,
                offset: 10
            })
        );
    }

    #[test]
    fn refresh_reemits_stable_keys_including_inferred_byterange() {
        let mut c = ctx();
        let body = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:1\n#EXTINF:2.0,\n#EXT-X-BYTERANGE:10@0\nfile.ts\n#EXTINF:2.0,\n#EXT-X-BYTERANGE:5\nfile.ts\n";
        let first = plan(&snapshot(0, body), &mut c);
        // Same window re-planned (refresh): BOTH segments re-emit with
        // identical keys. Re-emitting already-decided segments is required so
        // the store refreshes their fetch metadata; the MSN-keyed chain keeps
        // the inferred offset deterministic across the re-scan.
        let second = plan(&snapshot(1, body), &mut c);
        assert_eq!(second.descriptors.len(), 2);
        assert_eq!(second.descriptors[0].key, first.descriptors[0].key);
        assert_eq!(second.descriptors[1].key, first.descriptors[1].key);
        assert!(second.skipped.is_empty());
    }

    #[test]
    fn window_slide_preserves_byterange_anchor_for_new_leading_inferred_segment() {
        // Regression: when the window slides so an already-decided offset-less
        // segment leads (its explicit predecessor slid out), re-scanning it
        // must not clobber the carried anchor that the genuinely-new segment
        // after it depends on.
        let mut c = ctx();
        // gen0: msn1 explicit @0 (len 10), msn2 inferred (len 5 -> offset 10).
        plan(
            &snapshot(
                0,
                "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:1\n#EXTINF:2.0,\n#EXT-X-BYTERANGE:10@0\nfile.ts\n#EXTINF:2.0,\n#EXT-X-BYTERANGE:5\nfile.ts\n",
            ),
            &mut c,
        );
        // gen1: window slid to msn2-3; msn2 leads (offset-less, already
        // decided), msn3 is new (offset-less, must infer 15).
        let g1 = plan(
            &snapshot(
                1,
                "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:2\n#EXTINF:2.0,\n#EXT-X-BYTERANGE:5\nfile.ts\n#EXTINF:2.0,\n#EXT-X-BYTERANGE:7\nfile.ts\n",
            ),
            &mut c,
        );
        let tail = g1
            .descriptors
            .iter()
            .find(|d| d.msn == 3)
            .expect("new live-edge segment must be planned, not skipped");
        assert_eq!(
            tail.key.byte_range,
            Some(ByteRangeKey {
                length: 7,
                offset: 15,
            })
        );
        assert!(g1.skipped.is_empty(), "new segment must not be skipped");
    }

    #[test]
    fn new_tail_byterange_infers_from_true_predecessor_end_on_refresh() {
        // Regression guard: a window whose explicit @0 anchor stays in-window
        // while a new offset-less tail segment appears must infer from the
        // real end of the segment before it, not a stale anchor.
        let mut c = ctx();
        let body1 = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:1\n#EXTINF:2.0,\n#EXT-X-BYTERANGE:10@0\nfile.ts\n#EXTINF:2.0,\n#EXT-X-BYTERANGE:5\nfile.ts\n";
        plan(&snapshot(0, body1), &mut c);
        let body2 = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:1\n#EXTINF:2.0,\n#EXT-X-BYTERANGE:10@0\nfile.ts\n#EXTINF:2.0,\n#EXT-X-BYTERANGE:5\nfile.ts\n#EXTINF:2.0,\n#EXT-X-BYTERANGE:7\nfile.ts\n";
        let second = plan(&snapshot(1, body2), &mut c);
        let tail = second
            .descriptors
            .iter()
            .find(|d| d.msn == 3)
            .expect("new tail segment planned");
        assert_eq!(
            tail.key.byte_range,
            Some(ByteRangeKey {
                length: 7,
                offset: 15, // 0..10, 10..15, 15..22 — NOT the stale 10
            })
        );
    }

    #[test]
    fn uninferable_byterange_is_skipped_once() {
        let body = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:5\n#EXTINF:2.0,\n#EXT-X-BYTERANGE:5\nfile.ts\n";
        let mut c = ctx();
        let planned = plan(&snapshot(0, body), &mut c);
        assert!(planned.descriptors.is_empty());
        assert_eq!(planned.skipped, vec![(5, 5)]);
        // Refresh: decision is not re-emitted.
        let planned = plan(&snapshot(1, body), &mut c);
        assert!(planned.skipped.is_empty());
    }

    #[test]
    fn rotated_auth_param_resolves_to_same_key_under_policy() {
        let policy = SegmentIdentityPolicy::StripQuery(StripQueryIdentity::new(["token"]));
        let mut c = PlannerContext::new(policy, false, false);
        let body_v1 = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:1\n#EXTINF:2.0,\nseg1.ts?token=aaa\n";
        let body_v2 = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:1\n#EXTINF:2.0,\nseg1.ts?token=bbb\n";
        let first = plan(&snapshot(0, body_v1), &mut c);
        let second = plan(&snapshot(1, body_v2), &mut c);
        assert_eq!(first.descriptors[0].key, second.descriptors[0].key);
        // The fetch URL is volatile and reflects the latest token.
        assert_ne!(
            first.descriptors[0].parsed_url,
            second.descriptors[0].parsed_url
        );
    }

    #[test]
    fn inherits_parent_query_params() {
        let body = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:1\n#EXTINF:2.0,\nseg1.ts\n";
        let mut c = ctx();
        let planned = plan(&snapshot_with_query(0, body, Some("auth=tok1")), &mut c);
        assert_eq!(
            planned.descriptors[0].parsed_url.as_str(),
            "https://example.com/path/seg1.ts?auth=tok1"
        );
    }

    #[test]
    fn emits_init_descriptor_with_distinct_kind() {
        let body = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:7\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:2.0,\nseg7.m4s\n";
        let mut c = ctx();
        let planned = plan(&snapshot(0, body), &mut c);
        assert_eq!(planned.descriptors.len(), 2);
        let init = &planned.descriptors[0];
        assert_eq!(init.key.kind, SegmentKind::Init);
        assert_eq!(init.msn, 7, "init msn = first covered segment");
        let media = &planned.descriptors[1];
        assert_eq!(media.key.kind, SegmentKind::Media);
        // Same-MSN init and media never collide.
        assert_ne!(init.key, media.key);
    }

    #[test]
    fn playlist_level_map_rotation_reseeds_init_scope() {
        let mut c = ctx();
        let first = plan(
            &snapshot(
                0,
                "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-MAP:URI=\"init1.mp4\"\n#EXTINF:2.0,\nseg0.m4s\n",
            ),
            &mut c,
        );
        let second = plan(
            &snapshot(
                1,
                "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:1\n#EXT-X-MAP:URI=\"init2.mp4\"\n#EXTINF:2.0,\nseg1.m4s\n",
            ),
            &mut c,
        );

        let first_media = first
            .descriptors
            .iter()
            .find(|d| d.key.kind == SegmentKind::Media)
            .expect("first media planned");
        let second_media = second
            .descriptors
            .iter()
            .find(|d| d.key.kind == SegmentKind::Media)
            .expect("second media planned");
        assert_eq!(
            first_media.init_key.as_ref().map(|key| key.uri.as_ref()),
            Some("https://example.com/path/init1.mp4")
        );
        assert_eq!(
            second_media.init_key.as_ref().map(|key| key.uri.as_ref()),
            Some("https://example.com/path/init2.mp4")
        );
    }

    #[test]
    fn prefetch_title_sets_source_but_not_identity() {
        let body = format!(
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:1\n#EXTINF:2.002,{PREFETCH_SEGMENT_TITLE}\nhttps://example.com/path/pre.ts\n"
        );
        let mut c = ctx();
        let planned = plan(&snapshot(0, &body), &mut c);
        assert_eq!(planned.descriptors.len(), 1);
        assert_eq!(
            planned.descriptors[0].source,
            SegmentSource::PlaylistPrefetch
        );

        // The same URI later as a normal media segment: identical key.
        let body2 = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:1\n#EXTINF:2.0,\nhttps://example.com/path/pre.ts\n";
        let mut c2 = ctx();
        let planned2 = plan(&snapshot(0, body2), &mut c2);
        assert_eq!(planned2.descriptors[0].source, SegmentSource::Playlist);
        assert_eq!(planned.descriptors[0].key, planned2.descriptors[0].key);
    }

    #[test]
    fn aes128_key_normalizes_with_msn_derived_iv() {
        let body = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:42\n#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\"\n#EXTINF:2.0,\nseg42.ts\n";
        let mut c = ctx();
        let planned = plan(&snapshot(0, body), &mut c);
        let enc = planned.descriptors[0]
            .encryption
            .as_ref()
            .expect("encrypted");
        assert_eq!(enc.method, EncryptionMethod::Aes128Cbc);
        assert_eq!(enc.iv, EffectiveIv::MediaSequenceDerived(42));
        assert_eq!(
            enc.key_fetch_url.as_str(),
            "https://example.com/path/key.bin"
        );
        assert_eq!(enc.key_format, KeyFormat::Identity);
    }

    #[test]
    fn aes128_init_map_without_explicit_iv_is_unsupported() {
        let body = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:42\n#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\"\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:2.0,\nseg42.m4s\n";
        let mut c = ctx();
        let planned = plan(&snapshot(0, body), &mut c);
        let init = planned
            .descriptors
            .iter()
            .find(|d| d.key.kind == SegmentKind::Init)
            .expect("init descriptor planned");
        let init_enc = init.encryption.as_ref().expect("init marked encrypted");
        assert!(matches!(
            init_enc.method,
            EncryptionMethod::Unsupported(ref reason)
                if reason.as_ref() == "AES-128 EXT-X-MAP without explicit IV"
        ));

        let media = planned
            .descriptors
            .iter()
            .find(|d| d.key.kind == SegmentKind::Media)
            .expect("media descriptor planned");
        let media_enc = media.encryption.as_ref().expect("media marked encrypted");
        assert_eq!(media_enc.method, EncryptionMethod::Aes128Cbc);
        assert_eq!(media_enc.iv, EffectiveIv::MediaSequenceDerived(42));
    }

    #[test]
    fn method_none_clears_encryption_and_drm_sidecar_keys_preserve_identity_scope() {
        let body = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:10\n\
            #EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\"\n\
            #EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://fairplay\",KEYFORMAT=\"com.apple.streamingkeydelivery\"\n\
            #EXTINF:2.0,\nseg10.ts\n\
            #EXT-X-KEY:METHOD=AES-128,URI=\"skd://fairplay-2\",KEYFORMAT=\"com.apple.streamingkeydelivery\"\n\
            #EXTINF:2.0,\nseg11.ts\n\
            #EXT-X-KEY:METHOD=NONE\n\
            #EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://fairplay-direct\",KEYFORMAT=\"com.apple.streamingkeydelivery\"\n\
            #EXTINF:2.0,\nseg12.ts\n\
            #EXTINF:2.0,\nseg13.ts\n\
            #EXT-X-KEY:METHOD=NONE\n\
            #EXTINF:2.0,\nseg14.ts\n\
            #EXTINF:2.0,\nseg15.ts\n\
            #EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://fairplay-only\",KEYFORMAT=\"com.apple.streamingkeydelivery\"\n\
            #EXTINF:2.0,\nseg16.ts\n";
        let mut c = ctx();
        let planned = plan(&snapshot(0, body), &mut c);
        assert_eq!(planned.descriptors.len(), 7);
        for desc in &planned.descriptors[..2] {
            let enc = desc.encryption.as_ref().expect("identity key stays active");
            assert_eq!(enc.method, EncryptionMethod::Aes128Cbc);
            assert_eq!(enc.key_format, KeyFormat::Identity);
            assert_eq!(
                enc.key_fetch_url.as_str(),
                "https://example.com/path/key.bin"
            );
        }
        // Same-segment METHOD=NONE followed by DRM fails closed immediately and
        // stays unsupported on the following untagged segment.
        for desc in &planned.descriptors[2..4] {
            assert!(matches!(
                desc.encryption.as_ref().map(|e| &e.method),
                Some(EncryptionMethod::Unsupported(_))
            ));
        }
        // Standalone METHOD=NONE clears encryption for this and untagged
        // successors, after which a DRM-only key still fails closed.
        assert!(planned.descriptors[4].encryption.is_none());
        assert!(planned.descriptors[5].encryption.is_none());
        assert!(matches!(
            planned.descriptors[6]
                .encryption
                .as_ref()
                .map(|e| &e.method),
            Some(EncryptionMethod::Unsupported(_))
        ));
    }

    #[test]
    fn aes128_init_map_with_explicit_iv_stays_decryptable() {
        let body = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:42\n#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\",IV=0x0000000000000000000000000000002A\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:2.0,\nseg42.m4s\n";
        let mut c = ctx();
        let planned = plan(&snapshot(0, body), &mut c);
        let init = planned
            .descriptors
            .iter()
            .find(|d| d.key.kind == SegmentKind::Init)
            .expect("init descriptor planned");
        let enc = init.encryption.as_ref().expect("init marked encrypted");
        assert_eq!(enc.method, EncryptionMethod::Aes128Cbc);
        assert_eq!(enc.iv, EffectiveIv::Explicit(42u128.to_be_bytes()));
    }

    #[test]
    fn sample_aes_maps_to_unsupported() {
        let body = "#EXTM3U\n#EXT-X-VERSION:5\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:1\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"key.bin\"\n#EXTINF:2.0,\nseg1.ts\n";
        let mut c = ctx();
        let planned = plan(&snapshot(0, body), &mut c);
        let enc = planned.descriptors[0].encryption.as_ref().expect("marked");
        assert!(matches!(enc.method, EncryptionMethod::Unsupported(_)));
    }

    #[test]
    fn msn_reset_surfaces_as_pipeline_reset() {
        let mut c = ctx();
        plan(
            &snapshot(
                0,
                "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:1000\n#EXTINF:2.0,\nseg1000.ts\n",
            ),
            &mut c,
        );
        // A window regressing far below the watermark is a media-sequence
        // reset. Continuity cannot be preserved (re-based payloads would be
        // stale-rejected forever), so it is surfaced as a reset, not silently
        // re-planned.
        let planned = plan(
            &snapshot(
                1,
                "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:1\n#EXTINF:2.0,\nrestart1.ts\n",
            ),
            &mut c,
        );
        assert!(planned.reset, "reset must be flagged");
        assert!(planned.descriptors.is_empty());
        assert!(planned.missing.is_empty());
    }

    #[test]
    fn empty_or_short_stale_window_does_not_reset() {
        let mut c = ctx();
        // Watermark 106 (segments 100..=105).
        let mut live = String::from(
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:100\n",
        );
        for msn in 100..106 {
            live.push_str(&format!("#EXTINF:2.0,\ns{msn}.ts\n"));
        }
        plan(&snapshot(0, &live), &mut c);

        // A transiently empty playlist and a one-segment window served 7
        // segments stale are both lagging edges, not a restart.
        for (generation, body) in [
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:100\n",
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:98\n#EXTINF:2.0,\ns98.ts\n",
        ]
        .into_iter()
        .enumerate()
        {
            let planned = plan(&snapshot(generation as u64 + 1, body), &mut c);
            assert!(!planned.reset, "generation {generation} must not reset");
            assert!(planned.descriptors.is_empty());
            assert!(planned.missing.is_empty());
        }
    }

    #[test]
    fn small_window_regression_plans_nothing_and_does_not_reset() {
        let mut c = ctx();
        // Establish watermark at 13 (segments 10,11,12).
        plan(
            &snapshot(
                0,
                "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:10\n#EXTINF:2.0,\ns10.ts\n#EXTINF:2.0,\ns11.ts\n#EXTINF:2.0,\ns12.ts\n",
            ),
            &mut c,
        );
        // A stale edge serves an older window (8,9). Regression (13-10=3) is
        // within 4x the window length: plan nothing, do not reset, do not
        // emit a bogus missing range.
        let planned = plan(
            &snapshot(
                1,
                "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:8\n#EXTINF:2.0,\ns8.ts\n#EXTINF:2.0,\ns9.ts\n",
            ),
            &mut c,
        );
        assert!(!planned.reset);
        assert!(planned.descriptors.is_empty());
        assert!(planned.missing.is_empty());

        // A fresh window resuming at the live edge must NOT report the
        // already-planned MSNs as missing.
        let planned = plan(
            &snapshot(
                2,
                "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:13\n#EXTINF:2.0,\ns13.ts\n",
            ),
            &mut c,
        );
        assert_eq!(planned.descriptors.len(), 1);
        assert_eq!(planned.descriptors[0].msn, 13);
        assert!(
            planned.missing.is_empty(),
            "stale regression must not manufacture a missing range over decided MSNs"
        );
    }

    #[test]
    fn twitcasting_preroll_is_dropped_with_its_init_map() {
        // The first form names its segments, the second numbers them together
        // with the broadcast's and differs only in the init map.
        for (preroll_init, preroll_media) in [
            ("preroll-init.2.mp4", "preroll-media"),
            ("672.96/init.-1.mp4", "672.96/media"),
        ] {
            let mut c = ctx().with_twitcasting(true);
            let planned = plan(
                &snapshot(
                    0,
                    &format!(
                        "#EXTM3U\n#EXT-X-VERSION:6\n#EXT-X-TARGETDURATION:6\n\
                         #EXT-X-MAP:URI=\"{preroll_init}\"\n\
                         #EXTINF:2.0,\n{preroll_media}.0.mp4\n\
                         #EXTINF:2.0,\n{preroll_media}.1.mp4\n\
                         #EXT-X-DISCONTINUITY\n\
                         #EXT-X-MAP:URI=\"672.96/init.2.mp4\"\n\
                         #EXTINF:5.0,\n672.96/media.2.mp4\n"
                    ),
                ),
                &mut c,
            );

            assert_eq!(planned.filtered, vec![(0, 1)]);
            let urls: Vec<_> = planned
                .descriptors
                .iter()
                .map(|d| d.parsed_url.path())
                .collect();
            assert_eq!(
                urls,
                ["/path/672.96/init.2.mp4", "/path/672.96/media.2.mp4"]
            );
        }
    }

    #[test]
    fn twitch_prefetch_never_poisons_dead_ranges_or_watermark() {
        let mut c = PlannerContext::new(SegmentIdentityPolicy::default(), true, false);
        // Snapshot 0: committed MSN 10 (ad), followed by two speculative
        // prefetches after discontinuity (classified as ads by Twitch processor)
        // and one unparseable prefetch URI.
        let snap0 = snapshot(
            0,
            &format!(
                "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:10\n\
                 #EXTINF:2.0,Amazon ad\nad10.ts\n\
                 #EXT-X-DISCONTINUITY\n\
                 #EXTINF:2.002,{PREFETCH_SEGMENT_TITLE}\npre11.ts\n\
                 #EXTINF:2.002,{PREFETCH_SEGMENT_TITLE}\nhttp://[::1\n"
            ),
        );
        let outcome0 = SegmentPlanner::plan(&mut c, &snap0);
        // Only the committed ad at MSN 10 may enter `filtered`; speculative
        // prefetches at MSNs 11..=12 must NOT poison `filtered`, `skipped`, or
        // advance the watermark past MSN 11.
        assert_eq!(outcome0.filtered, vec![(10, 10)]);
        assert!(outcome0.skipped.is_empty());
        assert_eq!(outcome0.prune, Some(PruneWindow { start: 10, len: 1 }));

        // Snapshot 1: real content arrives at MSN 11 with no prefetches. It
        // must not be treated as a stale window and must plan MSN 11 cleanly.
        let snap1 = snapshot(
            1,
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:10\n\
             #EXTINF:2.0,Amazon ad\nad10.ts\n\
             #EXTINF:2.0,live\nseg11.ts\n",
        );
        let planned1 = plan(&snap1, &mut c);
        assert!(!planned1.reset);
        assert!(planned1.filtered.is_empty());
        assert!(planned1.skipped.is_empty());
        assert_eq!(planned1.descriptors.len(), 1);
        assert_eq!(planned1.descriptors[0].msn, 11);
        assert_eq!(planned1.descriptors[0].source, SegmentSource::Playlist);
    }

    #[test]
    fn parse_iv_accepts_short_rfc8216_hex_and_rejects_malformed_prefixes() {
        assert_eq!(parse_iv("0x1"), Some(1u128.to_be_bytes()));
        assert_eq!(parse_iv("0X2a"), Some(42u128.to_be_bytes()));
        assert_eq!(
            parse_iv("0x000000000000000000000000000000ff"),
            Some(255u128.to_be_bytes())
        );
        assert_eq!(
            parse_iv("00000000000000000000000000000001"),
            Some(1u128.to_be_bytes())
        );
        assert_eq!(parse_iv("1"), None);
        assert_eq!(parse_iv("0x0x0000000000000000000000000001"), None);
        assert_eq!(parse_iv("0x"), None);
        assert_eq!(parse_iv("0x000000000000000000000000000000001"), None);
    }

    #[test]
    fn unparseable_key_uri_redacts_query_secrets() {
        let snap = snapshot(
            0,
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n\
             #EXT-X-MEDIA-SEQUENCE:10\n\
             #EXT-X-KEY:METHOD=AES-128,URI=\"http://[::1?token=supersecret\"\n\
             #EXTINF:2.0,\nseg0.ts\n",
        );
        let mut c = ctx();
        let outcome = SegmentPlanner::plan(&mut c, &snap);
        assert_eq!(outcome.descriptors.len(), 1);
        let enc = outcome.descriptors[0]
            .encryption
            .as_ref()
            .expect("encryption present");
        match &enc.method {
            EncryptionMethod::Unsupported(reason) => {
                assert!(
                    !reason.contains("supersecret"),
                    "secret leaked in unsupported key reason: {reason}"
                );
            }
            other => panic!("expected Unsupported encryption, got {other:?}"),
        }
    }
}
