//! Media segment (`moof` + `mdat`) CENC inspection, sample decryption, and
//! clear-fragment rewriting (ISO/IEC 14496-12 §8.7.8–§8.7.9, §8.8.4–§8.8.8;
//! ISO/IEC 23001-7 §6–§10).

use bytes::Bytes;

use crate::box_utils::{BoxView, write_box, write_box_header};

use super::cipher::{
    CipherScratch, SampleCipher, Subsample, decrypt_sample_with_cipher, normalize_iv,
};
use super::init::{iter_boxes, map_merge_err};
use super::seig::{
    SampleGroupRun, SeigGroupDescriptions, is_seig_grouping, parse_sbgp_seig, parse_sgpd_seig,
};
use super::{
    CencError, ConstantIv, EncryptionParams, InitEncryptionInfo, KeyId, KeyLookup, MediaKeyInfo,
    ProtectionScheme, SampleEntryEncryption, TrackEncryptionInfo, parse_pssh_body,
};

/// PIFF Sample Encryption Box UUID (`a2394f52-5a9b-4f14-a244-6c427c648df4`).
const PIFF_SENC_UUID: [u8; 16] = [
    0xa2, 0x39, 0x4f, 0x52, 0x5a, 0x9b, 0x4f, 0x14, 0xa2, 0x44, 0x6c, 0x42, 0x7c, 0x64, 0x8d, 0xf4,
];

/// `tfhd` flags (ISO/IEC 14496-12 §8.8.7.1).
const TFHD_BASE_DATA_OFFSET: u32 = 0x00_0001;
const TFHD_SAMPLE_DESCRIPTION_INDEX: u32 = 0x00_0002;
const TFHD_DEFAULT_SAMPLE_DURATION: u32 = 0x00_0008;
const TFHD_DEFAULT_SAMPLE_SIZE: u32 = 0x00_0010;
const TFHD_DEFAULT_BASE_IS_MOOF: u32 = 0x02_0000;

/// `trun` flags (ISO/IEC 14496-12 §8.8.8.1).
const TRUN_DATA_OFFSET: u32 = 0x00_0001;
const TRUN_FIRST_SAMPLE_FLAGS: u32 = 0x00_0004;
const TRUN_SAMPLE_DURATION: u32 = 0x00_0100;
const TRUN_SAMPLE_SIZE: u32 = 0x00_0200;
const TRUN_SAMPLE_FLAGS: u32 = 0x00_0400;
const TRUN_SAMPLE_CTO: u32 = 0x00_0800;

/// A media segment whose top-level boxes and `moof` headers have been parsed
/// once, ready for key resolution followed by zero-reparse decryption.
///
/// Async callers can parse once with [`prepare_media_segment`] (or
/// [`PreparedMediaSegment::parse`]), skip key lookup and offloading when
/// [`Self::needs_decryption`] is `false`, or resolve keys for [`Self::key_info`]
/// and call [`Self::decrypt`] on a blocking worker without re-parsing `moof`.
pub struct PreparedMediaSegment {
    segment: Bytes,
    items: Vec<TopItem>,
    key_info: MediaKeyInfo,
    needs_decryption: bool,
}

impl PreparedMediaSegment {
    /// Parse a media segment's top-level boxes and `moof` headers once.
    ///
    /// Performs no AES work and does not copy `mdat`.
    pub fn parse(init: &InitEncryptionInfo, segment: Bytes) -> Result<Self, CencError> {
        let mut key_info = MediaKeyInfo::default();
        let mut needs_decryption = false;
        let top = iter_boxes(&segment, 0, segment.len(), b"file", true)?;
        let mut items = Vec::with_capacity(top.len());

        let mut idx = 0usize;
        while idx < top.len() {
            let item = &top[idx];
            match &item.fourcc {
                b"pssh" => {
                    key_info.pssh_boxes.push(parse_pssh_body(
                        &segment,
                        item.body_start,
                        item.body_end,
                    )?);
                    needs_decryption = true;
                    idx += 1;
                }
                b"sidx" | b"ssix" => {
                    // Stale once `moof` shrinks; clear segments bypass `items` and
                    // return `self.segment` untouched.
                    idx += 1;
                }
                b"moof" => {
                    let mut mdat_idx = None;
                    let mut between = Vec::new();
                    let mut skipped_pssh = Vec::new();
                    let mut scan = idx + 1;
                    while scan < top.len() {
                        match &top[scan].fourcc {
                            b"mdat" => {
                                mdat_idx = Some(scan);
                                break;
                            }
                            b"free" | b"skip" | b"prft" | b"emsg" | b"uuid" | b"udta" | b"meta" => {
                                between.push(top[scan]);
                                scan += 1;
                            }
                            b"pssh" => {
                                skipped_pssh.push(top[scan]);
                                scan += 1;
                            }
                            b"sidx" | b"ssix" => {
                                scan += 1;
                            }
                            _ => break,
                        }
                    }

                    let (between, mdat, next_idx) = match mdat_idx {
                        Some(m_idx) => {
                            for pssh in skipped_pssh {
                                key_info.pssh_boxes.push(parse_pssh_body(
                                    &segment,
                                    pssh.body_start,
                                    pssh.body_end,
                                )?);
                                needs_decryption = true;
                            }
                            (between, Some(top[m_idx]), m_idx + 1)
                        }
                        None => (Vec::new(), None, idx + 1),
                    };

                    let moof_children =
                        iter_boxes(&segment, item.body_start, item.body_end, b"moof", false)?;
                    let mut trafs = Vec::new();

                    for (child_idx, child) in moof_children.iter().enumerate() {
                        match &child.fourcc {
                            b"pssh" => {
                                key_info.pssh_boxes.push(parse_pssh_body(
                                    &segment,
                                    child.body_start,
                                    child.body_end,
                                )?);
                                needs_decryption = true;
                            }
                            b"traf" => {
                                let parsed = parse_traf(&segment, child)?;
                                if parsed
                                    .children
                                    .iter()
                                    .any(|tc| is_cenc_traf_box(&segment, tc))
                                {
                                    needs_decryption = true;
                                }
                                if let Some(track) = init.track(parsed.tfhd.track_id) {
                                    let sdi = parsed
                                        .tfhd
                                        .sample_description_index
                                        .unwrap_or(track.default_sample_description_index);
                                    if let Some(entry_enc) = track.sample_entry(sdi) {
                                        needs_decryption = true;
                                        if !key_info.schemes.contains(&entry_enc.scheme) {
                                            key_info.schemes.push(entry_enc.scheme);
                                        }
                                        collect_traf_required_kids(
                                            track,
                                            entry_enc,
                                            &parsed,
                                            &mut key_info.required_kids,
                                        )?;
                                    }
                                }
                                trafs.push((child_idx, parsed));
                            }
                            _ => {}
                        }
                    }

                    items.push(TopItem::Fragment(PreparedFragment {
                        moof: *item,
                        moof_children,
                        trafs,
                        between,
                        mdat,
                    }));
                    idx = next_idx;
                }
                _ => {
                    items.push(TopItem::Copy(*item));
                    idx += 1;
                }
            }
        }

        Ok(Self {
            segment,
            items,
            key_info,
            needs_decryption,
        })
    }

    /// Key IDs, `pssh` boxes, and protection schemes discovered in `moof`.
    pub fn key_info(&self) -> &MediaKeyInfo {
        &self.key_info
    }

    /// `true` if this segment contains encrypted samples or CENC boxes (`pssh`,
    /// `senc`, PIFF, `saiz`/`saio`, `seig`) that require rewriting or decryption.
    pub fn needs_decryption(&self) -> bool {
        self.needs_decryption
    }

