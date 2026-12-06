//! Shared parsers for `tenc` (ISO/IEC 23001-7 §8.2) and `seig` sample groups
//! (`sgpd` / `sbgp`, ISO/IEC 14496-12 §8.9.2–§8.9.3 and ISO/IEC 23001-7 §6).

use bytes::Bytes;

use super::{CencError, ConstantIv, EncryptionParams, KeyId};

/// Parsed `sgpd` box with `grouping_type == b"seig"`.
#[derive(Debug, Clone, Default)]
pub(crate) struct SeigGroupDescriptions {
    pub entries: Vec<EncryptionParams>,
    pub default_group_description_index: u32,
}

/// One run in an `sbgp` box with `grouping_type == b"seig"`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SampleGroupRun {
    pub sample_count: u32,
    pub group_description_index: u32,
}

/// Returns `true` if a `sgpd` or `sbgp` box body has `grouping_type == b"seig"`.
pub(crate) fn is_seig_grouping(body: &[u8]) -> bool {
    body.get(4..8) == Some(b"seig".as_slice())
}

/// Parse a `tenc` (Track Encryption Box, ISO/IEC 23001-7 §8.2) body.
pub(crate) fn parse_tenc(
    data: &Bytes,
    body_start: usize,
    body_end: usize,
) -> Result<EncryptionParams, CencError> {
    let body = data
        .get(body_start..body_end)
        .ok_or_else(|| CencError::malformed(b"tenc", "box body out of bounds"))?;
    if body.len() < 4 {
        return Err(CencError::malformed(b"tenc", "missing FullBox header"));
    }
    let version = body[0];
    let params = parse_cenc_entry(data, body_start + 4, body_end, version >= 1, b"tenc")?;
    Ok(params)
}

/// Parse a `CencSampleEncryptionInformationGroupEntry` (`seig`, ISO/IEC 23001-7 §6)
/// or the payload of `tenc` after its 4-byte FullBox header (§8.2).
///
/// Layout (20 bytes + optional constant IV):
/// - byte 0: reserved (0)
/// - byte 1: `(crypt_byte_block << 4) | skip_byte_block` when `has_pattern`, else reserved (0)
/// - byte 2: `isProtected` (`0` or `1`)
/// - byte 3: `Per_Sample_IV_Size` (`0`, `8`, or `16`)
/// - bytes 4..20: `KID` (16 bytes)
/// - if `isProtected == 1 && Per_Sample_IV_Size == 0`:
///   - byte 20: `constant_IV_size` (`8` or `16`)
///   - bytes 21..21 + size: `constant_IV`
pub(crate) fn parse_cenc_entry(
    data: &Bytes,
    start: usize,
    end: usize,
    has_pattern: bool,
    fourcc: &'static [u8; 4],
) -> Result<EncryptionParams, CencError> {
    let slice = data
        .get(start..end)
        .ok_or_else(|| CencError::malformed(fourcc, "entry out of bounds"))?;
    if slice.len() < 20 {
        return Err(CencError::malformed(fourcc, "entry is truncated"));
    }
    let (crypt_byte_block, skip_byte_block) = if has_pattern {
        (slice[1] >> 4, slice[1] & 0x0F)
    } else {
        (0, 0)
    };
    let is_protected = match slice[2] {
        0 => false,
        1 => true,
        _ => return Err(CencError::malformed(fourcc, "invalid isProtected flag")),
    };
    let per_sample_iv_size = slice[3];
    if !matches!(per_sample_iv_size, 0 | 8 | 16) {
        return Err(CencError::malformed(
            fourcc,
            "Per_Sample_IV_Size must be 0, 8 or 16",
        ));
    }
    let mut kid: KeyId = [0u8; 16];
    kid.copy_from_slice(&slice[4..20]);

    let (constant_iv, consumed) = if is_protected && per_sample_iv_size == 0 {
        let Some(&iv_len) = slice.get(20) else {
            return Err(CencError::malformed(fourcc, "missing constant_IV_size"));
        };
        if !matches!(iv_len, 8 | 16) {
            return Err(CencError::malformed(
                fourcc,
                "constant_IV_size must be 8 or 16",
            ));
        }
        let iv_end = 21 + usize::from(iv_len);
        if iv_end > slice.len() {
            return Err(CencError::malformed(fourcc, "constant_IV is truncated"));
        }
        let iv = ConstantIv::from_slice(&slice[21..iv_end])
            .ok_or_else(|| CencError::malformed(fourcc, "constant_IV_size must be 8 or 16"))?;
        (Some(iv), iv_end)
    } else {
        (None, 20)
    };

    if consumed != slice.len() {
        return Err(CencError::malformed(
            fourcc,
            "unexpected trailing bytes in encryption entry",
        ));
    }

    Ok(EncryptionParams {
        is_protected,
        per_sample_iv_size,
        kid,
        crypt_byte_block,
        skip_byte_block,
        constant_iv,
    })
}

