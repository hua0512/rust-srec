//! Common Encryption (CENC / ISO/IEC 23001-7) DRM configuration and key
//! resolution for MPEG-DASH and HLS fMP4 streams.
//!
//! By default, [`DrmConfig`] has no [`KeyProvider`], and protected streams fail
//! with [`DownloadError::Unsupported`]. Supply a [`StaticKeyProvider`] (from
//! `KID:KEY` hex pairs or a key file) or a custom [`KeyProvider`] implementation
//! to decrypt `cenc`, `cbc1`, `cens`, and `cbcs` fMP4 tracks natively.

pub(crate) mod cenc_sink;

use std::collections::HashMap;
use std::fmt;
use std::path::Path;
use std::sync::Arc;

use futures::future::BoxFuture;

pub use mp4::cenc::{ContentKey, KeyId, ProtectionScheme, PsshBox, format_kid};

use crate::DownloadError;

/// Manifest-level DRM key entry (e.g. from an HLS `#EXT-X-KEY` tag).
///
/// Multiple entries may be present simultaneously when a playlist advertises
/// several DRM key systems.
#[derive(Clone, PartialEq, Eq)]
pub struct ManifestKey {
    /// Key URI attribute (e.g. `skd://...`, `bili://...`, or `data:...`).
    pub uri: Option<String>,
    /// Key format attribute (`KEYFORMAT`).
    pub key_format: Option<String>,
    /// Parsed 16-byte `KEYID` attribute, when present and non-zero.
    pub key_id: Option<KeyId>,
}

impl fmt::Debug for ManifestKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redacted_uri = self.uri.as_deref().map(crate::redact::redact_url_str);
        f.debug_struct("ManifestKey")
            .field("uri", &redacted_uri)
            .field("key_format", &self.key_format)
            .field("key_id", &self.key_id.as_ref().map(format_kid))
            .finish()
    }
}

/// Context supplied to [`KeyProvider::resolve_key`] when a protected fMP4 track
/// or media segment requires a 16-byte AES-128 content decryption key.
#[derive(Clone)]
pub struct KeyRequest {
    /// 16-byte Key ID (`tenc.default_KID`, `seig.KID`, or manifest `default_KID`).
    pub kid: KeyId,
    /// Protection scheme from `sinf/schm` (`cenc`, `cbc1`, `cens`, `cbcs`), if known.
    pub scheme: Option<ProtectionScheme>,
    /// `pssh` boxes collected from the manifest (`<cenc:pssh>` / HLS `data:` URIs),
    /// initialization segment (`moov`), and media segment (`moof`).
    pub pssh_boxes: Vec<PsshBox>,
    /// Optional `#EXT-X-KEY` URI when decrypting an HLS fMP4 stream (first active tag).
    pub key_uri: Option<String>,
    /// Optional `#EXT-X-KEY` `KEYFORMAT` when decrypting an HLS fMP4 stream (first active tag).
    pub key_format: Option<String>,
    /// All active sample-level DRM key entries advertised by the manifest for
    /// this segment (e.g. multiple `#EXT-X-KEY` tags in multi-DRM HLS playlists).
    pub manifest_keys: Vec<ManifestKey>,
}

impl KeyRequest {
    /// Construct a minimal [`KeyRequest`] for a Key ID with no extra metadata.
    pub fn new(kid: KeyId) -> Self {
        Self {
            kid,
            scheme: None,
            pssh_boxes: Vec::new(),
            key_uri: None,
            key_format: None,
            manifest_keys: Vec::new(),
        }
    }
}

impl fmt::Debug for KeyRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redacted_uri = self.key_uri.as_deref().map(crate::redact::redact_url_str);
        f.debug_struct("KeyRequest")
            .field("kid", &format_kid(&self.kid))
            .field("scheme", &self.scheme)
            .field("pssh_box_count", &self.pssh_boxes.len())
            .field("key_uri", &redacted_uri)
            .field("key_format", &self.key_format)
            .field("manifest_keys", &self.manifest_keys)
            .finish()
    }
}