    /// Unwrap the original segment bytes with zero copying.
    pub fn into_bytes(self) -> Bytes {
        self.segment
    }

    /// Decrypt and rewrite the segment into a clear fMP4 media segment.
    ///
    /// If [`Self::needs_decryption`] is `false`, returns the original bytes
    /// with zero copying.
    pub fn decrypt(
        self,
        init: &InitEncryptionInfo,
        keys: &(impl KeyLookup + ?Sized),
    ) -> Result<Bytes, CencError> {
        if !self.needs_decryption {
            return Ok(self.segment);
        }

        let mut out = Vec::with_capacity(self.segment.len());
        let mut scratch = CipherScratch::default();

        for item in self.items {
            match item {
                TopItem::Copy(view) => {
                    out.extend_from_slice(&self.segment[view.start..view.end]);
                }
                TopItem::Fragment(frag) => {
                    decrypt_fragment_pair(init, &self.segment, frag, keys, &mut scratch, &mut out)?;
                }
            }
        }

        Ok(Bytes::from(out))
    }
}

/// Parse a media segment once for two-phase key resolution and decryption.
///
/// Alias for [`PreparedMediaSegment::parse`].
pub fn prepare_media_segment(
    init: &InitEncryptionInfo,
    segment: Bytes,
) -> Result<PreparedMediaSegment, CencError> {
    PreparedMediaSegment::parse(init, segment)
}

/// Inspect a media segment's `moof` headers to find the exact Key IDs,
/// `pssh` boxes, and protection schemes needed to decrypt it.
///
/// Performs no AES work and does not copy `mdat`.
pub fn inspect_media_segment(
    init: &InitEncryptionInfo,
    segment: &Bytes,
) -> Result<MediaKeyInfo, CencError> {
    Ok(PreparedMediaSegment::parse(init, segment.clone())?.key_info)
}

/// Decrypt a CENC-protected fMP4 media segment into a clear fMP4 media segment.
///
/// If `init` has no encrypted tracks and the segment contains no CENC boxes
/// (`pssh`, `senc`, PIFF, `seig`), returns `segment.clone()` zero-copy.
pub fn decrypt_media_segment(
    init: &InitEncryptionInfo,
    segment: &Bytes,
    keys: &(impl KeyLookup + ?Sized),
) -> Result<Bytes, CencError> {
    PreparedMediaSegment::parse(init, segment.clone())?.decrypt(init, keys)
}

enum TopItem {
    Copy(BoxView),
    Fragment(PreparedFragment),
}

struct PreparedFragment {
    moof: BoxView,
    moof_children: Vec<BoxView>,
    trafs: Vec<(usize, ParsedTraf)>,
    between: Vec<BoxView>,
    mdat: Option<BoxView>,
}

/// Rewriting and decryption plan for one `traf` inside a `moof` + `mdat` pair.
struct TrafPlan {
    child_index: usize,
    parsed: ParsedTraf,
    traf_base: u64,
    /// For each `trun` (in `parsed.truns` order): byte offset of its first
    /// sample from `mdat.body_start`, if it had any samples or explicit offset.
    run_mdat_offsets: Vec<Option<u64>>,
    /// Whether this traf originally had an explicit `tfhd.base_data_offset`
    /// pointing into `mdat` (used when the first trun omits `data_offset`).
    base_in_mdat_offset: Option<u64>,
    /// Sample byte ranges relative to `mdat.body_start` (populated only when
    /// the traf targets an encrypted sample entry).
    sample_ranges: Vec<(usize, usize)>,
}

/// Byte positions inside the serialized `moof` that must be patched once the
/// shrunken `moof` length and new `mdat` start offset are known.
struct MoofPatchPlan {
    new_moof_start: usize,
    tfhd_bdo_patches: Vec<(usize, Option<u64>)>,
    /// `(traf_plan_index, patch_pos_in_out, mdat_rel_offset)`.
    trun_offset_patches: Vec<(usize, usize, u64)>,
}

fn decrypt_fragment_pair(
    init: &InitEncryptionInfo,
    segment: &Bytes,
    frag: PreparedFragment,
    keys: &(impl KeyLookup + ?Sized),
    scratch: &mut CipherScratch,
    out: &mut Vec<u8>,
) -> Result<(), CencError> {
    let traf_plans = plan_moof_trafs(init, &frag.moof, frag.trafs, frag.mdat.as_ref())?;

    let patch_plan = write_clear_moof(segment, &frag.moof_children, &traf_plans, out)?;

    for b in &frag.between {
        out.extend_from_slice(&segment[b.start..b.end]);
    }

    let mdat_body_len = frag.mdat.map_or(0, |m| m.body_end - m.body_start);
    let new_mdat_header_len = if frag.mdat.is_some() {
        if u32::try_from((mdat_body_len as u64) + 8).is_ok() {
            8
        } else {
            16
        }
    } else {
        0
    };
    let new_mdat_body_start = out.len() + new_mdat_header_len;

    patch_moof_offsets(init, &traf_plans, &patch_plan, new_mdat_body_start, out)?;

    if let Some(mdat) = frag.mdat {
        write_box_header(out, b"mdat", mdat_body_len as u64);
        let out_mdat_start = out.len();
        out.extend_from_slice(&segment[mdat.body_start..mdat.body_end]);
        let mdat_slice = &mut out[out_mdat_start..];
        decrypt_planned_trafs(init, segment, &traf_plans, keys, scratch, mdat_slice)?;
    } else {
        decrypt_planned_trafs(init, segment, &traf_plans, keys, scratch, &mut [])?;
    }

    Ok(())
}

