//! Initialization segment (`moov`) CENC inspection and clear-box rewriting
//! (ISO/IEC 14496-12 §8.5.2, §8.12; ISO/IEC 23001-7 §6, §8).

use bytes::Bytes;

use crate::FourCc;
use crate::box_utils::{BoxView, box_at, write_box};
use crate::merge::MergeError;

use super::seig::{is_seig_grouping, parse_sgpd_seig, parse_tenc};
use super::{
    CencError, DecryptedInit, EncryptionParams, InitEncryptionInfo, KeyId, ProtectionScheme,
    PsshBox, SampleEntryEncryption, TrackEncryptionInfo, parse_pssh_body,
};

/// Bytes of a `VisualSampleEntry` body before child boxes (ISO/IEC 14496-12 §12.1.3).
const VISUAL_SAMPLE_ENTRY_HEADER: usize = 78;
/// Bytes of an `AudioSampleEntry` v0 / ISO BMFF v1 body before child boxes (§12.2.3).
const AUDIO_SAMPLE_ENTRY_HEADER: usize = 28;
/// Extra header bytes in QuickTime SoundDescription v1 (`entry_version == 1`).
const QUICKTIME_AUDIO_V1_EXTRA: usize = 16;
/// Extra header bytes in QuickTime SoundDescription v2 (`entry_version == 2`).
const QUICKTIME_AUDIO_V2_EXTRA: usize = 36;
/// Base `SampleEntry` header bytes (§8.5.2.2): 6 reserved + 2 `data_reference_index`.
const BASE_SAMPLE_ENTRY_HEADER: usize = 8;

/// PIFF Track Encryption Box UUID (`8974dbce-7be7-4c51-84f9-7148f9882554`).
const PIFF_TENC_UUID: [u8; 16] = [
    0x89, 0x74, 0xdb, 0xce, 0x7b, 0xe7, 0x4c, 0x51, 0x84, 0xf9, 0x71, 0x48, 0xf9, 0x88, 0x25, 0x54,
];

/// Sample entry types using ISO/IEC 14496-12 §8.12 CENC protection (`sinf`).
const CENC_SAMPLE_ENTRIES: [&[u8; 4]; 6] = [b"encv", b"enca", b"enct", b"encs", b"encm", b"encf"];

/// Legacy non-CENC protected sample entry types (Apple iTunes FairPlay).
const LEGACY_PROTECTED_ENTRIES: [&[u8; 4]; 2] = [b"drms", b"drmi"];

/// Inspect an initialization segment for CENC encryption metadata without rewriting it.
pub fn inspect_init(init: &Bytes) -> Result<InitEncryptionInfo, CencError> {
    let (info, _) = process_init(init, false)?;
    Ok(info)
}

/// Inspect an initialization segment and, if encrypted, rewrite it into a clear
/// initialization segment with `enc*` sample entries restored to their original
/// FourCCs and `sinf`/`pssh`/`seig` boxes removed.
///
/// If the initialization segment is already clear, returns `init.clone()` with
/// zero copying.
pub fn decrypt_init(init: &Bytes) -> Result<DecryptedInit, CencError> {
    let (info, rewritten) = process_init(init, true)?;
    Ok(DecryptedInit {
        data: rewritten.unwrap_or_else(|| init.clone()),
        info,
    })
}

