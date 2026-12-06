//! ISO/IEC 23001-7 Common Encryption (CENC) inspection and decryption for
//! fragmented MP4 (ISOBMFF) initialization and media segments.
//!
//! Supports all four standard protection schemes defined by ISO/IEC 23001-7
//! (3rd edition and later):
//! - `cenc`: AES-128-CTR full-sample and subsample encryption (§10.1)
//! - `cbc1`: AES-128-CBC full-sample and subsample encryption (§10.2)
//! - `cens`: AES-128-CTR pattern encryption (§10.3)
//! - `cbcs`: AES-128-CBC pattern encryption with optional constant IV (§10.4)
//!
//! Decryption produces standard clear ISOBMFF boxes:
//! 1. [`decrypt_init`] parses `moov` protection metadata (`sinf`/`frma`/`schm`/`tenc`,
//!    `stbl` `sgpd`/`sbgp` `seig` sample groups, and `pssh` boxes) and rewrites
//!    protected sample entries (`encv`/`enca`/...) back to their original FourCCs
//!    with protection boxes removed.
//! 2. For two-phase callers (such as async key providers), [`prepare_media_segment`]
//!    (or [`PreparedMediaSegment::parse`]) parses a media segment's `moof` headers
//!    once to expose [`PreparedMediaSegment::key_info`] and
//!    [`PreparedMediaSegment::needs_decryption`], then [`PreparedMediaSegment::decrypt`]
//!    rewrites and decrypts without re-parsing `moof`.
//! 3. For one-shot callers, [`inspect_media_segment`] and [`decrypt_media_segment`]
//!    provide stateless wrappers over the same parser and decryptor.

mod cipher;
mod init;
mod media;
mod seig;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use bytes::Bytes;

use crate::FourCc;
use crate::box_utils::box_at;

pub use init::{decrypt_init, inspect_init};
pub use media::{
    PreparedMediaSegment, decrypt_media_segment, inspect_media_segment, prepare_media_segment,
};

/// 16-byte Common Encryption Key ID (ISO/IEC 23001-7 §8.2).
pub type KeyId = [u8; 16];

/// 16-byte AES-128 content decryption key.
pub type ContentKey = [u8; 16];