/// Resolve each `traf`'s base offset, `trun` mdat-relative offsets, and
/// sample byte ranges without copying `mdat`.
fn plan_moof_trafs(
    init: &InitEncryptionInfo,
    moof: &BoxView,
    trafs: Vec<(usize, ParsedTraf)>,
    mdat: Option<&BoxView>,
) -> Result<Vec<TrafPlan>, CencError> {
    let mdat_body_len = mdat.map_or(0, |m| m.body_end - m.body_start);
    let mut traf_plans = Vec::with_capacity(trafs.len());
    let mut prev_traf_end: u64 = moof.start as u64;

    for (traf_ordinal, (child_index, parsed)) in trafs.into_iter().enumerate() {
        let track = init.track(parsed.tfhd.track_id);
        let default_size = parsed
            .tfhd
            .default_sample_size
            .unwrap_or_else(|| track.map_or(0, |t| t.default_sample_size));

        let is_encrypted_traf = track.is_some_and(|t| {
            let sdi = parsed
                .tfhd
                .sample_description_index
                .unwrap_or(t.default_sample_description_index);
            t.sample_entry(sdi).is_some()
        });

        // Resolve base offset of this traf per ISO/IEC 14496-12 §8.8.7.1.
        let traf_base: u64 = if let Some(bdo) = parsed.tfhd.base_data_offset {
            bdo
        } else if parsed.tfhd.default_base_is_moof || traf_ordinal == 0 {
            moof.start as u64
        } else {
            prev_traf_end
        };

        let base_in_mdat_offset = parsed
            .tfhd
            .base_data_offset
            .and_then(|bdo| mdat.and_then(|m| bdo.checked_sub(m.body_start as u64)));

        let mut cursor = traf_base;
        let mut sample_ranges = if is_encrypted_traf {
            Vec::with_capacity(parsed.total_samples()?)
        } else {
            Vec::new()
        };
        let mut run_mdat_offsets = Vec::with_capacity(parsed.truns.len());

        for trun in &parsed.truns {
            let run_start = match trun.data_offset {
                Some(off) => traf_base
                    .checked_add_signed(i64::from(off))
                    .ok_or_else(|| CencError::malformed(b"trun", "data_offset overflows"))?,
                None => cursor,
            };
            let run_total = trun.total_bytes(default_size)?;
            let run_end = run_start
                .checked_add(run_total)
                .ok_or_else(|| CencError::malformed(b"trun", "sample end overflows"))?;

            if run_total > 0 {
                let Some(m) = mdat else {
                    return Err(CencError::malformed(
                        b"trun",
                        "sample data lies outside mdat",
                    ));
                };
                if run_start < m.body_start as u64 || run_end > m.body_end as u64 {
                    return Err(CencError::malformed(
                        b"trun",
                        "sample data lies outside mdat",
                    ));
                }
                let mdat_rel = run_start - m.body_start as u64;
                run_mdat_offsets.push(Some(mdat_rel));

                if is_encrypted_traf {
                    let mut pos = usize::try_from(mdat_rel)
                        .map_err(|_| CencError::Overflow("sample offset"))?;
                    for sz_u32 in trun.iter_sample_sizes(default_size) {
                        let sz = usize::try_from(sz_u32)
                            .map_err(|_| CencError::Overflow("sample size"))?;
                        let end = pos
                            .checked_add(sz)
                            .filter(|&e| e <= mdat_body_len)
                            .ok_or_else(|| CencError::malformed(b"trun", "sample exceeds mdat"))?;
                        sample_ranges.push((pos, end));
                        pos = end;
                    }
                }
            } else if let Some(m) = mdat
                && trun.data_offset.is_some()
                && run_start >= m.body_start as u64
                && run_start <= m.body_end as u64
            {
                run_mdat_offsets.push(Some(run_start - m.body_start as u64));
            } else {
                run_mdat_offsets.push(None);
            }
            cursor = run_end;
        }
        prev_traf_end = cursor;

        traf_plans.push(TrafPlan {
            child_index,
            parsed,
            traf_base,
            run_mdat_offsets,
            base_in_mdat_offset,
            sample_ranges,
        });
    }

    Ok(traf_plans)
}

fn decrypt_planned_trafs(
    init: &InitEncryptionInfo,
    segment: &Bytes,
    traf_plans: &[TrafPlan],
    keys: &(impl KeyLookup + ?Sized),
    scratch: &mut CipherScratch,
    mdat_slice: &mut [u8],
) -> Result<(), CencError> {
    for plan in traf_plans {
        let Some(track) = init.track(plan.parsed.tfhd.track_id) else {
            continue;
        };
        let sdi = plan
            .parsed
            .tfhd
            .sample_description_index
            .unwrap_or(track.default_sample_description_index);
        if let Some(entry_enc) = track.sample_entry(sdi) {
            decrypt_traf_samples(
                segment,
                track,
                entry_enc,
                &plan.parsed,
                plan.traf_base,
                &plan.sample_ranges,
                keys,
                scratch,
                mdat_slice,
            )?;
        }
    }
    Ok(())
}

/// Serialize `moof` without `pssh`, `senc`, PIFF `uuid`, CENC `saiz`/`saio`, or
/// `seig` `sgpd`/`sbgp`, recording positions of `base_data_offset` and `data_offset`.
fn write_clear_moof(
    segment: &Bytes,
    moof_children: &[BoxView],
    traf_plans: &[TrafPlan],
    out: &mut Vec<u8>,
) -> Result<MoofPatchPlan, CencError> {
    let new_moof_start = out.len();
    let mut tfhd_bdo_patches = Vec::new();
    let mut trun_offset_patches = Vec::new();

    write_box(out, b"moof", |out| {
        let mut next_plan_idx = 0usize;
        for (child_idx, child) in moof_children.iter().enumerate() {
            if child.fourcc == *b"pssh" {
                continue;
            }
            if let Some(plan) = traf_plans.get(next_plan_idx)
                && plan.child_index == child_idx
            {
                let rw_idx = next_plan_idx;
                next_plan_idx += 1;
                write_box(out, b"traf", |out| {
                    let mut trun_idx = 0usize;
                    for tc in &plan.parsed.children {
                        if is_cenc_traf_box(segment, tc) {
                            continue;
                        }
                        let box_start = out.len();
                        out.extend_from_slice(&segment[tc.start..tc.end]);
                        if tc.fourcc == *b"tfhd"
                            && let Some(rel_bdo) = plan.parsed.tfhd.base_data_offset_rel
                        {
                            tfhd_bdo_patches.push((box_start + rel_bdo, plan.base_in_mdat_offset));
                        } else if tc.fourcc == *b"trun" {
                            if let Some(rel_off) = plan.parsed.truns[trun_idx].data_offset_rel
                                && let Some(mdat_rel) = plan.run_mdat_offsets[trun_idx]
                            {
                                trun_offset_patches.push((rw_idx, box_start + rel_off, mdat_rel));
                            }
                            trun_idx += 1;
                        }
                    }
                    Ok(())
                })?;
            } else {
                out.extend_from_slice(&segment[child.start..child.end]);
            }
        }
        Ok(())
    })
    .map_err(map_merge_err)?;

    Ok(MoofPatchPlan {
        new_moof_start,
        tfhd_bdo_patches,
        trun_offset_patches,
    })
}

/// Patch `tfhd.base_data_offset` and `trun.data_offset` fields inside `out` to
/// point at the decrypted samples starting at `new_mdat_body_start`.
fn patch_moof_offsets(
    init: &InitEncryptionInfo,
    traf_plans: &[TrafPlan],
    plan: &MoofPatchPlan,
    new_mdat_body_start: usize,
    out: &mut [u8],
) -> Result<(), CencError> {
    let mut new_traf_bases = vec![plan.new_moof_start as u64; traf_plans.len()];
    for (rw_idx, rw) in traf_plans.iter().enumerate() {
        if let Some(mdat_rel) = rw.base_in_mdat_offset {
            new_traf_bases[rw_idx] = (new_mdat_body_start as u64) + mdat_rel;
        } else if rw.parsed.tfhd.base_data_offset.is_some()
            || rw.parsed.tfhd.default_base_is_moof
            || rw_idx == 0
        {
            new_traf_bases[rw_idx] = plan.new_moof_start as u64;
        } else {
            // Legacy multi-traf without `default_base_is_moof`: base is end of previous traf in mdat.
            let prev = &traf_plans[rw_idx - 1];
            let prev_end_in_mdat = prev
                .run_mdat_offsets
                .iter()
                .zip(&prev.parsed.truns)
                .rev()
                .find_map(|(off, trun)| {
                    let start = (*off)?;
                    let prev_track = init.track(prev.parsed.tfhd.track_id);
                    let dsz = prev
                        .parsed
                        .tfhd
                        .default_sample_size
                        .unwrap_or_else(|| prev_track.map_or(0, |t| t.default_sample_size));
                    let len = trun.total_bytes(dsz).ok()?;
                    Some(start + len)
                })
                .unwrap_or(0);
            new_traf_bases[rw_idx] = (new_mdat_body_start as u64) + prev_end_in_mdat;
        }
    }

    for &(patch_pos, base_in_mdat) in &plan.tfhd_bdo_patches {
        let new_bdo = match base_in_mdat {
            Some(mdat_rel) => (new_mdat_body_start as u64) + mdat_rel,
            None => plan.new_moof_start as u64,
        };
        out[patch_pos..patch_pos + 8].copy_from_slice(&new_bdo.to_be_bytes());
    }

    for &(rw_idx, patch_pos, mdat_rel) in &plan.trun_offset_patches {
        let target = i128::from(new_mdat_body_start as u64) + i128::from(mdat_rel);
        let base = i128::from(new_traf_bases[rw_idx]);
        let new_offset =
            i32::try_from(target - base).map_err(|_| CencError::Overflow("trun data_offset"))?;
        out[patch_pos..patch_pos + 4].copy_from_slice(&new_offset.to_be_bytes());
    }

    Ok(())
}