/// Asynchronous provider of 16-byte AES-128 content decryption keys for CENC
/// (ISO/IEC 23001-7) fMP4 streams.
///
/// Implementations may serve static keys ([`StaticKeyProvider`]), load keys
/// from external storage, or query an authorized key/license service.
pub trait KeyProvider: Send + Sync + fmt::Debug {
    /// Resolve the 16-byte AES-128 content key for `request.kid`.
    ///
    /// Return `Ok(Some(key))` when a key is available, `Ok(None)` when this
    /// provider has no key for `request.kid`, or `Err(DownloadError)` on a
    /// fatal/transport failure.
    fn resolve_key<'a>(
        &'a self,
        request: &'a KeyRequest,
    ) -> BoxFuture<'a, Result<Option<ContentKey>, DownloadError>>;
}

/// Static in-memory mapping of Key IDs to 16-byte AES-128 content keys, plus an
/// optional fallback default key for single-key streams.
#[derive(Clone, Default)]
pub struct StaticKeyProvider {
    keys: HashMap<KeyId, ContentKey>,
    default_key: Option<ContentKey>,
}

impl fmt::Debug for StaticKeyProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut kids: Vec<String> = self.keys.keys().map(format_kid).collect();
        kids.sort();
        f.debug_struct("StaticKeyProvider")
            .field("kids", &kids)
            .field("has_default_key", &self.default_key.is_some())
            .finish()
    }
}

impl StaticKeyProvider {
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert a key for a specific `kid`.
    pub fn insert(&mut self, kid: KeyId, key: ContentKey) {
        self.keys.insert(kid, key);
    }

    /// Set the fallback key used when no explicit KID entry matches (or when a
    /// track uses an all-zero KID).
    pub fn set_default_key(&mut self, key: ContentKey) {
        self.default_key = Some(key);
    }

    /// Builder helper to add a `(kid, key)` pair.
    pub fn with_key(mut self, kid: KeyId, key: ContentKey) -> Self {
        self.insert(kid, key);
        self
    }

    /// Builder helper to set the fallback/default key.
    pub fn with_default_key(mut self, key: ContentKey) -> Self {
        self.set_default_key(key);
        self
    }

    /// Parse and add a single key specification (`KID:KEY`, `*:KEY`, or bare 32-hex `KEY`).
    pub fn add_key_spec(&mut self, spec: &str) -> Result<(), DownloadError> {
        let (kid, key) = parse_key_spec(spec)?;
        match kid {
            Some(kid) => self.insert(kid, key),
            None => self.set_default_key(key),
        }
        Ok(())
    }

    /// Builder helper for [`Self::add_key_spec`].
    pub fn with_key_spec(mut self, spec: &str) -> Result<Self, DownloadError> {
        self.add_key_spec(spec)?;
        Ok(self)
    }

    /// Build a provider from an iterator of `KID:KEY` / `KEY` specifications.
    pub fn from_key_specs<I, S>(specs: I) -> Result<Self, DownloadError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut provider = Self::new();
        for spec in specs {
            provider.add_key_spec(spec.as_ref())?;
        }
        Ok(provider)
    }

    /// Merge all entries from `other` into `self` (entries in `other` overwrite
    /// matching KIDs and the default key if set).
    pub fn extend_from(&mut self, other: Self) {
        self.keys.extend(other.keys);
        if let Some(default_key) = other.default_key {
            self.default_key = Some(default_key);
        }
    }

    /// Load key specifications from a UTF-8 text file (one `KID:KEY` or `KEY`
    /// per line; blank lines and `#` / `//` comments are ignored).
    pub fn from_key_file(path: impl AsRef<Path>) -> Result<Self, DownloadError> {
        let path = path.as_ref();
        let contents =
            std::fs::read_to_string(path).map_err(|source| DownloadError::Configuration {
                reason: format!("failed to read DRM key file `{}`: {source}", path.display()),
            })?;
        parse_key_file_str(&contents).map_err(|err| match err {
            DownloadError::Configuration { reason } => DownloadError::Configuration {
                reason: format!("invalid DRM key file `{}`: {reason}", path.display()),
            },
            other => other,
        })
    }

    /// Total number of configured keys (explicit KID entries plus default key if any).
    pub fn len(&self) -> usize {
        self.keys.len() + usize::from(self.default_key.is_some())
    }

    /// Returns `true` when no keys have been added.
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty() && self.default_key.is_none()
    }
}