/// Format a 16-byte Key ID as 32 lowercase hexadecimal characters.
pub fn format_kid(kid: &KeyId) -> String {
    let mut out = String::with_capacity(32);
    for byte in kid {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// ISO/IEC 23001-7 protection scheme (`schm.scheme_type`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProtectionScheme {
    /// AES-128-CTR full-sample or subsample encryption (ISO/IEC 23001-7 §10.1).
    Cenc,
    /// AES-128-CBC full-sample or subsample encryption (ISO/IEC 23001-7 §10.2).
    Cbc1,
    /// AES-128-CTR pattern encryption (ISO/IEC 23001-7 §10.3).
    Cens,
    /// AES-128-CBC pattern encryption (ISO/IEC 23001-7 §10.4).
    Cbcs,
}

impl ProtectionScheme {
    pub fn from_fourcc(fourcc: [u8; 4]) -> Option<Self> {
        match &fourcc {
            b"cenc" => Some(Self::Cenc),
            b"cbc1" => Some(Self::Cbc1),
            b"cens" => Some(Self::Cens),
            b"cbcs" => Some(Self::Cbcs),
            _ => None,
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        if name.eq_ignore_ascii_case("cenc") {
            Some(Self::Cenc)
        } else if name.eq_ignore_ascii_case("cbc1") {
            Some(Self::Cbc1)
        } else if name.eq_ignore_ascii_case("cens") {
            Some(Self::Cens)
        } else if name.eq_ignore_ascii_case("cbcs") {
            Some(Self::Cbcs)
        } else {
            None
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cenc => "cenc",
            Self::Cbc1 => "cbc1",
            Self::Cens => "cens",
            Self::Cbcs => "cbcs",
        }
    }

    pub const fn fourcc(self) -> FourCc {
        match self {
            Self::Cenc => FourCc(*b"cenc"),
            Self::Cbc1 => FourCc(*b"cbc1"),
            Self::Cens => FourCc(*b"cens"),
            Self::Cbcs => FourCc(*b"cbcs"),
        }
    }
}

impl fmt::Display for ProtectionScheme {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Protection System Specific Header box (`pssh`, ISO/IEC 23001-7 §8.1.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PsshBox {
    pub version: u8,
    pub system_id: [u8; 16],
    pub key_ids: Vec<KeyId>,
    pub data: Bytes,
}

/// Parse a standalone complete `pssh` box (header + body), such as one decoded
/// from a DASH `<cenc:pssh>` element or an HLS `data:` key URI.
pub fn parse_pssh_box(data: &Bytes) -> Result<PsshBox, CencError> {
    let view = box_at(data, 0, data.len())
        .ok_or_else(|| CencError::malformed(b"pssh", "truncated or invalid box header"))?;
    if view.fourcc != *b"pssh" || view.end != data.len() {
        return Err(CencError::malformed(
            b"pssh",
            "input is not a single complete pssh box",
        ));
    }
    parse_pssh_body(data, view.body_start, view.body_end)
}

pub(crate) fn parse_pssh_body(
    data: &Bytes,
    body_start: usize,
    body_end: usize,
) -> Result<PsshBox, CencError> {
    let body = data
        .get(body_start..body_end)
        .ok_or_else(|| CencError::malformed(b"pssh", "box body out of bounds"))?;
    let mut pos = 0usize;

    let read_u32 = |buf: &[u8], pos: &mut usize| -> Result<u32, CencError> {
        let end = pos
            .checked_add(4)
            .filter(|&e| e <= buf.len())
            .ok_or_else(|| CencError::malformed(b"pssh", "box body is truncated"))?;
        let val = u32::from_be_bytes([buf[*pos], buf[*pos + 1], buf[*pos + 2], buf[*pos + 3]]);
        *pos = end;
        Ok(val)
    };

    let vf = read_u32(body, &mut pos)?;
    let version = (vf >> 24) as u8;
    if version > 1 {
        return Err(CencError::unsupported_box(
            b"pssh",
            "only pssh versions 0 and 1 are defined",
        ));
    }

    let sys_end = pos
        .checked_add(16)
        .filter(|&e| e <= body.len())
        .ok_or_else(|| CencError::malformed(b"pssh", "missing SystemID"))?;
    let mut system_id = [0u8; 16];
    system_id.copy_from_slice(&body[pos..sys_end]);
    pos = sys_end;

    let mut key_ids = Vec::new();
    if version == 1 {
        let kid_count = usize::try_from(read_u32(body, &mut pos)?)
            .map_err(|_| CencError::malformed(b"pssh", "KID count overflows"))?;
        let kids_bytes = kid_count
            .checked_mul(16)
            .filter(|&n| pos.checked_add(n).is_some_and(|e| e <= body.len()))
            .ok_or_else(|| CencError::malformed(b"pssh", "KID list exceeds pssh box"))?;
        key_ids.reserve(kid_count);
        for chunk in body[pos..pos + kids_bytes].as_chunks::<16>().0 {
            key_ids.push(*chunk);
        }
        pos += kids_bytes;
    }

    let data_size = usize::try_from(read_u32(body, &mut pos)?)
        .map_err(|_| CencError::malformed(b"pssh", "data size overflows"))?;
    let data_end = pos
        .checked_add(data_size)
        .filter(|&e| e == body.len())
        .ok_or_else(|| CencError::malformed(b"pssh", "pssh data length mismatches box size"))?;

    Ok(PsshBox {
        version,
        system_id,
        key_ids,
        data: data.slice(body_start + pos..body_start + data_end),
    })
}

/// Constant initialization vector from `tenc` or `seig` (ISO/IEC 23001-7 §6, §8.2).
///
/// The specification restricts `constant_IV_size` to strictly 8 or 16 bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConstantIv {
    Iv8([u8; 8]),
    Iv16([u8; 16]),
}

impl ConstantIv {
    /// Construct a [`ConstantIv`] from an 8-byte or 16-byte slice.
    pub fn from_slice(bytes: &[u8]) -> Option<Self> {
        match bytes.len() {
            8 => {
                let mut iv = [0u8; 8];
                iv.copy_from_slice(bytes);
                Some(Self::Iv8(iv))
            }
            16 => {
                let mut iv = [0u8; 16];
                iv.copy_from_slice(bytes);
                Some(Self::Iv16(iv))
            }
            _ => None,
        }
    }

    /// View the raw 8-byte or 16-byte IV slice.
    pub fn as_slice(&self) -> &[u8] {
        match self {
            Self::Iv8(iv) => iv,
            Self::Iv16(iv) => iv,
        }
    }

    /// Expand to a 16-byte initial block (8-byte IVs occupy the upper 64 bits
    /// with a zero lower counter, per ISO/IEC 23001-7 §9.2).
    pub const fn to_block(self) -> [u8; 16] {
        match self {
            Self::Iv8(iv) => [
                iv[0], iv[1], iv[2], iv[3], iv[4], iv[5], iv[6], iv[7], 0, 0, 0, 0, 0, 0, 0, 0,
            ],
            Self::Iv16(iv) => iv,
        }
    }
}

/// Track-default (`tenc`, §8.2) or sample-group (`seig`, §6) encryption parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncryptionParams {
    pub is_protected: bool,
    pub per_sample_iv_size: u8,
    pub kid: KeyId,
    pub crypt_byte_block: u8,
    pub skip_byte_block: u8,
    pub constant_iv: Option<ConstantIv>,
}

/// Protection metadata extracted from a protected `stsd` sample entry's `sinf` box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SampleEntryEncryption {
    /// Original unencrypted sample entry type from `frma` (e.g. `avc1`, `mp4a`).
    pub original_format: FourCc,
    /// Protection scheme from `schm` (`cenc`, `cbc1`, `cens`, `cbcs`).
    pub scheme: ProtectionScheme,
    /// Track encryption defaults from `schi/tenc`.
    pub default_params: EncryptionParams,
}

/// Protection metadata and defaults for one track in `moov`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackEncryptionInfo {
    pub track_id: u32,
    /// From `mvex/trex` (1-based; defaults to 1 if `trex` is absent).
    pub default_sample_description_index: u32,
    /// From `mvex/trex` (0 if `trex` is absent).
    pub default_sample_size: u32,
    /// One entry per `stsd` sample description (index `i` corresponds to 1-based
    /// `sample_description_index == i + 1`). `None` means that sample entry is clear.
    pub sample_entries: Vec<Option<SampleEntryEncryption>>,
    /// Track-level `stbl/sgpd(seig)` entries (1-based indices `1..=len`).
    pub seig_entries: Vec<EncryptionParams>,
    /// Track-level `sgpd(seig)` v2 `default_sample_description_index` (0 if none).
    pub default_seig_index: u32,
}