/// Effective [`EncryptionParams`] across all samples in a `traf`.
enum SampleParams {
    Uniform(EncryptionParams),
    PerSample(Vec<EncryptionParams>),
}

impl SampleParams {
    #[inline]
    fn get(&self, idx: usize) -> EncryptionParams {
        match self {
            Self::Uniform(params) => *params,
            Self::PerSample(list) => list[idx],
        }
    }

    fn any_needs_per_sample_iv(&self) -> bool {
        match self {
            Self::Uniform(p) => p.is_protected && p.per_sample_iv_size > 0,
            Self::PerSample(list) => list
                .iter()
                .any(|p| p.is_protected && p.per_sample_iv_size > 0),
        }
    }
}

fn resolve_cached_cipher<'a>(
    slot: &'a mut Option<(KeyId, SampleCipher)>,
    scheme: ProtectionScheme,
    kid: KeyId,
    keys: &(impl KeyLookup + ?Sized),
) -> Result<&'a SampleCipher, CencError> {
    if let Some((cached_kid, _)) = slot.as_ref()
        && *cached_kid != kid
    {
        *slot = None;
    }
    let (_, cipher) = match slot {
        Some(entry) => entry,
        None => {
            let key = keys.key_for(&kid).ok_or(CencError::MissingKey { kid })?;
            slot.insert((kid, SampleCipher::new(scheme, &key)))
        }
    };
    Ok(cipher)
}

#[allow(clippy::too_many_arguments)]
fn decrypt_traf_samples(
    segment: &Bytes,
    track: &TrackEncryptionInfo,
    entry_enc: &SampleEntryEncryption,
    parsed: &ParsedTraf,
    traf_base: u64,
    sample_ranges: &[(usize, usize)],
    keys: &(impl KeyLookup + ?Sized),
    scratch: &mut CipherScratch,
    mdat_buf: &mut [u8],
) -> Result<(), CencError> {
    let sample_count = sample_ranges.len();
    if sample_count == 0 {
        return Ok(());
    }

    let piff_override = parsed.senc.as_ref().and_then(|s| s.piff_override.as_ref());
    let (sample_params, any_protected) = resolve_all_sample_params(
        sample_count,
        track,
        entry_enc,
        &parsed.frag_seig,
        &parsed.frag_sbgp,
        piff_override,
    )?;
    if !any_protected {
        return Ok(());
    }

    let aux_table =
        parse_sample_aux_entries(segment, parsed, traf_base, &sample_params, sample_count)?;

    let mut cached_cipher: Option<(KeyId, SampleCipher)> = None;

    for (i, &(start, end)) in sample_ranges.iter().enumerate() {
        let params = sample_params.get(i);
        if !params.is_protected {
            continue;
        }
        let cipher = resolve_cached_cipher(&mut cached_cipher, entry_enc.scheme, params.kid, keys)?;

        let (aux_iv, aux_subs) = aux_table.entry(i);
        let iv = if params.per_sample_iv_size > 0 {
            aux_iv.ok_or_else(|| CencError::malformed(b"senc", "missing per-sample IV"))?
        } else {
            params
                .constant_iv
                .map(ConstantIv::to_block)
                .ok_or_else(|| CencError::malformed(b"tenc", "missing constant_IV"))?
        };

        let sample = &mut mdat_buf[start..end];
        if let Some(subs) = aux_subs {
            let total: usize = subs
                .iter()
                .try_fold(0usize, |acc, s| {
                    acc.checked_add(s.clear)?.checked_add(s.protected)
                })
                .ok_or_else(|| CencError::malformed(b"senc", "subsample sizes overflow"))?;
            if total != sample.len() {
                return Err(CencError::malformed(
                    b"senc",
                    "subsample byte total does not match sample size",
                ));
            }
            decrypt_sample_with_cipher(
                entry_enc.scheme,
                cipher,
                iv,
                params.crypt_byte_block,
                params.skip_byte_block,
                Some(subs),
                sample,
                scratch,
            );
        } else {
            decrypt_sample_with_cipher(
                entry_enc.scheme,
                cipher,
                iv,
                params.crypt_byte_block,
                params.skip_byte_block,
                None,
                sample,
                scratch,
            );
        }
    }

    Ok(())
}

#[derive(Clone, Copy, Default)]
struct SampleAuxEntry {
    iv: Option<[u8; 16]>,
    subsamples: Option<(usize, usize)>,
}

/// Flat per-`traf` auxiliary encryption storage avoiding per-sample heap
/// allocations for IVs and subsample lists.
enum SampleAuxTable {
    Empty,
    Entries {
        entries: Vec<SampleAuxEntry>,
        subsamples: Vec<Subsample>,
    },
}

impl SampleAuxTable {
    #[inline]
    fn entry(&self, idx: usize) -> (Option<[u8; 16]>, Option<&[Subsample]>) {
        match self {
            Self::Empty => (None, None),
            Self::Entries {
                entries,
                subsamples,
            } => {
                let e = entries[idx];
                (e.iv, e.subsamples.map(|(s, end)| &subsamples[s..end]))
            }
        }
    }
}