impl KeyProvider for StaticKeyProvider {
    fn resolve_key<'a>(
        &'a self,
        request: &'a KeyRequest,
    ) -> BoxFuture<'a, Result<Option<ContentKey>, DownloadError>> {
        let found = self.keys.get(&request.kid).copied().or(self.default_key);
        Box::pin(async move { Ok(found) })
    }
}

/// DRM / CENC decryption configuration attached to [`crate::dash::DashConfig`]
/// and [`crate::hls::HlsConfig`].
#[derive(Clone, Default)]
pub struct DrmConfig {
    /// Provider used to resolve 16-byte AES-128 content decryption keys by KID.
    /// `None` disables DRM decryption and keeps protected streams refused.
    pub key_provider: Option<Arc<dyn KeyProvider>>,
}

impl fmt::Debug for DrmConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DrmConfig")
            .field("enabled", &self.is_enabled())
            .field("key_provider", &self.key_provider)
            .finish()
    }
}

impl DrmConfig {
    /// Disabled DRM configuration (protected streams are refused).
    pub fn disabled() -> Self {
        Self { key_provider: None }
    }

    /// Enable DRM decryption with a custom [`KeyProvider`].
    pub fn with_provider(provider: Arc<dyn KeyProvider>) -> Self {
        Self {
            key_provider: Some(provider),
        }
    }

    /// Enable DRM decryption with a [`StaticKeyProvider`]. An empty provider
    /// leaves DRM disabled.
    pub fn with_static_keys(provider: StaticKeyProvider) -> Self {
        if provider.is_empty() {
            Self::disabled()
        } else {
            Self::with_provider(Arc::new(provider))
        }
    }

    /// Convenience constructor from `KID:KEY` / `KEY` string specs.
    pub fn from_key_specs<I, S>(specs: I) -> Result<Self, DownloadError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        Ok(Self::with_static_keys(StaticKeyProvider::from_key_specs(
            specs,
        )?))
    }

    /// Convenience constructor loading keys from a UTF-8 key file.
    pub fn from_key_file(path: impl AsRef<Path>) -> Result<Self, DownloadError> {
        Ok(Self::with_static_keys(StaticKeyProvider::from_key_file(
            path,
        )?))
    }

    /// Whether a [`KeyProvider`] is configured.
    pub fn is_enabled(&self) -> bool {
        self.key_provider.is_some()
    }
}

/// Parse a 16-byte Key ID from 32 hex digits (optional `0x` prefix and/or UUID
/// hyphens are accepted).
pub fn parse_key_id(input: &str) -> Result<KeyId, DownloadError> {
    let trimmed = input.trim();
    let stripped = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    let hex_digits: String = stripped.chars().filter(|&c| c != '-').collect();
    parse_hex_16(&hex_digits).ok_or_else(|| DownloadError::Configuration {
        reason: "DRM Key ID must be 32 hexadecimal characters (hyphens and 0x prefix allowed)"
            .to_owned(),
    })
}

/// Parse a `KID:KEY`, `*:KEY`, or bare 32-hex `KEY` specification.
///
/// Error messages never echo secret key material.
pub fn parse_key_spec(spec: &str) -> Result<(Option<KeyId>, ContentKey), DownloadError> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err(DownloadError::Configuration {
            reason: "DRM key specification must not be empty".to_owned(),
        });
    }
    if let Some((kid_part, key_part)) = trimmed.split_once(':') {
        let kid_trimmed = kid_part.trim();
        let kid = if kid_trimmed == "*" {
            None
        } else {
            let parsed = parse_key_id(kid_trimmed)?;
            if parsed == [0u8; 16] {
                None
            } else {
                Some(parsed)
            }
        };
        let key = parse_content_key(key_part)?;
        Ok((kid, key))
    } else {
        let key = parse_content_key(trimmed)?;
        Ok((None, key))
    }
}