impl TrackEncryptionInfo {
    pub fn sample_entry(&self, sample_description_index: u32) -> Option<&SampleEntryEncryption> {
        let idx = sample_description_index.checked_sub(1)? as usize;
        self.sample_entries.get(idx)?.as_ref()
    }

    pub fn is_encrypted(&self) -> bool {
        self.sample_entries.iter().any(Option::is_some)
    }
}

/// Protection metadata extracted from an initialization segment (`moov`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitEncryptionInfo {
    /// `true` if any track has a protected sample entry or `moov` contains `pssh` boxes.
    pub is_encrypted: bool,
    /// All `pssh` boxes found in `moov` (or at top level).
    pub pssh_boxes: Vec<PsshBox>,
    /// Per-track metadata.
    pub tracks: Vec<TrackEncryptionInfo>,
    /// Distinct non-zero Key IDs discovered in `tenc`, `stbl/sgpd(seig)`, and `pssh`.
    pub key_ids: Vec<KeyId>,
}

impl InitEncryptionInfo {
    pub fn track(&self, track_id: u32) -> Option<&TrackEncryptionInfo> {
        self.tracks.iter().find(|t| t.track_id == track_id)
    }
}

/// Result of [`decrypt_init`]: clear initialization bytes plus parsed protection metadata.
#[derive(Debug, Clone)]
pub struct DecryptedInit {
    /// Clear initialization segment (`ftyp` + rewritten `moov`).
    pub data: Bytes,
    /// Encryption metadata required to decrypt subsequent media segments.
    pub info: InitEncryptionInfo,
}