fn parse_sample_aux_entries(
    segment: &Bytes,
    parsed: &ParsedTraf,
    traf_base: u64,
    params: &SampleParams,
    sample_count: usize,
) -> Result<SampleAuxTable, CencError> {
    // Source 1: `senc` or PIFF sample-encryption `uuid` box.
    if let Some(senc) = &parsed.senc {
        let data = &segment[senc.entries_start..senc.entries_end];
        let saiz_sizes = parsed
            .cenc_saiz
            .as_ref()
            .filter(|s| s.len() == sample_count);
        if senc.sample_count as usize != sample_count {
            return Err(CencError::malformed(
                b"senc",
                "senc sample_count does not match traf sample count",
            ));
        }
        let mut entries = Vec::with_capacity(sample_count);
        let mut subsamples = if senc.use_subsamples {
            Vec::with_capacity(sample_count)
        } else {
            Vec::new()
        };
        let mut pos = 0usize;
        for i in 0..sample_count {
            let p = params.get(i);
            if let Some(saiz) = saiz_sizes {
                let len = usize::from(saiz.size_at(i));
                let end = pos
                    .checked_add(len)
                    .filter(|&e| e <= data.len())
                    .ok_or_else(|| CencError::malformed(b"senc", "entry exceeds senc box"))?;
                entries.push(parse_one_aux_slice(&data[pos..end], &p, &mut subsamples)?);
                pos = end;
            } else {
                let (entry, next_pos) =
                    parse_one_aux_streaming(data, pos, &p, senc.use_subsamples, &mut subsamples)?;
                entries.push(entry);
                pos = next_pos;
            }
        }
        if pos != data.len() {
            return Err(CencError::malformed(
                b"senc",
                "unexpected trailing bytes in senc",
            ));
        }
        return Ok(SampleAuxTable::Entries {
            entries,
            subsamples,
        });
    }

    // Source 2: CENC `saiz` + `saio` without `senc` (aux data stored in `mdat` or another box).
    if let (Some(saiz), Some(saio)) = (&parsed.cenc_saiz, &parsed.cenc_saio) {
        if saiz.len() != sample_count {
            return Err(CencError::malformed(
                b"saiz",
                "saiz sample_count does not match traf sample count",
            ));
        }
        let mut entries = Vec::with_capacity(sample_count);
        let mut subsamples = Vec::new();
        if saio.offsets.len() == 1 {
            let base_off = traf_base
                .checked_add(saio.offsets[0])
                .and_then(|v| usize::try_from(v).ok())
                .ok_or_else(|| CencError::malformed(b"saio", "offset overflows"))?;
            let mut pos = base_off;
            for i in 0..sample_count {
                let p = params.get(i);
                let len = usize::from(saiz.size_at(i));
                let end = pos
                    .checked_add(len)
                    .filter(|&e| e <= segment.len())
                    .ok_or_else(|| CencError::malformed(b"saio", "aux data exceeds segment"))?;
                entries.push(parse_one_aux_slice(
                    &segment[pos..end],
                    &p,
                    &mut subsamples,
                )?);
                pos = end;
            }
            return Ok(SampleAuxTable::Entries {
                entries,
                subsamples,
            });
        } else if saio.offsets.len() == parsed.truns.len() {
            let mut sample_idx = 0usize;
            for (trun, &offset) in parsed.truns.iter().zip(&saio.offsets) {
                let mut pos = traf_base
                    .checked_add(offset)
                    .and_then(|v| usize::try_from(v).ok())
                    .ok_or_else(|| CencError::malformed(b"saio", "offset overflows"))?;
                for _ in 0..trun.sample_count() {
                    let p = params.get(sample_idx);
                    let len = usize::from(saiz.size_at(sample_idx));
                    let end = pos
                        .checked_add(len)
                        .filter(|&e| e <= segment.len())
                        .ok_or_else(|| CencError::malformed(b"saio", "aux data exceeds segment"))?;
                    entries.push(parse_one_aux_slice(
                        &segment[pos..end],
                        &p,
                        &mut subsamples,
                    )?);
                    pos = end;
                    sample_idx += 1;
                }
            }
            return Ok(SampleAuxTable::Entries {
                entries,
                subsamples,
            });
        } else {
            return Err(CencError::malformed(
                b"saio",
                "saio entry_count must be 1 or match trun count",
            ));
        }
    }

    // Source 3: Constant-IV full-sample encryption (`cbcs` audio, §10.4.2) — no `senc`/`saiz` needed.
    if params.any_needs_per_sample_iv() {
        return Err(CencError::malformed(
            b"traf",
            "protected samples require per-sample IVs but senc and saiz/saio are absent",
        ));
    }
    Ok(SampleAuxTable::Empty)
}

/// Parse one sample's auxiliary encryption slice whose exact length was given by `saiz`.
fn parse_one_aux_slice(
    slice: &[u8],
    params: &EncryptionParams,
    subsamples_buf: &mut Vec<Subsample>,
) -> Result<SampleAuxEntry, CencError> {
    if slice.is_empty() || !params.is_protected {
        // Clear sample (including zero-filled IV placeholder in some packagers): ignore.
        return Ok(SampleAuxEntry::default());
    }
    let iv_size = usize::from(params.per_sample_iv_size);
    if slice.len() < iv_size {
        return Err(CencError::malformed(
            b"senc",
            "sample auxiliary info shorter than Per_Sample_IV_Size",
        ));
    }
    let iv = if iv_size > 0 {
        Some(
            normalize_iv(&slice[..iv_size])
                .ok_or_else(|| CencError::malformed(b"senc", "IV must be 8 or 16 bytes"))?,
        )
    } else {
        None
    };
    let rest = &slice[iv_size..];
    if rest.is_empty() {
        return Ok(SampleAuxEntry {
            iv,
            subsamples: None,
        });
    }
    if rest.len() < 2 {
        return Err(CencError::malformed(b"senc", "subsample_count truncated"));
    }
    let count = usize::from(u16::from_be_bytes([rest[0], rest[1]]));
    let expected = 2 + count * 6;
    if rest.len() != expected {
        return Err(CencError::malformed(
            b"senc",
            "subsample table length mismatches aux info size",
        ));
    }
    let sub_range = parse_subsamples_into(&rest[2..], count, subsamples_buf)?;
    Ok(SampleAuxEntry {
        iv,
        subsamples: Some(sub_range),
    })
}

/// Parse one sample's auxiliary encryption entry sequentially from `senc` when `saiz` is absent.
fn parse_one_aux_streaming(
    data: &[u8],
    mut pos: usize,
    params: &EncryptionParams,
    use_subsamples: bool,
    subsamples_buf: &mut Vec<Subsample>,
) -> Result<(SampleAuxEntry, usize), CencError> {
    if !params.is_protected {
        // ISO/IEC 23001-7 §6: `Per_Sample_IV_Size` is 0 for unprotected samples.
        return Ok((SampleAuxEntry::default(), pos));
    }
    let iv_size = usize::from(params.per_sample_iv_size);
    let iv_end = pos
        .checked_add(iv_size)
        .filter(|&e| e <= data.len())
        .ok_or_else(|| CencError::malformed(b"senc", "per-sample IV is truncated"))?;
    let iv = if iv_size > 0 {
        Some(
            normalize_iv(&data[pos..iv_end])
                .ok_or_else(|| CencError::malformed(b"senc", "IV must be 8 or 16 bytes"))?,
        )
    } else {
        None
    };
    pos = iv_end;

    let subsamples = if use_subsamples {
        let count_end = pos
            .checked_add(2)
            .filter(|&e| e <= data.len())
            .ok_or_else(|| CencError::malformed(b"senc", "subsample_count is truncated"))?;
        let count = usize::from(u16::from_be_bytes([data[pos], data[pos + 1]]));
        pos = count_end;
        let table_len = count
            .checked_mul(6)
            .filter(|&n| pos.checked_add(n).is_some_and(|e| e <= data.len()))
            .ok_or_else(|| CencError::malformed(b"senc", "subsample table exceeds senc"))?;
        let sub_range = parse_subsamples_into(&data[pos..pos + table_len], count, subsamples_buf)?;
        pos += table_len;
        Some(sub_range)
    } else {
        None
    };

    Ok((SampleAuxEntry { iv, subsamples }, pos))
}

fn parse_subsamples_into(
    bytes: &[u8],
    count: usize,
    buf: &mut Vec<Subsample>,
) -> Result<(usize, usize), CencError> {
    let start = buf.len();
    buf.reserve(count);
    for chunk in bytes.as_chunks::<6>().0 {
        let clear = usize::from(u16::from_be_bytes([chunk[0], chunk[1]]));
        let protected =
            usize::try_from(u32::from_be_bytes([chunk[2], chunk[3], chunk[4], chunk[5]]))
                .map_err(|_| CencError::Overflow("subsample protected bytes"))?;
        buf.push(Subsample { clear, protected });
    }
    Ok((start, buf.len()))
}

fn default_seig_group_index(track: &TrackEncryptionInfo, frag_seig: &SeigGroupDescriptions) -> u32 {
    if frag_seig.default_group_description_index != 0 {
        frag_seig.default_group_description_index
    } else {
        track.default_seig_index
    }
}