/// Parse key specifications from the text contents of a key file.
///
/// Supports one `KID:KEY` or bare `KEY` per line, blank lines, `#` / `//`
/// comments, and an optional leading `--key ` prefix per line.
pub fn parse_key_file_str(contents: &str) -> Result<StaticKeyProvider, DownloadError> {
    let mut provider = StaticKeyProvider::new();
    for (idx, raw_line) in contents.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        // Strip inline `#` comment when preceded by whitespace.
        let line = line
            .split_once(" #")
            .or_else(|| line.split_once("\t#"))
            .map_or(line, |(before, _)| before.trim());
        let spec = line
            .strip_prefix("--key")
            .and_then(|rest| rest.strip_prefix([' ', '\t', '=']))
            .map_or(line, str::trim);
        provider.add_key_spec(spec).map_err(|err| match err {
            DownloadError::Configuration { reason } => DownloadError::Configuration {
                reason: format!("line {}: {reason}", idx + 1),
            },
            other => other,
        })?;
    }
    Ok(provider)
}

fn parse_content_key(input: &str) -> Result<ContentKey, DownloadError> {
    let trimmed = input.trim();
    let stripped = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    parse_hex_16(stripped).ok_or_else(|| DownloadError::Configuration {
        reason: "DRM decryption key must be 32 hexadecimal characters (16 bytes)".to_owned(),
    })
}

fn parse_hex_16(hex: &str) -> Option<[u8; 16]> {
    if hex.len() != 32 || !hex.is_ascii() {
        return None;
    }
    let bytes = hex.as_bytes();
    let mut out = [0u8; 16];
    for (i, slot) in out.iter_mut().enumerate() {
        let hi = hex_nibble(bytes[i * 2])?;
        let lo = hex_nibble(bytes[i * 2 + 1])?;
        *slot = (hi << 4) | lo;
    }
    Some(out)
}

#[inline]
fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_key_spec_variants_and_redaction() {
        let (kid, key) =
            parse_key_spec("10111213-1415-1617-1819-1a1b1c1d1e1f:00112233445566778899aabbccddeeff")
                .unwrap();
        assert_eq!(
            kid,
            Some([
                0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x1b, 0x1c, 0x1d,
                0x1e, 0x1f
            ])
        );
        assert_eq!(
            key,
            [
                0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd,
                0xee, 0xff
            ]
        );

        // Bare key and wildcard both produce a default key.
        let (kid_bare, key_bare) = parse_key_spec("00112233445566778899AABBCCDDEEFF").unwrap();
        assert_eq!(kid_bare, None);
        assert_eq!(key_bare, key);
        assert_eq!(
            parse_key_spec("*:00112233445566778899aabbccddeeff").unwrap(),
            (None, key)
        );
        assert_eq!(
            parse_key_spec("00000000000000000000000000000000:00112233445566778899aabbccddeeff")
                .unwrap(),
            (None, key)
        );

        // Debug output and error messages must never expose key bytes.
        let secret = "deadbeefcafebabe0123456789abcdef";
        let provider = StaticKeyProvider::from_key_specs([format!(
            "101112131415161718191a1b1c1d1e1f:{secret}"
        )])
        .unwrap();
        let dbg = format!("{provider:?}");
        assert!(!dbg.contains(secret), "{dbg}");
        assert!(dbg.contains("101112131415161718191a1b1c1d1e1f"), "{dbg}");

        let err = parse_key_spec("101112131415161718191a1b1c1d1e1f:supersecretinvalidkey")
            .unwrap_err()
            .to_string();
        assert!(!err.contains("supersecretinvalidkey"), "{err}");

        // KeyRequest Debug must format KID as hex and redact key_uri query tokens.
        let mut req = KeyRequest::new([
            0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x1b, 0x1c, 0x1d,
            0x1e, 0x1f,
        ]);
        req.key_uri = Some("https://keys.example.com/license?token=topsecret123".to_owned());
        let req_dbg = format!("{req:?}");
        assert!(
            req_dbg.contains("101112131415161718191a1b1c1d1e1f"),
            "{req_dbg}"
        );
        assert!(!req_dbg.contains("topsecret123"), "{req_dbg}");
    }

    #[test]
    fn parse_key_file_handles_comments_blank_lines_and_cli_prefix() {
        let content = "\
# Widevine keys
// comment line

10111213-1415-1617-1819-1a1b1c1d1e1f:00112233445566778899aabbccddeeff # video
--key 202122232425262728292a2b2c2d2e2f:fedcba98765432100123456789abcdef
*:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
";
        let provider = parse_key_file_str(content).unwrap();
        assert_eq!(provider.len(), 3);
    }
}