fn process_init(
    data: &Bytes,
    rewrite: bool,
) -> Result<(InitEncryptionInfo, Option<Bytes>), CencError> {
    let mut pssh_boxes = Vec::new();
    let mut tracks = Vec::new();
    let mut trex_defaults: Vec<(u32, u32, u32)> = Vec::new();
    let mut any_encrypted = false;
    let mut needs_rewrite = false;

    let top = iter_boxes(data, 0, data.len(), b"file", true)?;
    let mut rewritten_top: Vec<(usize, Option<Vec<u8>>)> = Vec::new();

    for (idx, item) in top.iter().enumerate() {
        match &item.fourcc {
            b"pssh" => {
                pssh_boxes.push(parse_pssh_body(data, item.body_start, item.body_end)?);
                any_encrypted = true;
                needs_rewrite = true;
                if rewrite {
                    rewritten_top.push((idx, Some(Vec::new())));
                }
            }
            b"moov" => {
                let moov_result = process_moov(
                    data,
                    item,
                    rewrite,
                    &mut pssh_boxes,
                    &mut tracks,
                    &mut trex_defaults,
                )?;
                if moov_result.encrypted {
                    any_encrypted = true;
                }
                if let Some(new_moov) = moov_result.rewritten {
                    needs_rewrite = true;
                    rewritten_top.push((idx, Some(new_moov)));
                }
            }
            _ => {}
        }
    }

    // Apply `trex` defaults onto parsed tracks.
    for (track_id, default_sdi, default_size) in trex_defaults {
        if let Some(track) = tracks.iter_mut().find(|t| t.track_id == track_id) {
            track.default_sample_description_index = default_sdi;
            track.default_sample_size = default_size;
        }
    }

    let mut key_ids = Vec::new();
    let mut push_kid = |kid: KeyId| {
        if kid != [0u8; 16] && !key_ids.contains(&kid) {
            key_ids.push(kid);
        }
    };
    for track in &tracks {
        for entry in track.sample_entries.iter().flatten() {
            push_kid(entry.default_params.kid);
        }
        for seig in &track.seig_entries {
            push_kid(seig.kid);
        }
    }
    for pssh in &pssh_boxes {
        for &kid in &pssh.key_ids {
            push_kid(kid);
        }
    }

    let info = InitEncryptionInfo {
        is_encrypted: any_encrypted,
        pssh_boxes,
        tracks,
        key_ids,
    };

    if !rewrite || !needs_rewrite {
        return Ok((info, None));
    }

    let mut out = Vec::with_capacity(data.len());
    for (idx, item) in top.iter().enumerate() {
        if let Some((_, Some(replacement))) = rewritten_top.iter().find(|(i, _)| *i == idx) {
            out.extend_from_slice(replacement);
        } else {
            out.extend_from_slice(&data[item.start..item.end]);
        }
    }

    Ok((info, Some(Bytes::from(out))))
}

struct RewriteOutcome {
    encrypted: bool,
    rewritten: Option<Vec<u8>>,
}

fn process_moov(
    data: &Bytes,
    moov: &BoxView,
    rewrite: bool,
    pssh_boxes: &mut Vec<PsshBox>,
    tracks: &mut Vec<TrackEncryptionInfo>,
    trex_defaults: &mut Vec<(u32, u32, u32)>,
) -> Result<RewriteOutcome, CencError> {
    let children = iter_boxes(data, moov.body_start, moov.body_end, b"moov", false)?;
    let mut encrypted = false;
    let mut modified = false;
    let mut parts: Vec<Option<Vec<u8>>> = vec![None; children.len()];

    for (i, child) in children.iter().enumerate() {
        match &child.fourcc {
            b"pssh" => {
                pssh_boxes.push(parse_pssh_body(data, child.body_start, child.body_end)?);
                encrypted = true;
                modified = true;
                if rewrite {
                    parts[i] = Some(Vec::new());
                }
            }
            b"mvex" => {
                parse_mvex(data, child, trex_defaults)?;
            }
            b"trak" => {
                let (track, trak_out) = process_trak(data, child, rewrite)?;
                if let Some(track) = track {
                    if track.is_encrypted() {
                        encrypted = true;
                    }
                    tracks.push(track);
                }
                if trak_out.encrypted {
                    encrypted = true;
                }
                if let Some(bytes) = trak_out.rewritten {
                    modified = true;
                    parts[i] = Some(bytes);
                }
            }
            _ => {}
        }
    }

    let rewritten = if rewrite && modified {
        Some(rebuild_container(data, b"moov", &children, &parts)?)
    } else {
        None
    };

    Ok(RewriteOutcome {
        encrypted,
        rewritten,
    })
}