/// Resolve [`EncryptionParams`] for a specific `seig` `group_description_index`
/// according to ISO/IEC 14496-12 §8.9.2–§8.9.3 and ISO/IEC 23001-7 §6.
fn resolve_group_params(
    group_idx: u32,
    track: &TrackEncryptionInfo,
    entry_enc: &SampleEntryEncryption,
    frag_seig: &SeigGroupDescriptions,
    piff_override: Option<&PiffOverride>,
) -> Result<EncryptionParams, CencError> {
    if group_idx == 0 {
        let mut params = entry_enc.default_params;
        if let Some(piff) = piff_override {
            params.is_protected = piff.is_protected;
            params.per_sample_iv_size = piff.iv_size;
            params.kid = piff.kid;
        }
        return Ok(params);
    }

    if group_idx >= 0x1_0001 {
        let local = (group_idx - 0x1_0001) as usize;
        return frag_seig
            .entries
            .get(local)
            .copied()
            .ok_or_else(|| CencError::malformed(b"sbgp", "fragment seig index out of range"));
    }

    let track_local = (group_idx - 1) as usize;
    track
        .seig_entries
        .get(track_local)
        .or_else(|| {
            // Compatibility fallback for pre-amendment packagers that omit the
            // 0x10000 fragment-local `sbgp` index base when track-level `seig`
            // entries are absent.
            track
                .seig_entries
                .is_empty()
                .then(|| frag_seig.entries.get(track_local))
                .flatten()
        })
        .copied()
        .ok_or_else(|| CencError::malformed(b"sbgp", "track seig index out of range"))
}

/// Collect distinct KIDs required by protected samples in `parsed` in O(runs)
/// time (O(1) when fragment `sbgp` is absent).
fn collect_traf_required_kids(
    track: &TrackEncryptionInfo,
    entry_enc: &SampleEntryEncryption,
    parsed: &ParsedTraf,
    required_kids: &mut Vec<KeyId>,
) -> Result<(), CencError> {
    let total_samples = parsed.total_samples()?;
    if total_samples == 0 {
        return Ok(());
    }
    let piff_override = parsed.senc.as_ref().and_then(|s| s.piff_override.as_ref());
    let mut record = |params: EncryptionParams| {
        if params.is_protected && !required_kids.contains(&params.kid) {
            required_kids.push(params.kid);
        }
    };

    if parsed.frag_sbgp.is_empty() {
        let fallback = default_seig_group_index(track, &parsed.frag_seig);
        let params =
            resolve_group_params(fallback, track, entry_enc, &parsed.frag_seig, piff_override)?;
        record(params);
        return Ok(());
    }

    let mut seen = 0usize;
    for run in &parsed.frag_sbgp {
        if seen >= total_samples {
            break;
        }
        let count = run.sample_count as usize;
        if count == 0 {
            continue;
        }
        let params = resolve_group_params(
            run.group_description_index,
            track,
            entry_enc,
            &parsed.frag_seig,
            piff_override,
        )?;
        record(params);
        seen = seen.saturating_add(count);
    }
    if seen < total_samples {
        let fallback = default_seig_group_index(track, &parsed.frag_seig);
        let params =
            resolve_group_params(fallback, track, entry_enc, &parsed.frag_seig, piff_override)?;
        record(params);
    }
    Ok(())
}

/// Resolve effective [`EncryptionParams`] across all `sample_count` samples in
/// O(samples + runs) time (O(1) with zero allocation when `frag_sbgp` is empty).
fn resolve_all_sample_params(
    sample_count: usize,
    track: &TrackEncryptionInfo,
    entry_enc: &SampleEntryEncryption,
    frag_seig: &SeigGroupDescriptions,
    frag_sbgp: &[SampleGroupRun],
    piff_override: Option<&PiffOverride>,
) -> Result<(SampleParams, bool), CencError> {
    if frag_sbgp.is_empty() {
        let fallback = default_seig_group_index(track, frag_seig);
        let params = resolve_group_params(fallback, track, entry_enc, frag_seig, piff_override)?;
        return Ok((SampleParams::Uniform(params), params.is_protected));
    }

    let mut out = Vec::with_capacity(sample_count);
    let mut any_protected = false;
    for run in frag_sbgp {
        let remaining = sample_count - out.len();
        if remaining == 0 {
            break;
        }
        let take = (run.sample_count as usize).min(remaining);
        if take == 0 {
            continue;
        }
        let params = resolve_group_params(
            run.group_description_index,
            track,
            entry_enc,
            frag_seig,
            piff_override,
        )?;
        any_protected |= params.is_protected;
        out.resize(out.len() + take, params);
    }
    if out.len() < sample_count {
        let fallback = default_seig_group_index(track, frag_seig);
        let params = resolve_group_params(fallback, track, entry_enc, frag_seig, piff_override)?;
        any_protected |= params.is_protected;
        out.resize(sample_count, params);
    }
    Ok((SampleParams::PerSample(out), any_protected))
}

// --- Per-traf box structures ---

struct ParsedTraf {
    children: Vec<BoxView>,
    tfhd: ParsedTfhd,
    truns: Vec<ParsedTrun>,
    frag_seig: SeigGroupDescriptions,
    frag_sbgp: Vec<SampleGroupRun>,
    senc: Option<ParsedSenc>,
    cenc_saiz: Option<ParsedSaiz>,
    cenc_saio: Option<ParsedSaio>,
}

impl ParsedTraf {
    fn total_samples(&self) -> Result<usize, CencError> {
        self.truns
            .iter()
            .try_fold(0usize, |acc, t| acc.checked_add(t.sample_count()))
            .ok_or(CencError::Overflow("traf sample count"))
    }
}

struct ParsedTfhd {
    track_id: u32,
    base_data_offset: Option<u64>,
    /// Offset of `base_data_offset` relative to the start of the `tfhd` box (header included).
    base_data_offset_rel: Option<usize>,
    sample_description_index: Option<u32>,
    default_sample_size: Option<u32>,
    default_base_is_moof: bool,
}

enum TrunSampleSizes {
    Explicit(Vec<u32>),
    UseDefault(usize),
}

struct ParsedTrun {
    data_offset: Option<i32>,
    /// Offset of `data_offset` relative to the start of the `trun` box (header included).
    data_offset_rel: Option<usize>,
    sample_sizes: TrunSampleSizes,
}

impl ParsedTrun {
    #[inline]
    fn sample_count(&self) -> usize {
        match &self.sample_sizes {
            TrunSampleSizes::Explicit(v) => v.len(),
            TrunSampleSizes::UseDefault(n) => *n,
        }
    }

    fn total_bytes(&self, default_size: u32) -> Result<u64, CencError> {
        match &self.sample_sizes {
            TrunSampleSizes::Explicit(v) => v
                .iter()
                .try_fold(0u64, |acc, &s| acc.checked_add(u64::from(s)))
                .ok_or_else(|| CencError::malformed(b"trun", "sample sizes overflow")),
            TrunSampleSizes::UseDefault(n) => u64::try_from(*n)
                .ok()
                .and_then(|count| count.checked_mul(u64::from(default_size)))
                .ok_or_else(|| CencError::malformed(b"trun", "sample sizes overflow")),
        }
    }

    fn iter_sample_sizes(&self, default_size: u32) -> TrunSampleSizeIter<'_> {
        match &self.sample_sizes {
            TrunSampleSizes::Explicit(v) => TrunSampleSizeIter::Explicit(v.iter()),
            TrunSampleSizes::UseDefault(n) => TrunSampleSizeIter::Uniform {
                size: default_size,
                remaining: *n,
            },
        }
    }
}

enum TrunSampleSizeIter<'a> {
    Explicit(std::slice::Iter<'a, u32>),
    Uniform { size: u32, remaining: usize },
}