/// Parse a `sgpd` box whose `grouping_type` is `seig` (ISO/IEC 14496-12 §8.9.3).
pub(crate) fn parse_sgpd_seig(
    data: &Bytes,
    body_start: usize,
    body_end: usize,
) -> Result<SeigGroupDescriptions, CencError> {
    let body = data
        .get(body_start..body_end)
        .ok_or_else(|| CencError::malformed(b"sgpd", "box body out of bounds"))?;
    if body.len() < 12 {
        return Err(CencError::malformed(b"sgpd", "box body is truncated"));
    }
    let version = body[0];
    if version > 2 {
        return Err(CencError::unsupported_box(
            b"sgpd",
            "only sgpd versions 0, 1 and 2 are defined",
        ));
    }
    if &body[4..8] != b"seig" {
        return Err(CencError::malformed(
            b"sgpd",
            "expected grouping_type `seig`",
        ));
    }

    let mut pos = 8usize;
    let read_u32 = |pos: &mut usize| -> Result<u32, CencError> {
        let end = pos
            .checked_add(4)
            .filter(|&e| e <= body.len())
            .ok_or_else(|| CencError::malformed(b"sgpd", "box body is truncated"))?;
        let v = u32::from_be_bytes([body[*pos], body[*pos + 1], body[*pos + 2], body[*pos + 3]]);
        *pos = end;
        Ok(v)
    };

    let default_length = if version >= 1 {
        Some(read_u32(&mut pos)?)
    } else {
        None
    };
    let default_group_description_index = if version >= 2 { read_u32(&mut pos)? } else { 0 };
    let entry_count = usize::try_from(read_u32(&mut pos)?)
        .map_err(|_| CencError::malformed(b"sgpd", "entry_count overflows"))?;

    // Each seig entry is at least 20 bytes; reject absurd counts before allocating.
    let max_entries = (body.len() - pos) / 20;
    if entry_count > max_entries {
        return Err(CencError::malformed(
            b"sgpd",
            "entry_count exceeds box payload",
        ));
    }

    let mut entries = Vec::with_capacity(entry_count);
    for _ in 0..entry_count {
        let entry_len = match default_length {
            Some(0) => usize::try_from(read_u32(&mut pos)?)
                .map_err(|_| CencError::malformed(b"sgpd", "description_length overflows"))?,
            Some(len) => usize::try_from(len)
                .map_err(|_| CencError::malformed(b"sgpd", "default_length overflows"))?,
            None => {
                // Version 0 has no explicit entry length: compute from the seig structure.
                let slice = body
                    .get(pos..)
                    .filter(|s| s.len() >= 20)
                    .ok_or_else(|| CencError::malformed(b"sgpd", "v0 seig entry is truncated"))?;
                if slice[2] == 1 && slice[3] == 0 {
                    let iv_len = *slice.get(20).ok_or_else(|| {
                        CencError::malformed(b"sgpd", "v0 seig constant_IV truncated")
                    })?;
                    21 + usize::from(iv_len)
                } else {
                    20
                }
            }
        };
        let entry_end = pos
            .checked_add(entry_len)
            .filter(|&e| e <= body.len())
            .ok_or_else(|| CencError::malformed(b"sgpd", "seig entry exceeds box size"))?;
        let params = parse_cenc_entry(
            data,
            body_start + pos,
            body_start + entry_end,
            true,
            b"sgpd",
        )?;
        entries.push(params);
        pos = entry_end;
    }

    if pos != body.len() {
        return Err(CencError::malformed(
            b"sgpd",
            "unexpected trailing bytes in sgpd",
        ));
    }

    Ok(SeigGroupDescriptions {
        entries,
        default_group_description_index,
    })
}

/// Parse an `sbgp` box whose `grouping_type` is `seig` (ISO/IEC 14496-12 §8.9.2).
pub(crate) fn parse_sbgp_seig(body: &[u8]) -> Result<Vec<SampleGroupRun>, CencError> {
    if body.len() < 12 {
        return Err(CencError::malformed(b"sbgp", "box body is truncated"));
    }
    let version = body[0];
    if version > 1 {
        return Err(CencError::unsupported_box(
            b"sbgp",
            "only sbgp versions 0 and 1 are defined",
        ));
    }
    if &body[4..8] != b"seig" {
        return Err(CencError::malformed(
            b"sbgp",
            "expected grouping_type `seig`",
        ));
    }
    let mut pos = 8usize;
    if version == 1 {
        // grouping_type_parameter (4 bytes)
        pos = pos
            .checked_add(4)
            .filter(|&e| e <= body.len())
            .ok_or_else(|| CencError::malformed(b"sbgp", "missing grouping_type_parameter"))?;
    }
    let count_end = pos
        .checked_add(4)
        .filter(|&e| e <= body.len())
        .ok_or_else(|| CencError::malformed(b"sbgp", "missing entry_count"))?;
    let entry_count = usize::try_from(u32::from_be_bytes([
        body[pos],
        body[pos + 1],
        body[pos + 2],
        body[pos + 3],
    ]))
    .map_err(|_| CencError::malformed(b"sbgp", "entry_count overflows"))?;
    pos = count_end;

    let table_len = entry_count
        .checked_mul(8)
        .filter(|&n| pos.checked_add(n) == Some(body.len()))
        .ok_or_else(|| CencError::malformed(b"sbgp", "entry table length mismatches box size"))?;
    let mut runs = Vec::with_capacity(entry_count);
    for chunk in body[pos..pos + table_len].as_chunks::<8>().0 {
        let sample_count = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        let group_description_index = u32::from_be_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
        runs.push(SampleGroupRun {
            sample_count,
            group_description_index,
        });
    }
    Ok(runs)
}