fn parse_mvex(
    data: &Bytes,
    mvex: &BoxView,
    trex_defaults: &mut Vec<(u32, u32, u32)>,
) -> Result<(), CencError> {
    for child in iter_boxes(data, mvex.body_start, mvex.body_end, b"mvex", false)? {
        if child.fourcc != *b"trex" {
            continue;
        }
        let body = &data[child.body_start..child.body_end];
        if body.len() < 24 {
            return Err(CencError::malformed(b"trex", "box body is truncated"));
        }
        let track_id = u32::from_be_bytes([body[4], body[5], body[6], body[7]]);
        let default_sdi = u32::from_be_bytes([body[8], body[9], body[10], body[11]]);
        let default_size = u32::from_be_bytes([body[16], body[17], body[18], body[19]]);
        trex_defaults.push((track_id, default_sdi, default_size));
    }
    Ok(())
}

fn process_trak(
    data: &Bytes,
    trak: &BoxView,
    rewrite: bool,
) -> Result<(Option<TrackEncryptionInfo>, RewriteOutcome), CencError> {
    let children = iter_boxes(data, trak.body_start, trak.body_end, b"trak", false)?;
    let mut track_id: Option<u32> = None;
    let mut sample_entries = Vec::new();
    let mut seig_entries = Vec::new();
    let mut default_seig_index = 0u32;
    let mut encrypted = false;
    let mut modified = false;
    let mut parts: Vec<Option<Vec<u8>>> = vec![None; children.len()];

    for (i, child) in children.iter().enumerate() {
        match &child.fourcc {
            b"tkhd" => {
                track_id = Some(parse_tkhd_track_id(
                    &data[child.body_start..child.body_end],
                )?);
            }
            b"mdia" => {
                let res = process_mdia(
                    data,
                    child,
                    rewrite,
                    &mut sample_entries,
                    &mut seig_entries,
                    &mut default_seig_index,
                )?;
                if res.encrypted {
                    encrypted = true;
                }
                if let Some(bytes) = res.rewritten {
                    modified = true;
                    parts[i] = Some(bytes);
                }
            }
            _ => {}
        }
    }

    let track = track_id.map(|id| TrackEncryptionInfo {
        track_id: id,
        default_sample_description_index: 1,
        default_sample_size: 0,
        sample_entries,
        seig_entries,
        default_seig_index,
    });
    let rewritten = if rewrite && modified {
        Some(rebuild_container(data, b"trak", &children, &parts)?)
    } else {
        None
    };

    Ok((
        track,
        RewriteOutcome {
            encrypted,
            rewritten,
        },
    ))
}