impl Iterator for TrunSampleSizeIter<'_> {
    type Item = u32;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Explicit(iter) => iter.next().copied(),
            Self::Uniform { size, remaining } => {
                if *remaining == 0 {
                    None
                } else {
                    *remaining -= 1;
                    Some(*size)
                }
            }
        }
    }
}

struct PiffOverride {
    is_protected: bool,
    iv_size: u8,
    kid: KeyId,
}

struct ParsedSenc {
    use_subsamples: bool,
    sample_count: u32,
    entries_start: usize,
    entries_end: usize,
    piff_override: Option<PiffOverride>,
}

enum ParsedSaiz {
    Uniform { size: u8, count: usize },
    PerSample(Vec<u8>),
}

impl ParsedSaiz {
    #[inline]
    fn len(&self) -> usize {
        match self {
            Self::Uniform { count, .. } => *count,
            Self::PerSample(v) => v.len(),
        }
    }

    #[inline]
    fn size_at(&self, idx: usize) -> u8 {
        match self {
            Self::Uniform { size, .. } => *size,
            Self::PerSample(v) => v[idx],
        }
    }
}

struct ParsedSaio {
    offsets: Vec<u64>,
}

fn parse_traf(segment: &Bytes, traf: &BoxView) -> Result<ParsedTraf, CencError> {
    let children = iter_boxes(segment, traf.body_start, traf.body_end, b"traf", false)?;
    let mut tfhd: Option<ParsedTfhd> = None;
    let mut truns = Vec::new();
    let mut frag_seig = SeigGroupDescriptions::default();
    let mut frag_sbgp = Vec::new();
    let mut senc: Option<ParsedSenc> = None;
    let mut cenc_saiz: Option<ParsedSaiz> = None;
    let mut cenc_saio: Option<ParsedSaio> = None;

    for child in &children {
        let body = &segment[child.body_start..child.body_end];
        match &child.fourcc {
            b"tfhd" => {
                tfhd = Some(parse_tfhd(child, body)?);
            }
            b"trun" => {
                truns.push(parse_trun(child, body)?);
            }
            b"sgpd" if is_seig_grouping(body) => {
                frag_seig = parse_sgpd_seig(segment, child.body_start, child.body_end)?;
            }
            b"sbgp" if is_seig_grouping(body) => {
                frag_sbgp = parse_sbgp_seig(body)?;
            }
            b"senc" => {
                senc = Some(parse_senc(child, body, false)?);
            }
            b"uuid" if is_piff_senc(segment, child) => {
                if senc.is_none() {
                    senc = Some(parse_senc(child, body, true)?);
                }
            }
            b"saiz" => {
                if let Some(parsed) = parse_cenc_saiz(body)? {
                    cenc_saiz = Some(parsed);
                }
            }
            b"saio" => {
                if let Some(parsed) = parse_cenc_saio(body)? {
                    cenc_saio = Some(parsed);
                }
            }
            _ => {}
        }
    }

    let tfhd = tfhd.ok_or_else(|| CencError::malformed(b"traf", "missing tfhd box"))?;
    Ok(ParsedTraf {
        children,
        tfhd,
        truns,
        frag_seig,
        frag_sbgp,
        senc,
        cenc_saiz,
        cenc_saio,
    })
}

fn is_piff_senc(segment: &Bytes, view: &BoxView) -> bool {
    view.fourcc == *b"uuid"
        && view.header_size >= 24
        && segment.get(view.body_start - 16..view.body_start) == Some(PIFF_SENC_UUID.as_slice())
}

fn is_cenc_aux_type(body: &[u8]) -> bool {
    if body.len() < 4 {
        return false;
    }
    let flags = u32::from_be_bytes([0, body[1], body[2], body[3]]);
    if flags & 0x01 == 0 {
        return true;
    }
    let Some(aux_type) = body.get(4..8) else {
        return false;
    };
    matches!(
        aux_type,
        b"cenc" | b"cbc1" | b"cens" | b"cbcs" | [0, 0, 0, 0]
    )
}

fn is_cenc_traf_box(segment: &Bytes, view: &BoxView) -> bool {
    let body = &segment[view.body_start..view.body_end];
    match &view.fourcc {
        b"senc" => true,
        b"uuid" => is_piff_senc(segment, view),
        b"saiz" | b"saio" => is_cenc_aux_type(body),
        b"sgpd" | b"sbgp" => is_seig_grouping(body),
        _ => false,
    }
}

fn parse_tfhd(view: &BoxView, body: &[u8]) -> Result<ParsedTfhd, CencError> {
    if body.len() < 8 {
        return Err(CencError::malformed(b"tfhd", "box body is truncated"));
    }
    let flags = u32::from_be_bytes([0, body[1], body[2], body[3]]);
    let track_id = u32::from_be_bytes([body[4], body[5], body[6], body[7]]);
    let mut pos = 8usize;

    let read_u32 = |pos: &mut usize| -> Result<u32, CencError> {
        let end = pos
            .checked_add(4)
            .filter(|&e| e <= body.len())
            .ok_or_else(|| CencError::malformed(b"tfhd", "box body is truncated"))?;
        let val = u32::from_be_bytes([body[*pos], body[*pos + 1], body[*pos + 2], body[*pos + 3]]);
        *pos = end;
        Ok(val)
    };

    let (base_data_offset, base_data_offset_rel) = if flags & TFHD_BASE_DATA_OFFSET != 0 {
        let rel = view.header_size + pos;
        let end = pos
            .checked_add(8)
            .filter(|&e| e <= body.len())
            .ok_or_else(|| CencError::malformed(b"tfhd", "base_data_offset is truncated"))?;
        let val = u64::from_be_bytes([
            body[pos],
            body[pos + 1],
            body[pos + 2],
            body[pos + 3],
            body[pos + 4],
            body[pos + 5],
            body[pos + 6],
            body[pos + 7],
        ]);
        pos = end;
        (Some(val), Some(rel))
    } else {
        (None, None)
    };

    let sample_description_index = if flags & TFHD_SAMPLE_DESCRIPTION_INDEX != 0 {
        Some(read_u32(&mut pos)?)
    } else {
        None
    };
    if flags & TFHD_DEFAULT_SAMPLE_DURATION != 0 {
        let _ = read_u32(&mut pos)?;
    }
    let default_sample_size = if flags & TFHD_DEFAULT_SAMPLE_SIZE != 0 {
        Some(read_u32(&mut pos)?)
    } else {
        None
    };

    Ok(ParsedTfhd {
        track_id,
        base_data_offset,
        base_data_offset_rel,
        sample_description_index,
        default_sample_size,
        default_base_is_moof: flags & TFHD_DEFAULT_BASE_IS_MOOF != 0,
    })
}