/// Key IDs and protection metadata discovered by scanning a media segment (`moof`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaKeyInfo {
    /// Distinct Key IDs actually required to decrypt protected samples in this segment.
    pub required_kids: Vec<KeyId>,
    /// Any `pssh` boxes present in the segment's `moof` boxes.
    pub pssh_boxes: Vec<PsshBox>,
    /// Distinct protection schemes used by encrypted track fragments in this segment.
    pub schemes: Vec<ProtectionScheme>,
}

/// Synchronous content-key lookup used by [`decrypt_media_segment`] and
/// [`PreparedMediaSegment::decrypt`].
pub trait KeyLookup {
    fn key_for(&self, kid: &KeyId) -> Option<ContentKey>;
}

impl KeyLookup for HashMap<KeyId, ContentKey> {
    fn key_for(&self, kid: &KeyId) -> Option<ContentKey> {
        self.get(kid).copied()
    }
}

impl KeyLookup for BTreeMap<KeyId, ContentKey> {
    fn key_for(&self, kid: &KeyId) -> Option<ContentKey> {
        self.get(kid).copied()
    }
}

impl KeyLookup for [(KeyId, ContentKey)] {
    fn key_for(&self, kid: &KeyId) -> Option<ContentKey> {
        self.iter()
            .find_map(|(entry_kid, key)| (entry_kid == kid).then_some(*key))
    }
}

impl KeyLookup for Vec<(KeyId, ContentKey)> {
    fn key_for(&self, kid: &KeyId) -> Option<ContentKey> {
        self.as_slice().key_for(kid)
    }
}

impl KeyLookup for (KeyId, ContentKey) {
    fn key_for(&self, kid: &KeyId) -> Option<ContentKey> {
        (&self.0 == kid).then_some(self.1)
    }
}

impl<T: KeyLookup + ?Sized> KeyLookup for &T {
    fn key_for(&self, kid: &KeyId) -> Option<ContentKey> {
        (**self).key_for(kid)
    }
}

/// Why CENC inspection or decryption failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CencError {
    #[error("malformed `{fourcc}` box: {reason}")]
    Malformed {
        fourcc: FourCc,
        reason: &'static str,
    },

    #[error("unsupported CENC protection scheme `{scheme}`")]
    UnsupportedScheme { scheme: FourCc },

    #[error("unsupported protection format (`{fourcc}`)")]
    UnsupportedProtection { fourcc: FourCc },

    #[error("unsupported `{fourcc}` box: {reason}")]
    UnsupportedBox {
        fourcc: FourCc,
        reason: &'static str,
    },

    #[error("missing decryption key for KID {}", format_kid(.kid))]
    MissingKey { kid: KeyId },

    #[error("{0} overflows its field")]
    Overflow(&'static str),
}

impl CencError {
    pub(crate) fn malformed(fourcc: &[u8; 4], reason: &'static str) -> Self {
        Self::Malformed {
            fourcc: FourCc(*fourcc),
            reason,
        }
    }

    pub(crate) fn unsupported_box(fourcc: &[u8; 4], reason: &'static str) -> Self {
        Self::UnsupportedBox {
            fourcc: FourCc(*fourcc),
            reason,
        }
    }
}