fn parse_tkhd_track_id(body: &[u8]) -> Result<u32, CencError> {
    if body.len() < 4 {
        return Err(CencError::malformed(b"tkhd", "missing FullBox header"));
    }
    let version = body[0];
    let id_offset = match version {
        0 => 12,
        1 => 20,
        _ => {
            return Err(CencError::unsupported_box(
                b"tkhd",
                "only versions 0 and 1 are defined",
            ));
        }
    };
    let bytes = body
        .get(id_offset..id_offset + 4)
        .ok_or_else(|| CencError::malformed(b"tkhd", "box body is truncated"))?;
    Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn process_mdia(
    data: &Bytes,
    mdia: &BoxView,
    rewrite: bool,
    sample_entries: &mut Vec<Option<SampleEntryEncryption>>,
    seig_entries: &mut Vec<EncryptionParams>,
    default_seig_index: &mut u32,
) -> Result<RewriteOutcome, CencError> {
    rewrite_single_child(data, mdia, b"mdia", b"minf", rewrite, |minf| {
        rewrite_single_child(data, minf, b"minf", b"stbl", rewrite, |stbl| {
            process_stbl(
                data,
                stbl,
                rewrite,
                sample_entries,
                seig_entries,
                default_seig_index,
            )
        })
    })
}

/// Visit each child matching `target_fourcc` inside `container`, rebuilding the
/// container only when `rewrite` is true and a child changed.
fn rewrite_single_child(
    data: &Bytes,
    container: &BoxView,
    container_fourcc: &[u8; 4],
    target_fourcc: &[u8; 4],
    rewrite: bool,
    mut visit: impl FnMut(&BoxView) -> Result<RewriteOutcome, CencError>,
) -> Result<RewriteOutcome, CencError> {
    let children = iter_boxes(
        data,
        container.body_start,
        container.body_end,
        container_fourcc,
        false,
    )?;
    let mut encrypted = false;
    let mut modified = false;
    let mut parts: Vec<Option<Vec<u8>>> = vec![None; children.len()];

    for (i, child) in children.iter().enumerate() {
        if child.fourcc == *target_fourcc {
            let res = visit(child)?;
            if res.encrypted {
                encrypted = true;
            }
            if let Some(bytes) = res.rewritten {
                modified = true;
                parts[i] = Some(bytes);
            }
        }
    }

    let rewritten = if rewrite && modified {
        Some(rebuild_container(
            data,
            container_fourcc,
            &children,
            &parts,
        )?)
    } else {
        None
    };

    Ok(RewriteOutcome {
        encrypted,
        rewritten,
    })
}

fn process_stbl(
    data: &Bytes,
    stbl: &BoxView,
    rewrite: bool,
    sample_entries: &mut Vec<Option<SampleEntryEncryption>>,
    seig_entries: &mut Vec<EncryptionParams>,
    default_seig_index: &mut u32,
) -> Result<RewriteOutcome, CencError> {
    let children = iter_boxes(data, stbl.body_start, stbl.body_end, b"stbl", false)?;
    let mut encrypted = false;
    let mut modified = false;
    let mut parts: Vec<Option<Vec<u8>>> = vec![None; children.len()];

    for (i, child) in children.iter().enumerate() {
        let body = &data[child.body_start..child.body_end];
        match &child.fourcc {
            b"stsd" => {
                let res = process_stsd(data, child, rewrite, sample_entries)?;
                if res.encrypted {
                    encrypted = true;
                }
                if let Some(bytes) = res.rewritten {
                    modified = true;
                    parts[i] = Some(bytes);
                }
            }
            b"sgpd" if is_seig_grouping(body) => {
                let parsed = parse_sgpd_seig(data, child.body_start, child.body_end)?;
                *seig_entries = parsed.entries;
                *default_seig_index = parsed.default_group_description_index;
                modified = true;
                if rewrite {
                    parts[i] = Some(Vec::new());
                }
            }
            b"sbgp" if is_seig_grouping(body) => {
                modified = true;
                if rewrite {
                    parts[i] = Some(Vec::new());
                }
            }
            _ => {}
        }
    }

    let rewritten = if rewrite && modified {
        Some(rebuild_container(data, b"stbl", &children, &parts)?)
    } else {
        None
    };

    Ok(RewriteOutcome {
        encrypted,
        rewritten,
    })
}

fn process_stsd(
    data: &Bytes,
    stsd: &BoxView,
    rewrite: bool,
    sample_entries: &mut Vec<Option<SampleEntryEncryption>>,
) -> Result<RewriteOutcome, CencError> {
    let body = &data[stsd.body_start..stsd.body_end];
    if body.len() < 8 {
        return Err(CencError::malformed(b"stsd", "box body is truncated"));
    }
    let entry_count = usize::try_from(u32::from_be_bytes([body[4], body[5], body[6], body[7]]))
        .map_err(|_| CencError::malformed(b"stsd", "entry_count overflows"))?;
    let entry_views = iter_boxes(data, stsd.body_start + 8, stsd.body_end, b"stsd", false)?;
    if entry_views.len() != entry_count {
        return Err(CencError::malformed(
            b"stsd",
            "entry_count does not match child sample entries",
        ));
    }

    let mut encrypted = false;
    let mut modified = false;
    let mut rewritten_entries: Vec<Option<Vec<u8>>> = vec![None; entry_views.len()];

    for (i, entry) in entry_views.iter().enumerate() {
        if LEGACY_PROTECTED_ENTRIES.contains(&&entry.fourcc) {
            return Err(CencError::UnsupportedProtection {
                fourcc: FourCc(entry.fourcc),
            });
        }
        if CENC_SAMPLE_ENTRIES.contains(&&entry.fourcc) {
            let (enc, new_entry) = process_protected_sample_entry(data, entry, rewrite)?;
            sample_entries.push(Some(enc));
            encrypted = true;
            modified = true;
            rewritten_entries[i] = new_entry;
        } else {
            sample_entries.push(None);
        }
    }

    let rewritten = if rewrite && modified {
        let mut out = Vec::with_capacity(stsd.size);
        write_box(&mut out, b"stsd", |out| {
            out.extend_from_slice(&body[..8]);
            for (i, entry) in entry_views.iter().enumerate() {
                if let Some(ref replacement) = rewritten_entries[i] {
                    out.extend_from_slice(replacement);
                } else {
                    out.extend_from_slice(&data[entry.start..entry.end]);
                }
            }
            Ok(())
        })
        .map_err(map_merge_err)?;
        Some(out)
    } else {
        None
    };

    Ok(RewriteOutcome {
        encrypted,
        rewritten,
    })
}

fn process_protected_sample_entry(
    data: &Bytes,
    entry: &BoxView,
    rewrite: bool,
) -> Result<(SampleEntryEncryption, Option<Vec<u8>>), CencError> {
    let header_len = sample_entry_header_len(data, entry)?;
    let children_start = entry.body_start + header_len;
    let children = iter_boxes(data, children_start, entry.body_end, &entry.fourcc, false)?;

    let mut sinf_info: Option<SampleEntryEncryption> = None;
    let mut sinf_index: Option<usize> = None;
    for (i, child) in children.iter().enumerate() {
        if child.fourcc == *b"sinf" {
            if sinf_info.is_some() {
                return Err(CencError::malformed(
                    &entry.fourcc,
                    "multiple sinf boxes in one sample entry",
                ));
            }
            sinf_info = Some(parse_sinf(data, child)?);
            sinf_index = Some(i);
        }
    }

    let enc = sinf_info.ok_or_else(|| {
        CencError::malformed(&entry.fourcc, "protected sample entry is missing sinf box")
    })?;

    let rewritten = if rewrite {
        let mut out = Vec::with_capacity(entry.size);
        write_box(&mut out, &enc.original_format.0, |out| {
            out.extend_from_slice(&data[entry.body_start..children_start]);
            for (i, child) in children.iter().enumerate() {
                if Some(i) != sinf_index {
                    out.extend_from_slice(&data[child.start..child.end]);
                }
            }
            Ok(())
        })
        .map_err(map_merge_err)?;
        Some(out)
    } else {
        None
    };

    Ok((enc, rewritten))
}

/// Determine the fixed header length of a protected sample entry before its
/// child boxes begin.
fn sample_entry_header_len(data: &Bytes, entry: &BoxView) -> Result<usize, CencError> {
    let body_len = entry.body_end - entry.body_start;
    match &entry.fourcc {
        b"encv" => {
            if body_len < VISUAL_SAMPLE_ENTRY_HEADER {
                return Err(CencError::malformed(
                    b"encv",
                    "VisualSampleEntry header is truncated",
                ));
            }
            Ok(VISUAL_SAMPLE_ENTRY_HEADER)
        }
        b"enca" => {
            if body_len < AUDIO_SAMPLE_ENTRY_HEADER {
                return Err(CencError::malformed(
                    b"enca",
                    "AudioSampleEntry header is truncated",
                ));
            }
            let body = &data[entry.body_start..entry.body_end];
            let entry_version = u16::from_be_bytes([body[8], body[9]]);
            // Try standard 28-byte ISO BMFF header first; if children do not
            // parse cleanly, try QuickTime SoundDescription v1 (+16) or v2 (+36).
            if iter_boxes(
                data,
                entry.body_start + AUDIO_SAMPLE_ENTRY_HEADER,
                entry.body_end,
                b"enca",
                false,
            )
            .is_ok()
            {
                return Ok(AUDIO_SAMPLE_ENTRY_HEADER);
            }
            if entry_version == 1
                && body_len >= AUDIO_SAMPLE_ENTRY_HEADER + QUICKTIME_AUDIO_V1_EXTRA
                && iter_boxes(
                    data,
                    entry.body_start + AUDIO_SAMPLE_ENTRY_HEADER + QUICKTIME_AUDIO_V1_EXTRA,
                    entry.body_end,
                    b"enca",
                    false,
                )
                .is_ok()
            {
                return Ok(AUDIO_SAMPLE_ENTRY_HEADER + QUICKTIME_AUDIO_V1_EXTRA);
            }
            if entry_version == 2
                && body_len >= AUDIO_SAMPLE_ENTRY_HEADER + QUICKTIME_AUDIO_V2_EXTRA
                && iter_boxes(
                    data,
                    entry.body_start + AUDIO_SAMPLE_ENTRY_HEADER + QUICKTIME_AUDIO_V2_EXTRA,
                    entry.body_end,
                    b"enca",
                    false,
                )
                .is_ok()
            {
                return Ok(AUDIO_SAMPLE_ENTRY_HEADER + QUICKTIME_AUDIO_V2_EXTRA);
            }
            Err(CencError::malformed(
                b"enca",
                "could not locate AudioSampleEntry child boxes",
            ))
        }
        _ => {
            if body_len < BASE_SAMPLE_ENTRY_HEADER {
                return Err(CencError::malformed(
                    &entry.fourcc,
                    "SampleEntry header is truncated",
                ));
            }
            let has_sinf_at = |offset: usize| {
                iter_boxes(
                    data,
                    entry.body_start + offset,
                    entry.body_end,
                    &entry.fourcc,
                    false,
                )
                .ok()
                .is_some_and(|children| children.iter().any(|c| c.fourcc == *b"sinf"))
            };
            if has_sinf_at(BASE_SAMPLE_ENTRY_HEADER) {
                return Ok(BASE_SAMPLE_ENTRY_HEADER);
            }
            // Subtitle (`encs` / `stpp`, ISO/IEC 14496-12 §12.6.3.2) and metadata
            // (`encm`, §12.3.3.2) entries carry up to three null-terminated strings
            // (namespace, schema_location, mime_types / content_encoding) between
            // the 8-byte SampleEntry header and their child boxes.
            let body = &data[entry.body_start..entry.body_end];
            let mut offset = BASE_SAMPLE_ENTRY_HEADER;
            for _ in 0..3 {
                let Some(rel_nul) = body[offset..].iter().position(|&b| b == 0) else {
                    break;
                };
                offset += rel_nul + 1;
                if has_sinf_at(offset) {
                    return Ok(offset);
                }
            }
            Ok(BASE_SAMPLE_ENTRY_HEADER)
        }
    }
}

/// Parse `sinf` (ISO/IEC 14496-12 §8.12.1): `frma`, `schm`, and `schi/tenc`.
fn parse_sinf(data: &Bytes, sinf: &BoxView) -> Result<SampleEntryEncryption, CencError> {
    let mut original_format: Option<FourCc> = None;
    let mut scheme: Option<ProtectionScheme> = None;
    let mut default_params: Option<EncryptionParams> = None;

    for child in iter_boxes(data, sinf.body_start, sinf.body_end, b"sinf", false)? {
        match &child.fourcc {
            b"frma" => {
                let body = &data[child.body_start..child.body_end];
                if body.len() != 4 {
                    return Err(CencError::malformed(b"frma", "frma must be 4 bytes"));
                }
                original_format = Some(FourCc([body[0], body[1], body[2], body[3]]));
            }
            b"schm" => {
                let body = &data[child.body_start..child.body_end];
                if body.len() < 12 {
                    return Err(CencError::malformed(b"schm", "schm box is truncated"));
                }
                let scheme_fourcc = [body[4], body[5], body[6], body[7]];
                let parsed = ProtectionScheme::from_fourcc(scheme_fourcc).ok_or(
                    CencError::UnsupportedScheme {
                        scheme: FourCc(scheme_fourcc),
                    },
                )?;
                scheme = Some(parsed);
            }
            b"schi" => {
                for schi_child in
                    iter_boxes(data, child.body_start, child.body_end, b"schi", false)?
                {
                    if schi_child.fourcc == *b"tenc" {
                        default_params = Some(parse_tenc(
                            data,
                            schi_child.body_start,
                            schi_child.body_end,
                        )?);
                    } else if schi_child.fourcc == *b"uuid" && is_piff_tenc(data, &schi_child) {
                        default_params = Some(parse_piff_tenc(
                            data,
                            schi_child.body_start,
                            schi_child.body_end,
                        )?);
                    }
                }
            }
            _ => {}
        }
    }

    let original_format =
        original_format.ok_or_else(|| CencError::malformed(b"sinf", "missing frma box"))?;
    let scheme = scheme.ok_or_else(|| CencError::malformed(b"sinf", "missing schm box"))?;
    let default_params =
        default_params.ok_or_else(|| CencError::malformed(b"sinf", "missing schi/tenc box"))?;

    Ok(SampleEntryEncryption {
        original_format,
        scheme,
        default_params,
    })
}

fn is_piff_tenc(data: &Bytes, view: &BoxView) -> bool {
    view.fourcc == *b"uuid"
        && view.header_size >= 24
        && data.get(view.body_start - 16..view.body_start) == Some(PIFF_TENC_UUID.as_slice())
}

/// Parse Microsoft PIFF Track Encryption Box (`uuid` `8974dbce-...`):
/// FullBox header (4) + `AlgorithmID` (3) + `IV_size` (1) + `KID` (16).
fn parse_piff_tenc(
    data: &Bytes,
    body_start: usize,
    body_end: usize,
) -> Result<EncryptionParams, CencError> {
    let body = data
        .get(body_start..body_end)
        .ok_or_else(|| CencError::malformed(b"uuid", "PIFF tenc out of bounds"))?;
    if body.len() != 24 {
        return Err(CencError::malformed(
            b"uuid",
            "PIFF tenc box must be 24 bytes",
        ));
    }
    let alg_id = (u32::from(body[4]) << 16) | (u32::from(body[5]) << 8) | u32::from(body[6]);
    let is_protected = alg_id != 0;
    let per_sample_iv_size = body[7];
    if !matches!(per_sample_iv_size, 0 | 8 | 16) {
        return Err(CencError::malformed(
            b"uuid",
            "PIFF tenc IV_size must be 0, 8 or 16",
        ));
    }
    let mut kid = [0u8; 16];
    kid.copy_from_slice(&body[8..24]);
    Ok(EncryptionParams {
        is_protected,
        per_sample_iv_size,
        kid,
        crypt_byte_block: 0,
        skip_byte_block: 0,
        constant_iv: None,
    })
}

fn rebuild_container(
    data: &Bytes,
    fourcc: &[u8; 4],
    children: &[BoxView],
    replacements: &[Option<Vec<u8>>],
) -> Result<Vec<u8>, CencError> {
    let mut out = Vec::new();
    write_box(&mut out, fourcc, |out| {
        for (child, replacement) in children.iter().zip(replacements) {
            if let Some(bytes) = replacement {
                out.extend_from_slice(bytes);
            } else {
                out.extend_from_slice(&data[child.start..child.end]);
            }
        }
        Ok(())
    })
    .map_err(map_merge_err)?;
    Ok(out)
}

pub(crate) fn iter_boxes(
    data: &Bytes,
    start: usize,
    end: usize,
    parent: &[u8; 4],
    allow_open_ended: bool,
) -> Result<Vec<BoxView>, CencError> {
    let mut out = Vec::new();
    let mut offset = start;
    while offset < end {
        let view = box_at(data, offset, end)
            .ok_or_else(|| CencError::malformed(parent, "child box is truncated or oversized"))?;
        if view.open_ended && !allow_open_ended {
            return Err(CencError::malformed(
                parent,
                "child box declares size 0 inside container",
            ));
        }
        offset = view.end;
        out.push(view);
    }
    Ok(out)
}

pub(crate) fn map_merge_err(err: MergeError) -> CencError {
    match err {
        MergeError::Overflow(ctx) => CencError::Overflow(ctx),
        MergeError::Malformed { fourcc, reason } => CencError::Malformed { fourcc, reason },
        MergeError::Unsupported { fourcc, reason } => CencError::UnsupportedBox { fourcc, reason },
        _ => CencError::Overflow("box size"),
    }
}