fn parse_trun(view: &BoxView, body: &[u8]) -> Result<ParsedTrun, CencError> {
    if body.len() < 8 {
        return Err(CencError::malformed(b"trun", "box body is truncated"));
    }
    let flags = u32::from_be_bytes([0, body[1], body[2], body[3]]);
    let sample_count = usize::try_from(u32::from_be_bytes([body[4], body[5], body[6], body[7]]))
        .map_err(|_| CencError::malformed(b"trun", "sample_count overflows"))?;
    let mut pos = 8usize;

    let (data_offset, data_offset_rel) = if flags & TRUN_DATA_OFFSET != 0 {
        let rel = view.header_size + pos;
        let end = pos
            .checked_add(4)
            .filter(|&e| e <= body.len())
            .ok_or_else(|| CencError::malformed(b"trun", "data_offset is truncated"))?;
        let val = i32::from_be_bytes([body[pos], body[pos + 1], body[pos + 2], body[pos + 3]]);
        pos = end;
        (Some(val), Some(rel))
    } else {
        (None, None)
    };

    if flags & TRUN_FIRST_SAMPLE_FLAGS != 0 {
        pos = pos
            .checked_add(4)
            .filter(|&e| e <= body.len())
            .ok_or_else(|| CencError::malformed(b"trun", "first_sample_flags is truncated"))?;
    }

    let has_dur = flags & TRUN_SAMPLE_DURATION != 0;
    let has_size = flags & TRUN_SAMPLE_SIZE != 0;
    let has_flags = flags & TRUN_SAMPLE_FLAGS != 0;
    let has_cto = flags & TRUN_SAMPLE_CTO != 0;
    let row_bytes = 4
        * (usize::from(has_dur)
            + usize::from(has_size)
            + usize::from(has_flags)
            + usize::from(has_cto));
    let size_col_offset = 4 * usize::from(has_dur);

    let table_len = sample_count
        .checked_mul(row_bytes)
        .filter(|&n| pos.checked_add(n) == Some(body.len()))
        .ok_or_else(|| CencError::malformed(b"trun", "sample table mismatches box size"))?;

    // Guard against malicious huge `sample_count` when rows carry no per-sample bytes.
    if row_bytes == 0 && sample_count > 1_000_000 {
        return Err(CencError::Overflow("trun sample_count"));
    }

    let sample_sizes = if has_size {
        let mut sizes = Vec::with_capacity(sample_count);
        for row in body[pos..pos + table_len].chunks_exact(row_bytes) {
            let s = &row[size_col_offset..size_col_offset + 4];
            sizes.push(u32::from_be_bytes([s[0], s[1], s[2], s[3]]));
        }
        TrunSampleSizes::Explicit(sizes)
    } else {
        TrunSampleSizes::UseDefault(sample_count)
    };

    Ok(ParsedTrun {
        data_offset,
        data_offset_rel,
        sample_sizes,
    })
}

fn parse_senc(view: &BoxView, body: &[u8], is_piff: bool) -> Result<ParsedSenc, CencError> {
    if body.len() < 8 {
        return Err(CencError::malformed(b"senc", "box body is truncated"));
    }
    let flags = u32::from_be_bytes([0, body[1], body[2], body[3]]);
    let use_subsamples = flags & 0x02 != 0;
    let mut pos = 4usize;

    let piff_override = if is_piff && (flags & 0x01 != 0) {
        let end = pos
            .checked_add(20)
            .filter(|&e| e <= body.len())
            .ok_or_else(|| CencError::malformed(b"uuid", "PIFF override header truncated"))?;
        let alg_id = (u32::from(body[pos]) << 16)
            | (u32::from(body[pos + 1]) << 8)
            | u32::from(body[pos + 2]);
        let iv_size = body[pos + 3];
        if !matches!(iv_size, 0 | 8 | 16) {
            return Err(CencError::malformed(
                b"uuid",
                "PIFF override IV_size must be 0, 8 or 16",
            ));
        }
        let mut kid = [0u8; 16];
        kid.copy_from_slice(&body[pos + 4..end]);
        pos = end;
        Some(PiffOverride {
            is_protected: alg_id != 0,
            iv_size,
            kid,
        })
    } else {
        None
    };

    let count_end = pos
        .checked_add(4)
        .filter(|&e| e <= body.len())
        .ok_or_else(|| CencError::malformed(b"senc", "missing sample_count"))?;
    let sample_count = u32::from_be_bytes([body[pos], body[pos + 1], body[pos + 2], body[pos + 3]]);
    pos = count_end;

    Ok(ParsedSenc {
        use_subsamples,
        sample_count,
        entries_start: view.body_start + pos,
        entries_end: view.body_end,
        piff_override,
    })
}

fn parse_cenc_saiz(body: &[u8]) -> Result<Option<ParsedSaiz>, CencError> {
    if !is_cenc_aux_type(body) {
        return Ok(None);
    }
    let flags = u32::from_be_bytes([0, body[1], body[2], body[3]]);
    let mut pos = 4usize;
    if flags & 0x01 != 0 {
        pos = pos
            .checked_add(8)
            .filter(|&e| e <= body.len())
            .ok_or_else(|| CencError::malformed(b"saiz", "aux_info_type truncated"))?;
    }
    let hdr_end = pos
        .checked_add(5)
        .filter(|&e| e <= body.len())
        .ok_or_else(|| CencError::malformed(b"saiz", "box body is truncated"))?;
    let default_size = body[pos];
    let sample_count = usize::try_from(u32::from_be_bytes([
        body[pos + 1],
        body[pos + 2],
        body[pos + 3],
        body[pos + 4],
    ]))
    .map_err(|_| CencError::malformed(b"saiz", "sample_count overflows"))?;
    pos = hdr_end;

    let saiz = if default_size == 0 {
        let end = pos
            .checked_add(sample_count)
            .filter(|&e| e == body.len())
            .ok_or_else(|| CencError::malformed(b"saiz", "size table mismatches box size"))?;
        ParsedSaiz::PerSample(body[pos..end].to_vec())
    } else {
        if pos != body.len() {
            return Err(CencError::malformed(
                b"saiz",
                "unexpected trailing bytes when default_sample_info_size != 0",
            ));
        }
        if sample_count > 1_000_000 {
            return Err(CencError::Overflow("saiz sample_count"));
        }
        ParsedSaiz::Uniform {
            size: default_size,
            count: sample_count,
        }
    };

    Ok(Some(saiz))
}

fn parse_cenc_saio(body: &[u8]) -> Result<Option<ParsedSaio>, CencError> {
    if !is_cenc_aux_type(body) {
        return Ok(None);
    }
    let version = body[0];
    if version > 1 {
        return Err(CencError::unsupported_box(
            b"saio",
            "only saio versions 0 and 1 are defined",
        ));
    }
    let flags = u32::from_be_bytes([0, body[1], body[2], body[3]]);
    let mut pos = 4usize;
    if flags & 0x01 != 0 {
        pos = pos
            .checked_add(8)
            .filter(|&e| e <= body.len())
            .ok_or_else(|| CencError::malformed(b"saio", "aux_info_type truncated"))?;
    }
    let count_end = pos
        .checked_add(4)
        .filter(|&e| e <= body.len())
        .ok_or_else(|| CencError::malformed(b"saio", "missing entry_count"))?;
    let entry_count = usize::try_from(u32::from_be_bytes([
        body[pos],
        body[pos + 1],
        body[pos + 2],
        body[pos + 3],
    ]))
    .map_err(|_| CencError::malformed(b"saio", "entry_count overflows"))?;
    pos = count_end;

    let width = if version == 0 { 4 } else { 8 };
    let table_len = entry_count
        .checked_mul(width)
        .filter(|&n| pos.checked_add(n) == Some(body.len()))
        .ok_or_else(|| CencError::malformed(b"saio", "offset table mismatches box size"))?;

    let mut offsets = Vec::with_capacity(entry_count);
    for chunk in body[pos..pos + table_len].chunks_exact(width) {
        let off = if version == 0 {
            u64::from(u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        } else {
            u64::from_be_bytes([
                chunk[0], chunk[1], chunk[2], chunk[3], chunk[4], chunk[5], chunk[6], chunk[7],
            ])
        };
        offsets.push(off);
    }

    Ok(Some(ParsedSaio { offsets }))
}
