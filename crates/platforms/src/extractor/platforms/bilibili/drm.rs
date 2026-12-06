//! Bilibili live DRM (BiliDRM) key negotiation and metadata.
//!
//! Implements the SPC/CKC/TLLV license exchange protocol used by Bilibili's
//! DRM-protected HLS fMP4 (`cbcs`) live streams using pure-Rust cryptographic
//! primitives (`aes`, `sha1`, `num-bigint`, `rand`).
//!
//! Protocol overview:
//! - **SPC** (Server Playback Context, fixed 240 bytes, big-endian):
//!   - `[0..8)`     ASCII `"bilibili"`
//!   - `[8..12)`    u32 version = `1`
//!   - `[12..16)`   u32 reserved = `0`
//!   - `[16..24)`   u64 Unix timestamp (seconds)
//!   - `[24..40)`   16-byte CSPRNG nonce (also used as CBC IV for the tail)
//!   - `[40..168)`  128-byte RSA-1024 OAEP(SHA-1) encryption of the 16-byte session key
//!   - `[168..188)` 20-byte SHA-1 digest of the raw server certificate bytes
//!   - `[188..192)` u32 payload length = `48`
//!   - `[192..240)` AES-128-CBC(key=session_key, iv=nonce) no-pad encryption of
//!     `contentKeyCtx` (48 bytes):
//!     - `[0..8)`   magic `1B F7 F5 3F 5D 5D 5A 1F`
//!     - `[8..16)`  u32 `32`, u32 `32`
//!     - `[16..32)` AES-128-ECB(session_key, kid_ascii[0..16])
//!     - `[32..48)` kid_ascii[16..32] (plaintext)
//! - **CKC** (Content Key Context, 36-byte header + payload, big-endian):
//!   - `[0..4)`     u32 version = `1`
//!   - `[4..16)`    reserved / container tag (ignored)
//!   - `[16..32)`   16-byte CBC IV
//!   - `[32..36)`   u32 payload length (`36 + payload_len == total_len`, non-zero)
//!   - `[36..)`     AES-128-CBC(key=session_key, iv=header_iv) no-pad stream of TLLV
//!     entries `[8B tag][4B lenA][4B lenB][lenA bytes value]`.
//!   - Magic tag `0x58B3_8165_AF0E_3D5A` must appear exactly once with at least
//!     32 usable bytes; its value holds
//!     `[16B iv][16B AES-128-ECB(session_key, content_key)]`.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aes::{Aes128Dec, Aes128Enc};
use base64::Engine as _;
use cipher::{Block, BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};
use num_bigint::BigUint;
use parking_lot::Mutex;
use rand::RngExt;
use reqwest::header::{CONTENT_TYPE, COOKIE, HeaderValue, LOCATION, ORIGIN, REFERER, RETRY_AFTER};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use tokio::net::lookup_host;
use tokio::sync::OnceCell;
use tracing::debug;
use url::{Host, Url};

use super::cookie_utils::strip_refresh_token;
use crate::extractor::default::create_client_builder;
use crate::proxy::ProxyTarget;

/// Key under `StreamInfo.extras` storing [`BiliDrmStreamInfo`].
pub const BILI_DRM_EXTRAS_KEY: &str = "bili_drm";

const SPC_MAGIC: [u8; 8] = *b"bilibili";
const CONTENT_KEY_CTX_MAGIC: [u8; 8] = [0x1b, 0xf7, 0xf5, 0x3f, 0x5d, 0x5d, 0x5a, 0x1f];
const CKC_MAGIC_TAG: u64 = 0x58b3_8165_af0e_3d5a;

const SPC_VERSION: u32 = 1;
const CKC_VERSION: u32 = 1;
const SPC_HEADER_SIZE: usize = 192;
const CONTENT_KEY_CTX_SIZE: usize = 48;
const SPC_TOTAL_SIZE: usize = SPC_HEADER_SIZE + CONTENT_KEY_CTX_SIZE;
const CKC_HEADER_SIZE: usize = 36;
const TLLV_HEADER_SIZE: usize = 16;
const CKC_MAGIC_VALUE_MIN_SIZE: usize = 32;
const RSA_1024_BYTES: usize = 128;
const SHA1_LEN: usize = 20;
const MAX_CERT_SIZE: usize = 10 * 1024;
const MAX_LICENSE_RESPONSE_SIZE: usize = 64 * 1024;
const MAX_CERT_REDIRECTS: usize = 3;
const DRM_CLIENT_CACHE_CAPACITY: usize = 16;

const CERT_FETCH_TIMEOUT: Duration = Duration::from_secs(10);
const LICENSE_FETCH_TIMEOUT: Duration = Duration::from_secs(15);
const LICENSE_MAX_ATTEMPTS: usize = 3;
const LICENSE_RETRY_BASE_DELAY: Duration = Duration::from_millis(500);
const DEFAULT_RATE_LIMIT_RETRY: Duration = Duration::from_secs(60);
const MAX_RATE_LIMIT_RETRY: Duration = Duration::from_secs(300);

const LIVE_REFERER: &str = "https://live.bilibili.com/";
const LIVE_ORIGIN: &str = "https://live.bilibili.com";

/// Precomputed `SHA-1(b"")` (`lHash` for RSAES-OAEP with empty label).
const SHA1_EMPTY_LABEL: [u8; SHA1_LEN] = [
    0xda, 0x39, 0xa3, 0xee, 0x5e, 0x6b, 0x4b, 0x0d, 0x32, 0x55, 0xbf, 0xef, 0x95, 0x60, 0x18, 0x90,
    0xaf, 0xd8, 0x07, 0x09,
];

/// DER-encoded OID `1.2.840.113549.1.1.1` (`rsaEncryption`).
const OID_RSA_ENCRYPTION: [u8; 9] = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];

/// Metadata attached to a Bilibili DRM stream candidate so the download layer
/// can negotiate content keys with BiliDRM without re-querying playinfo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BiliDrmStreamInfo {
    pub license_url: String,
    pub certificate_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drm_uri: Option<String>,
}

impl BiliDrmStreamInfo {
    /// Extract [`BiliDrmStreamInfo`] from `StreamInfo.extras`, if present and valid.
    pub fn from_stream_extras(extras: Option<&serde_json::Value>) -> Option<Self> {
        let value = extras?.get(BILI_DRM_EXTRAS_KEY)?;
        let info = Self::deserialize(value).ok()?;
        if info.license_url.is_empty() || info.certificate_url.is_empty() {
            return None;
        }
        Some(info)
    }
}

/// Extract a 16-byte Key ID from a `bili://<32-hex>` manifest URI.
///
/// Returns `None` for non-`bili://` URIs, malformed hex, or an all-zero KID.
pub fn parse_bili_uri_kid(uri: &str) -> Option<[u8; 16]> {
    let rest = uri.trim().strip_prefix("bili://")?;
    let host_part = rest.split(['/', '?', '#']).next()?;
    let bytes = host_part.as_bytes();
    if bytes.len() != 32 {
        return None;
    }
    let mut kid = [0u8; 16];
    for (slot, pair) in kid.iter_mut().zip(bytes.as_chunks::<2>().0) {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        *slot = (hi << 4) | lo;
    }
    (kid != [0u8; 16]).then_some(kid)
}

/// Decrypted content key and IV extracted from a BiliDRM CKC response.
#[derive(Clone, PartialEq, Eq)]
pub struct CkcKey {
    pub iv: [u8; 16],
    pub key: [u8; 16],
}

impl fmt::Debug for CkcKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CkcKey")
            .field("iv", &"<redacted>")
            .field("key", &"<redacted>")
            .finish()
    }
}

/// Errors produced by BiliDRM key negotiation and protocol handling.
#[derive(Debug, thiserror::Error)]
pub enum BiliDrmError {
    #[error("unsafe BiliDRM URL: {reason}")]
    UnsafeUrl { reason: String },

    #[error("invalid BiliDRM certificate: {reason}")]
    InvalidCertificate { reason: String },

    #[error("BiliDRM protocol error: {reason}")]
    Protocol { reason: String },

    #[error("BiliDRM license unauthorized (status {status}): {message}")]
    Unauthorized { status: u16, message: String },

    #[error("BiliDRM license rate limited (status {status})")]
    RateLimited { status: u16, retry_after: Duration },

    #[error("BiliDRM license rejected (status {status:?}): {message}")]
    LicenseRejected {
        status: Option<i64>,
        message: String,
    },

    #[error("BiliDRM request timed out: {reason}")]
    Timeout { reason: String },

    #[error("BiliDRM network error: {reason}")]
    Network { reason: String },
}

impl BiliDrmError {
    fn is_retryable(&self) -> bool {
        matches!(self, Self::Timeout { .. } | Self::Network { .. })
    }
}

/// Pre-parsed RSA-1024 public key and SHA-1 digest of a BiliDRM certificate.
///
/// Parsing once and caching avoids repeating PEM decoding, DER parsing, and
/// SHA-1 hashing across key rotations.
#[derive(Clone)]
pub struct ParsedCertificate {
    n: BigUint,
    e: BigUint,
    sha1_digest: [u8; SHA1_LEN],
}

impl fmt::Debug for ParsedCertificate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ParsedCertificate")
            .field("modulus_bits", &self.n.bits())
            .finish()
    }
}

impl ParsedCertificate {
    /// Parse a BiliDRM certificate (PEM SPKI, PEM PKCS#1, or raw DER) and
    /// precompute its SHA-1 digest.
    pub fn from_bytes(cert_bytes: &[u8]) -> Result<Self, BiliDrmError> {
        if cert_bytes.is_empty() {
            return Err(BiliDrmError::InvalidCertificate {
                reason: "certificate is empty".to_owned(),
            });
        }
        if cert_bytes.len() > MAX_CERT_SIZE {
            return Err(BiliDrmError::InvalidCertificate {
                reason: format!("certificate exceeds {MAX_CERT_SIZE} bytes"),
            });
        }

        let sha1_digest: [u8; SHA1_LEN] = Sha1::digest(cert_bytes).into();
        let der_owned = extract_pem_der(cert_bytes)?;
        let der = der_owned.as_deref().unwrap_or(cert_bytes);

        let (n, e) = parse_rsa_public_key_der(der)?;
        let n_bytes = n.to_bytes_be();
        if n_bytes.len() != RSA_1024_BYTES || n_bytes[0] == 0 {
            return Err(BiliDrmError::InvalidCertificate {
                reason: format!(
                    "expected 1024-bit RSA modulus ({RSA_1024_BYTES} bytes), got {} bytes",
                    n_bytes.len()
                ),
            });
        }
        if e < BigUint::from(3u32) || !e.bit(0) {
            return Err(BiliDrmError::InvalidCertificate {
                reason: "RSA public exponent must be an odd integer >= 3".to_owned(),
            });
        }

        Ok(Self { n, e, sha1_digest })
    }
}

/// Build a 240-byte base64-encoded BiliDRM SPC request using a pre-parsed certificate.
///
/// `kid` is the 16-byte Key ID (formatted internally as 32 lowercase ASCII hex bytes).
/// `aes_key` is the 16-byte session wrapping key (typically 16 ASCII hex bytes).
pub fn gen_spc(
    kid: &[u8; 16],
    aes_key: &[u8; 16],
    cert: &ParsedCertificate,
) -> Result<String, BiliDrmError> {
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let mut rng = rand::rng();
    let mut nonce = [0u8; 16];
    let mut oaep_seed = [0u8; SHA1_LEN];
    rng.fill(&mut nonce);
    rng.fill(&mut oaep_seed);
    gen_spc_deterministic(kid, aes_key, cert, now_secs, nonce, oaep_seed)
}

/// Deterministic SPC builder taking explicit timestamp, nonce, and OAEP seed.
fn gen_spc_deterministic(
    kid: &[u8; 16],
    aes_key: &[u8; 16],
    cert: &ParsedCertificate,
    now_secs: u64,
    nonce: [u8; 16],
    oaep_seed: [u8; SHA1_LEN],
) -> Result<String, BiliDrmError> {
    let wrapped = rsa_oaep_sha1_encrypt(cert, aes_key, oaep_seed)?;
    let kid_ascii = encode_lower_hex_16(kid);

    let enc = Aes128Enc::new(aes_key.into());

    // Build 48-byte contentKeyCtx on the stack.
    let mut ctx = [0u8; CONTENT_KEY_CTX_SIZE];
    ctx[0..8].copy_from_slice(&CONTENT_KEY_CTX_MAGIC);
    ctx[8..12].copy_from_slice(&32u32.to_be_bytes());
    ctx[12..16].copy_from_slice(&32u32.to_be_bytes());

    let mut first_half: Block<Aes128Enc> = [0u8; 16].into();
    first_half.copy_from_slice(&kid_ascii[0..16]);
    enc.encrypt_block(&mut first_half);
    ctx[16..32].copy_from_slice(&first_half);
    ctx[32..48].copy_from_slice(&kid_ascii[16..32]);

    aes_cbc_encrypt_in_place(&enc, &nonce, &mut ctx);

    let mut spc = [0u8; SPC_TOTAL_SIZE];
    spc[0..8].copy_from_slice(&SPC_MAGIC);
    spc[8..12].copy_from_slice(&SPC_VERSION.to_be_bytes());
    spc[12..16].copy_from_slice(&0u32.to_be_bytes());
    spc[16..24].copy_from_slice(&now_secs.to_be_bytes());
    spc[24..40].copy_from_slice(&nonce);
    spc[40..168].copy_from_slice(&wrapped);
    spc[168..188].copy_from_slice(&cert.sha1_digest);
    spc[188..192].copy_from_slice(&(CONTENT_KEY_CTX_SIZE as u32).to_be_bytes());
    spc[SPC_HEADER_SIZE..SPC_TOTAL_SIZE].copy_from_slice(&ctx);

    Ok(base64::engine::general_purpose::STANDARD.encode(spc))
}

/// Parse a raw BiliDRM CKC binary payload and extract the 16-byte content key and IV.
pub fn parse_ckc(ckc: &[u8], aes_key: &[u8; 16]) -> Result<CkcKey, BiliDrmError> {
    if ckc.len() < CKC_HEADER_SIZE {
        return Err(BiliDrmError::Protocol {
            reason: format!(
                "CKC buffer too short ({} bytes, minimum {CKC_HEADER_SIZE})",
                ckc.len()
            ),
        });
    }

    let version = u32::from_be_bytes([ckc[0], ckc[1], ckc[2], ckc[3]]);
    if version != CKC_VERSION {
        return Err(BiliDrmError::Protocol {
            reason: format!("unsupported CKC version {version}"),
        });
    }

    let mut header_iv = [0u8; 16];
    header_iv.copy_from_slice(&ckc[16..32]);

    let payload_len = u32::from_be_bytes([ckc[32], ckc[33], ckc[34], ckc[35]]) as usize;
    if payload_len == 0 {
        return Err(BiliDrmError::Protocol {
            reason: "CKC payload length is zero".to_owned(),
        });
    }
    if CKC_HEADER_SIZE.checked_add(payload_len) != Some(ckc.len()) {
        return Err(BiliDrmError::Protocol {
            reason: format!(
                "CKC length mismatch: header declares {payload_len} payload bytes, buffer has {}",
                ckc.len() - CKC_HEADER_SIZE
            ),
        });
    }

    let dec = Aes128Dec::new(aes_key.into());
    let plain = aes_cbc_decrypt_no_pad(&dec, &header_iv, &ckc[CKC_HEADER_SIZE..]);

    let mut offset = 0usize;
    let mut magic_value: Option<[u8; CKC_MAGIC_VALUE_MIN_SIZE]> = None;

    while offset < plain.len() {
        let Some(value_start) = offset.checked_add(TLLV_HEADER_SIZE) else {
            return Err(BiliDrmError::Protocol {
                reason: "TLLV offset overflow".to_owned(),
            });
        };
        if value_start > plain.len() {
            return Err(BiliDrmError::Protocol {
                reason: format!("truncated TLLV header at offset {offset}"),
            });
        }

        let tag = u64::from_be_bytes([
            plain[offset],
            plain[offset + 1],
            plain[offset + 2],
            plain[offset + 3],
            plain[offset + 4],
            plain[offset + 5],
            plain[offset + 6],
            plain[offset + 7],
        ]);
        let len_a = u32::from_be_bytes([
            plain[offset + 8],
            plain[offset + 9],
            plain[offset + 10],
            plain[offset + 11],
        ]) as usize;
        let len_b = u32::from_be_bytes([
            plain[offset + 12],
            plain[offset + 13],
            plain[offset + 14],
            plain[offset + 15],
        ]) as usize;

        if len_a == 0 {
            return Err(BiliDrmError::Protocol {
                reason: format!("zero-length TLLV entry at offset {offset}"),
            });
        }
        if len_b > len_a {
            return Err(BiliDrmError::Protocol {
                reason: format!(
                    "TLLV declared usable length {len_b} exceeds entry length {len_a} at offset {offset}"
                ),
            });
        }
        let Some(next_offset) = value_start.checked_add(len_a) else {
            return Err(BiliDrmError::Protocol {
                reason: "TLLV length overflow".to_owned(),
            });
        };
        if next_offset > plain.len() {
            return Err(BiliDrmError::Protocol {
                reason: format!("truncated TLLV value at offset {offset}"),
            });
        }

        if tag == CKC_MAGIC_TAG {
            if magic_value.is_some() {
                return Err(BiliDrmError::Protocol {
                    reason: "duplicate content key TLLV tag in CKC".to_owned(),
                });
            }
            if len_b < CKC_MAGIC_VALUE_MIN_SIZE {
                return Err(BiliDrmError::Protocol {
                    reason: format!(
                        "content key TLLV payload too short ({len_b} bytes, minimum {CKC_MAGIC_VALUE_MIN_SIZE})"
                    ),
                });
            }
            let mut buf = [0u8; CKC_MAGIC_VALUE_MIN_SIZE];
            buf.copy_from_slice(&plain[value_start..value_start + CKC_MAGIC_VALUE_MIN_SIZE]);
            magic_value = Some(buf);
        }

        offset = next_offset;
    }

    let value = magic_value.ok_or_else(|| BiliDrmError::Protocol {
        reason: "missing content key TLLV tag in CKC".to_owned(),
    })?;

    let mut iv = [0u8; 16];
    iv.copy_from_slice(&value[0..16]);

    let mut key_block: Block<Aes128Dec> = [0u8; 16].into();
    key_block.copy_from_slice(&value[16..32]);
    dec.decrypt_block(&mut key_block);

    Ok(CkcKey {
        iv,
        key: key_block.into(),
    })
}

/// Validate that a BiliDRM certificate or license URL uses HTTPS, carries no
/// embedded credentials, and targets a public host (rejecting loopback,
/// private, link-local, documentation, translated/tunnelled private IPv6, and
/// reserved addresses).
pub fn validate_drm_url(raw: &str) -> Result<Url, BiliDrmError> {
    let parsed = Url::parse(raw).map_err(|err| BiliDrmError::UnsafeUrl {
        reason: format!("invalid URL: {err}"),
    })?;
    validate_parsed_drm_url(&parsed)?;
    Ok(parsed)
}

fn validate_parsed_drm_url(url: &Url) -> Result<(), BiliDrmError> {
    if url.scheme() != "https" {
        return Err(BiliDrmError::UnsafeUrl {
            reason: format!("expected https scheme, got `{}`", url.scheme()),
        });
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(BiliDrmError::UnsafeUrl {
            reason: "URL credentials are not allowed".to_owned(),
        });
    }
    let Some(host) = url.host() else {
        return Err(BiliDrmError::UnsafeUrl {
            reason: "URL is missing host".to_owned(),
        });
    };
    if is_blocked_host(&host) {
        return Err(BiliDrmError::UnsafeUrl {
            reason: "URL host is loopback, private, or reserved".to_owned(),
        });
    }
    Ok(())
}

fn is_blocked_host(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(domain) => {
            let lower = domain.trim_end_matches('.').to_ascii_lowercase();
            lower.is_empty()
                || lower == "localhost"
                || lower == "local"
                || lower.ends_with(".localhost")
                || lower.ends_with(".local")
        }
        Host::Ipv4(ip) => !is_public_ipv4(*ip),
        Host::Ipv6(ip) => !is_public_ipv6(*ip),
    }
}

fn is_public_ipv4(address: Ipv4Addr) -> bool {
    let [a, b, c, _] = address.octets();
    !matches!(
        (a, b, c),
        (0, _, _)
            | (10, _, _)
            | (100, 64..=127, _)
            | (127, _, _)
            | (169, 254, _)
            | (172, 16..=31, _)
            | (192, 0, 0)
            | (192, 0, 2)
            | (192, 168, _)
            | (198, 18..=19, _)
            | (198, 51, 100)
            | (203, 0, 113)
            | (224..=255, _, _)
    )
}

/// Global unicast (`2000::/3`) outside the documentation range (`2001:db8::/32`),
/// validating embedded IPv4 addresses in Teredo (`2001:0000::/32`) and 6to4
/// (`2002::/16`). IPv4-mapped, IPv4-compatible, NAT64, ULA, link-local,
/// loopback, unspecified, and multicast ranges lie outside `2000::/3` and are
/// refused outright.
fn is_public_ipv6(address: Ipv6Addr) -> bool {
    let [s0, s1, s2, s3, _, _, s6, s7] = address.segments();
    let ipv4 = |high: u16, low: u16| Ipv4Addr::from((u32::from(high) << 16) | u32::from(low));
    match (s0, s1) {
        (0x2001, 0x0db8) => false,
        (0x2001, 0x0000) => is_public_ipv4(ipv4(s2, s3)) && is_public_ipv4(ipv4(!s6, !s7)),
        (0x2002, _) => is_public_ipv4(ipv4(s1, s2)),
        _ => (s0 & 0xe000) == 0x2000,
    }
}

fn is_public_ip(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => is_public_ipv4(ip),
        IpAddr::V6(ip) => is_public_ipv6(ip),
    }
}

/// Whether `url` targets `bilibili.com` or a subdomain thereof, allowing
/// Bilibili session cookies to be attached on license requests.
fn is_bilibili_cookie_host(url: &Url) -> bool {
    let Some(Host::Domain(domain)) = url.host() else {
        return false;
    };
    let lower = domain.trim_end_matches('.').to_ascii_lowercase();
    lower == "bilibili.com" || lower.ends_with(".bilibili.com")
}

/// DNS resolver that refuses any hostname resolving to a non-public IP address,
/// defending direct connections against DNS rebinding between URL validation
/// and TCP dial.
struct PublicDrmAddressResolver;

impl reqwest::dns::Resolve for PublicDrmAddressResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async move {
            let addresses: Vec<SocketAddr> = lookup_host((name.as_str(), 0)).await?.collect();
            if addresses.is_empty() || addresses.iter().any(|addr| !is_public_ip(addr.ip())) {
                return Err(Box::new(std::io::Error::other(
                    "BiliDRM target host resolved to a non-public address",
                ))
                    as Box<dyn std::error::Error + Send + Sync>);
            }
            Ok(Box::new(addresses.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

fn system_env_has_https_proxy() -> bool {
    ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"]
        .into_iter()
        .any(|key| std::env::var_os(key).is_some_and(|val| !val.is_empty()))
}

/// Build or reuse a redirect-disabled HTTP client configured for `proxy`.
///
/// Disables automatic redirects unconditionally so callers cannot bypass
/// per-hop URL validation, and installs [`PublicDrmAddressResolver`] on direct
/// connections to defend against DNS rebinding.
fn build_drm_http_client(proxy: &ProxyTarget) -> Result<Client, BiliDrmError> {
    static CACHE: OnceLock<Mutex<Vec<(ProxyTarget, Client)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(Vec::new()));

    {
        let guard = cache.lock();
        if let Some((_, existing)) = guard.iter().find(|(target, _)| target == proxy) {
            return Ok(existing.clone());
        }
    }

    let mut builder = create_client_builder(None)
        .connect_timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none());

    match proxy {
        ProxyTarget::Explicit(endpoint) => {
            let reqwest_proxy = endpoint
                .reqwest_proxy()
                .map_err(|err| BiliDrmError::Network {
                    reason: format!("invalid proxy for BiliDRM client: {err}"),
                })?;
            builder = builder.proxy(reqwest_proxy);
        }
        ProxyTarget::Direct => {
            builder = builder
                .no_proxy()
                .dns_resolver(Arc::new(PublicDrmAddressResolver));
        }
        ProxyTarget::System => {
            // An operator-configured system proxy (including OS-level proxy
            // settings on Windows/macOS) may live on a private LAN; only
            // enforce local public-IP DNS resolution when connecting directly.
            if !cfg!(any(target_os = "windows", target_os = "macos"))
                && !system_env_has_https_proxy()
            {
                builder = builder.dns_resolver(Arc::new(PublicDrmAddressResolver));
            }
        }
    }

    let client = builder.build().map_err(|err| BiliDrmError::Network {
        reason: format!("failed to build BiliDRM HTTP client: {}", err.without_url()),
    })?;

    let mut guard = cache.lock();
    if let Some((_, existing)) = guard.iter().find(|(target, _)| target == proxy) {
        return Ok(existing.clone());
    }
    if guard.len() >= DRM_CLIENT_CACHE_CAPACITY {
        guard.remove(0);
    }
    guard.push((proxy.clone(), client.clone()));
    Ok(client)
}

/// Asynchronous HTTP client for BiliDRM certificate fetching and license negotiation.
///
/// Uses an internal redirect-disabled HTTP client routed over the download's
/// [`ProxyTarget`], strips refresh tokens from cookies, marks `Cookie` headers
/// sensitive, attaches `Cookie` only on `*.bilibili.com` license requests (never
/// on public certificate fetches or third-party hosts), and lazily caches the
/// parsed server RSA certificate across KID rotations.
pub struct BiliDrmClient {
    client: Client,
    license_url: Url,
    certificate_url: Url,
    cookie_header: Option<HeaderValue>,
    extra_headers: Vec<(String, String)>,
    cert: OnceCell<ParsedCertificate>,
    retry_base_delay: Duration,
    #[cfg(test)]
    allow_unsafe_urls: bool,
}

impl fmt::Debug for BiliDrmClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BiliDrmClient")
            .field("license_host", &self.license_url.host_str())
            .field("cert_host", &self.certificate_url.host_str())
            .field("has_cookies", &self.cookie_header.is_some())
            .field("cert_cached", &self.cert.initialized())
            .finish()
    }
}

impl BiliDrmClient {
    /// Construct a validated [`BiliDrmClient`] routed over `proxy` for a
    /// stream's license and certificate URLs.
    pub fn new(
        proxy: &ProxyTarget,
        info: &BiliDrmStreamInfo,
        cookies: Option<String>,
        extra_headers: Vec<(String, String)>,
    ) -> Result<Self, BiliDrmError> {
        let license_url = validate_drm_url(&info.license_url)?;
        let certificate_url = validate_drm_url(&info.certificate_url)?;
        let client = build_drm_http_client(proxy)?;
        let cookie_header = prepare_cookie_header(cookies.as_deref());
        Ok(Self {
            client,
            license_url,
            certificate_url,
            cookie_header,
            extra_headers,
            cert: OnceCell::new(),
            retry_base_delay: LICENSE_RETRY_BASE_DELAY,
            #[cfg(test)]
            allow_unsafe_urls: false,
        })
    }

    #[cfg(test)]
    pub(crate) fn new_for_test(
        info: &BiliDrmStreamInfo,
        cookies: Option<String>,
    ) -> Result<Self, BiliDrmError> {
        let license_url = Url::parse(&info.license_url).map_err(|err| BiliDrmError::UnsafeUrl {
            reason: err.to_string(),
        })?;
        let certificate_url =
            Url::parse(&info.certificate_url).map_err(|err| BiliDrmError::UnsafeUrl {
                reason: err.to_string(),
            })?;
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|err| BiliDrmError::Network {
                reason: err.without_url().to_string(),
            })?;
        Ok(Self {
            client,
            license_url,
            certificate_url,
            cookie_header: prepare_cookie_header(cookies.as_deref()),
            extra_headers: Vec::new(),
            cert: OnceCell::new(),
            retry_base_delay: Duration::from_millis(5),
            allow_unsafe_urls: true,
        })
    }

    /// Negotiate the 16-byte AES-128 content decryption key for `kid`.
    ///
    /// Retries transient transport/5xx failures on both initial certificate
    /// fetch and license exchange up to 3 attempts with short linear backoff so
    /// mid-stream KID rotations do not lose live segments on brief server
    /// hiccups. Auth/permission/rate-limit/SSRF rejections fail immediately.
    pub async fn fetch_content_key(&self, kid: &[u8; 16]) -> Result<[u8; 16], BiliDrmError> {
        let mut last_error: Option<BiliDrmError> = None;

        for attempt in 1..=LICENSE_MAX_ATTEMPTS {
            let result = async {
                let cert = self.get_or_fetch_certificate().await?;
                self.request_license_once(kid, cert).await
            }
            .await;

            match result {
                Ok(ckc) => return Ok(ckc.key),
                Err(err) if err.is_retryable() && attempt < LICENSE_MAX_ATTEMPTS => {
                    debug!(
                        attempt,
                        max_attempts = LICENSE_MAX_ATTEMPTS,
                        error = %err,
                        "BiliDRM key exchange failed transiently; retrying"
                    );
                    last_error = Some(err);
                    tokio::time::sleep(self.retry_base_delay * attempt as u32).await;
                }
                Err(err) => return Err(err),
            }
        }

        Err(last_error.unwrap_or_else(|| BiliDrmError::Network {
            reason: "BiliDRM license request exhausted retries".to_owned(),
        }))
    }

    async fn get_or_fetch_certificate(&self) -> Result<&ParsedCertificate, BiliDrmError> {
        self.cert
            .get_or_try_init(|| async {
                let mut current_url = self.certificate_url.clone();

                for hop in 0..=MAX_CERT_REDIRECTS {
                    let mut req = self
                        .client
                        .get(current_url.clone())
                        .timeout(CERT_FETCH_TIMEOUT)
                        .header(REFERER, LIVE_REFERER);
                    // Public certificate fetches never attach session cookies.
                    req = self.apply_common_headers(req, false);

                    let response = req.send().await.map_err(map_reqwest_error)?;
                    if response.status().is_redirection() {
                        if hop == MAX_CERT_REDIRECTS {
                            return Err(BiliDrmError::UnsafeUrl {
                                reason: "too many redirects while fetching BiliDRM certificate"
                                    .to_owned(),
                            });
                        }
                        let location = response
                            .headers()
                            .get(LOCATION)
                            .and_then(|v| v.to_str().ok())
                            .ok_or_else(|| BiliDrmError::UnsafeUrl {
                                reason: "redirect response missing Location header".to_owned(),
                            })?;
                        let next_url =
                            current_url
                                .join(location)
                                .map_err(|err| BiliDrmError::UnsafeUrl {
                                    reason: format!("invalid redirect Location: {err}"),
                                })?;
                        self.validate_hop_url(&next_url)?;
                        current_url = next_url;
                        continue;
                    }

                    check_http_status(&response)?;
                    let bytes = read_capped_body(response, MAX_CERT_SIZE, "certificate").await?;
                    return ParsedCertificate::from_bytes(&bytes);
                }

                Err(BiliDrmError::UnsafeUrl {
                    reason: "too many redirects while fetching BiliDRM certificate".to_owned(),
                })
            })
            .await
    }

    async fn request_license_once(
        &self,
        kid: &[u8; 16],
        cert: &ParsedCertificate,
    ) -> Result<CkcKey, BiliDrmError> {
        let aes_key = random_session_key_ascii();
        let spc = gen_spc(kid, &aes_key, cert)?;

        let payload = LicenseRequestBody {
            spc: &spc,
            stream_type: "live",
        };
        let body = serde_json::to_vec(&payload).map_err(|err| BiliDrmError::Protocol {
            reason: format!("failed to serialize license request: {err}"),
        })?;

        let send_cookie = self.should_send_license_cookies();
        let mut req = self
            .client
            .post(self.license_url.clone())
            .timeout(LICENSE_FETCH_TIMEOUT)
            .header(REFERER, LIVE_REFERER)
            .header(ORIGIN, LIVE_ORIGIN)
            .header(CONTENT_TYPE, "text/json")
            .body(body);
        req = self.apply_common_headers(req, send_cookie);

        let response = req.send().await.map_err(map_reqwest_error)?;
        if response.status().is_redirection() {
            return Err(BiliDrmError::UnsafeUrl {
                reason: "HTTP redirect is not permitted for BiliDRM license endpoint".to_owned(),
            });
        }
        check_http_status(&response)?;

        let bytes = read_capped_body(response, MAX_LICENSE_RESPONSE_SIZE, "license").await?;
        let parsed: LicenseResponseBody =
            serde_json::from_slice(&bytes).map_err(|err| BiliDrmError::Protocol {
                reason: format!("invalid license JSON response: {err}"),
            })?;

        match parsed.status {
            Some(200) => {
                let ckc_b64 = parsed
                    .ckc
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| BiliDrmError::Protocol {
                        reason: "license response returned status 200 without CKC payload"
                            .to_owned(),
                    })?;
                let ckc_bytes = base64::engine::general_purpose::STANDARD
                    .decode(ckc_b64.trim())
                    .map_err(|err| BiliDrmError::Protocol {
                        reason: format!("invalid base64 CKC payload: {err}"),
                    })?;
                parse_ckc(&ckc_bytes, &aes_key)
            }
            Some(status @ (401 | 403)) => Err(BiliDrmError::Unauthorized {
                status: status as u16,
                message: parsed.message.unwrap_or_default(),
            }),
            Some(status @ (412 | 429)) => Err(BiliDrmError::RateLimited {
                status: status as u16,
                retry_after: DEFAULT_RATE_LIMIT_RETRY,
            }),
            Some(status @ 500..=599) => Err(BiliDrmError::Network {
                reason: format!(
                    "license server transient status {status}: {}",
                    parsed.message.unwrap_or_default()
                ),
            }),
            None => match parsed.code {
                Some(-101) => Err(BiliDrmError::Unauthorized {
                    status: 401,
                    message: parsed.message.unwrap_or_default(),
                }),
                Some(-412 | -352) => Err(BiliDrmError::RateLimited {
                    status: 412,
                    retry_after: DEFAULT_RATE_LIMIT_RETRY,
                }),
                code => Err(BiliDrmError::LicenseRejected {
                    status: code,
                    message: parsed.message.unwrap_or_default(),
                }),
            },
            status => Err(BiliDrmError::LicenseRejected {
                status,
                message: parsed.message.unwrap_or_default(),
            }),
        }
    }

    fn should_send_license_cookies(&self) -> bool {
        #[cfg(test)]
        if self.allow_unsafe_urls {
            return true;
        }
        is_bilibili_cookie_host(&self.license_url)
    }

    fn validate_hop_url(&self, url: &Url) -> Result<(), BiliDrmError> {
        validate_parsed_drm_url(url)
    }

    fn apply_common_headers(
        &self,
        mut req: reqwest::RequestBuilder,
        include_cookies: bool,
    ) -> reqwest::RequestBuilder {
        for (name, value) in &self.extra_headers {
            if name.eq_ignore_ascii_case("cookie")
                || name.eq_ignore_ascii_case("referer")
                || name.eq_ignore_ascii_case("origin")
                || name.eq_ignore_ascii_case("content-type")
                || name.eq_ignore_ascii_case("host")
                || name.eq_ignore_ascii_case("authorization")
            {
                continue;
            }
            req = req.header(name.as_str(), value.as_str());
        }
        if include_cookies && let Some(ref cookie_val) = self.cookie_header {
            req = req.header(COOKIE, cookie_val.clone());
        }
        req
    }
}

fn prepare_cookie_header(raw_cookies: Option<&str>) -> Option<HeaderValue> {
    let raw = raw_cookies?.trim();
    if raw.is_empty() {
        return None;
    }
    let stripped = strip_refresh_token(raw);
    let trimmed = stripped.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut header = HeaderValue::from_str(trimmed).ok()?;
    header.set_sensitive(true);
    Some(header)
}

#[derive(Serialize)]
struct LicenseRequestBody<'a> {
    spc: &'a str,
    stream_type: &'a str,
}

#[derive(Deserialize)]
struct LicenseResponseBody {
    status: Option<i64>,
    code: Option<i64>,
    ckc: Option<String>,
    message: Option<String>,
}

fn check_http_status(response: &reqwest::Response) -> Result<(), BiliDrmError> {
    let status = response.status();
    if status.is_success() {
        return Ok(());
    }
    let code = status.as_u16();
    if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
        return Err(BiliDrmError::Unauthorized {
            status: code,
            message: format!("HTTP {status}"),
        });
    }
    if status == StatusCode::TOO_MANY_REQUESTS || status == StatusCode::PRECONDITION_FAILED {
        let retry_after = response
            .headers()
            .get(RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
            .map(Duration::from_secs)
            .map(|d| d.min(MAX_RATE_LIMIT_RETRY))
            .unwrap_or(DEFAULT_RATE_LIMIT_RETRY);
        return Err(BiliDrmError::RateLimited {
            status: code,
            retry_after,
        });
    }
    if status.is_server_error() {
        return Err(BiliDrmError::Network {
            reason: format!("HTTP {status}"),
        });
    }
    Err(BiliDrmError::LicenseRejected {
        status: Some(i64::from(code)),
        message: format!("HTTP {status}"),
    })
}

async fn read_capped_body(
    mut response: reqwest::Response,
    limit: usize,
    label: &'static str,
) -> Result<Vec<u8>, BiliDrmError> {
    if let Some(len) = response.content_length()
        && len > limit as u64
    {
        return Err(BiliDrmError::Protocol {
            reason: format!("BiliDRM {label} response exceeds {limit} bytes"),
        });
    }
    let mut buf = Vec::with_capacity(
        response
            .content_length()
            .map(|n| (n as usize).min(limit))
            .unwrap_or(1024),
    );
    while let Some(chunk) = response.chunk().await.map_err(map_reqwest_error)? {
        if buf.len().saturating_add(chunk.len()) > limit {
            return Err(BiliDrmError::Protocol {
                reason: format!("BiliDRM {label} response exceeds {limit} bytes"),
            });
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

fn map_reqwest_error(err: reqwest::Error) -> BiliDrmError {
    let is_timeout = err.is_timeout();
    let reason = err.without_url().to_string();
    if is_timeout {
        BiliDrmError::Timeout { reason }
    } else {
        BiliDrmError::Network { reason }
    }
}

/// Generate a 16-byte lowercase ASCII hex session key (8 random bytes encoded as 16 hex chars).
fn random_session_key_ascii() -> [u8; 16] {
    let mut raw = [0u8; 8];
    rand::rng().fill(&mut raw);
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = [0u8; 16];
    for (i, &byte) in raw.iter().enumerate() {
        out[i * 2] = HEX[(byte >> 4) as usize];
        out[i * 2 + 1] = HEX[(byte & 0x0f) as usize];
    }
    out
}

fn encode_lower_hex_16(bytes: &[u8; 16]) -> [u8; 32] {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = [0u8; 32];
    for (i, &byte) in bytes.iter().enumerate() {
        out[i * 2] = HEX[(byte >> 4) as usize];
        out[i * 2 + 1] = HEX[(byte & 0x0f) as usize];
    }
    out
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

/// AES-128-CBC encryption in place without padding (block-aligned buffers).
fn aes_cbc_encrypt_in_place(enc: &Aes128Enc, iv: &[u8; 16], data: &mut [u8]) {
    let mut prev = *iv;
    for chunk in data.as_chunks_mut::<16>().0 {
        let mut block = *chunk;
        for (dst, &p) in block.iter_mut().zip(prev.iter()) {
            *dst ^= p;
        }
        let mut aes_block: Block<Aes128Enc> = block.into();
        enc.encrypt_block(&mut aes_block);
        prev = aes_block.into();
        *chunk = prev;
    }
}

/// AES-128-CBC decryption without padding; trailing bytes shorter than one block
/// are XORed against the previous ciphertext block (or IV), matching OpenSSL
/// `AES_cbc_encrypt(..., AES_DECRYPT)` streaming tail semantics.
fn aes_cbc_decrypt_no_pad(dec: &Aes128Dec, iv: &[u8; 16], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut prev = *iv;
    let (full_blocks, tail) = data.as_chunks::<16>();

    for &ct in full_blocks {
        let mut aes_block: Block<Aes128Dec> = ct.into();
        dec.decrypt_block(&mut aes_block);
        let mut pt: [u8; 16] = aes_block.into();
        for (dst, &p) in pt.iter_mut().zip(prev.iter()) {
            *dst ^= p;
        }
        out.extend_from_slice(&pt);
        prev = ct;
    }

    for (&t, &p) in tail.iter().zip(prev.iter()) {
        out.push(t ^ p);
    }

    out
}

/// RFC 8017 §7.1.1 RSAES-OAEP-ENCRYPT with SHA-1 and MGF1-SHA1 for a 1024-bit
/// RSA key and 16-byte message, using stack-allocated padding buffers.
fn rsa_oaep_sha1_encrypt(
    cert: &ParsedCertificate,
    message: &[u8; 16],
    seed: [u8; SHA1_LEN],
) -> Result<[u8; RSA_1024_BYTES], BiliDrmError> {
    // DB = lHash (20) || PS (70 zero bytes) || 0x01 || M (16) => 107 bytes
    const DB_LEN: usize = RSA_1024_BYTES - SHA1_LEN - 1;
    const PS_LEN: usize = DB_LEN - SHA1_LEN - 1 - 16;

    let mut db = [0u8; DB_LEN];
    db[..SHA1_LEN].copy_from_slice(&SHA1_EMPTY_LABEL);
    db[SHA1_LEN + PS_LEN] = 0x01;
    db[SHA1_LEN + PS_LEN + 1..].copy_from_slice(message);

    // maskedDB = DB XOR MGF1(seed, 107)
    mgf1_sha1_xor(&seed, &mut db);

    // maskedSeed = seed XOR MGF1(maskedDB, 20)
    let mut masked_seed = seed;
    mgf1_sha1_xor(&db, &mut masked_seed);

    // EM = 0x00 || maskedSeed (20) || maskedDB (107)
    let mut em = [0u8; RSA_1024_BYTES];
    em[0] = 0x00;
    em[1..1 + SHA1_LEN].copy_from_slice(&masked_seed);
    em[1 + SHA1_LEN..].copy_from_slice(&db);

    let m = BigUint::from_bytes_be(&em);
    let c = m.modpow(&cert.e, &cert.n);
    let c_bytes = c.to_bytes_be();
    if c_bytes.len() > RSA_1024_BYTES {
        return Err(BiliDrmError::InvalidCertificate {
            reason: "RSA ciphertext exceeded 128 bytes".to_owned(),
        });
    }

    let mut out = [0u8; RSA_1024_BYTES];
    out[RSA_1024_BYTES - c_bytes.len()..].copy_from_slice(&c_bytes);
    Ok(out)
}

/// XOR `dst` in place with `MGF1-SHA1(seed, dst.len())` (RFC 8017 Appendix B.2.1).
fn mgf1_sha1_xor(seed: &[u8], dst: &mut [u8]) {
    let mut counter: u32 = 0;
    for chunk in dst.chunks_mut(SHA1_LEN) {
        let mut hasher = Sha1::new();
        hasher.update(seed);
        hasher.update(counter.to_be_bytes());
        let mask: [u8; SHA1_LEN] = hasher.finalize().into();
        for (b, &m) in chunk.iter_mut().zip(mask.iter()) {
            *b ^= m;
        }
        counter = counter.wrapping_add(1);
    }
}

/// Extract DER bytes from a PEM public key block, if PEM headers are present.
fn extract_pem_der(input: &[u8]) -> Result<Option<Vec<u8>>, BiliDrmError> {
    let Ok(text) = std::str::from_utf8(input) else {
        return Ok(None);
    };
    const HEADERS: [(&str, &str); 2] = [
        ("-----BEGIN PUBLIC KEY-----", "-----END PUBLIC KEY-----"),
        (
            "-----BEGIN RSA PUBLIC KEY-----",
            "-----END RSA PUBLIC KEY-----",
        ),
    ];
    for (begin, end) in HEADERS {
        let Some(start) = text.find(begin) else {
            continue;
        };
        let body_start = start + begin.len();
        let Some(rel_end) = text[body_start..].find(end) else {
            return Err(BiliDrmError::InvalidCertificate {
                reason: "unterminated PEM public key block".to_owned(),
            });
        };
        let b64: String = text[body_start..body_start + rel_end]
            .chars()
            .filter(|c| !c.is_ascii_whitespace())
            .collect();
        let der = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .map_err(|err| BiliDrmError::InvalidCertificate {
                reason: format!("invalid PEM base64: {err}"),
            })?;
        return Ok(Some(der));
    }
    Ok(None)
}

/// Parse either an X.509 `SubjectPublicKeyInfo` (SPKI) or PKCS#1 `RSAPublicKey`
/// DER structure into `(modulus, exponent)`.
fn parse_rsa_public_key_der(der: &[u8]) -> Result<(BigUint, BigUint), BiliDrmError> {
    if let Ok(key) = parse_pkcs1_rsa_public_key(der) {
        return Ok(key);
    }
    parse_spki_rsa_public_key(der)
}

fn parse_pkcs1_rsa_public_key(der: &[u8]) -> Result<(BigUint, BigUint), BiliDrmError> {
    let mut outer = DerReader::new(der);
    let seq_bytes = outer.read_tag(0x30)?;
    outer.expect_eof()?;

    let mut seq = DerReader::new(seq_bytes);
    let n = seq.read_positive_integer()?;
    let e = seq.read_positive_integer()?;
    seq.expect_eof()?;
    Ok((n, e))
}

fn parse_spki_rsa_public_key(der: &[u8]) -> Result<(BigUint, BigUint), BiliDrmError> {
    let mut outer = DerReader::new(der);
    let spki_bytes = outer.read_tag(0x30)?;
    outer.expect_eof()?;

    let mut spki = DerReader::new(spki_bytes);
    let alg_bytes = spki.read_tag(0x30)?;
    let mut alg = DerReader::new(alg_bytes);
    let oid = alg.read_tag(0x06)?;
    if oid != OID_RSA_ENCRYPTION {
        return Err(BiliDrmError::InvalidCertificate {
            reason: "SPKI algorithm OID is not rsaEncryption".to_owned(),
        });
    }
    if !alg.is_empty() {
        let null_val = alg.read_tag(0x05)?;
        if !null_val.is_empty() {
            return Err(BiliDrmError::InvalidCertificate {
                reason: "invalid non-empty NULL parameter in SPKI".to_owned(),
            });
        }
        alg.expect_eof()?;
    }

    let bit_string = spki.read_tag(0x03)?;
    spki.expect_eof()?;
    let Some((&unused_bits, pkcs1_der)) = bit_string.split_first() else {
        return Err(BiliDrmError::InvalidCertificate {
            reason: "empty BIT STRING in SPKI".to_owned(),
        });
    };
    if unused_bits != 0 {
        return Err(BiliDrmError::InvalidCertificate {
            reason: format!("unexpected unused bits ({unused_bits}) in SPKI BIT STRING"),
        });
    }

    parse_pkcs1_rsa_public_key(pkcs1_der)
}

struct DerReader<'a> {
    buf: &'a [u8],
}

impl<'a> DerReader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf }
    }

    fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    fn expect_eof(&self) -> Result<(), BiliDrmError> {
        if self.buf.is_empty() {
            Ok(())
        } else {
            Err(BiliDrmError::InvalidCertificate {
                reason: "unexpected trailing bytes in DER structure".to_owned(),
            })
        }
    }

    fn read_tag(&mut self, expected_tag: u8) -> Result<&'a [u8], BiliDrmError> {
        let Some(&tag) = self.buf.first() else {
            return Err(BiliDrmError::InvalidCertificate {
                reason: "unexpected EOF in DER structure".to_owned(),
            });
        };
        if tag != expected_tag {
            return Err(BiliDrmError::InvalidCertificate {
                reason: format!("unexpected DER tag 0x{tag:02x}, expected 0x{expected_tag:02x}"),
            });
        }
        let Some(&len_byte) = self.buf.get(1) else {
            return Err(BiliDrmError::InvalidCertificate {
                reason: "truncated DER length".to_owned(),
            });
        };
        let (len, header_len) = if len_byte & 0x80 == 0 {
            (usize::from(len_byte), 2usize)
        } else {
            let count = usize::from(len_byte & 0x7f);
            if count == 0 || count > 4 {
                return Err(BiliDrmError::InvalidCertificate {
                    reason: "unsupported DER length encoding".to_owned(),
                });
            }
            let Some(len_bytes) = self.buf.get(2..2 + count) else {
                return Err(BiliDrmError::InvalidCertificate {
                    reason: "truncated long-form DER length".to_owned(),
                });
            };
            let mut len = 0usize;
            for &b in len_bytes {
                len = (len << 8) | usize::from(b);
            }
            (len, 2 + count)
        };

        let Some(end) = header_len.checked_add(len) else {
            return Err(BiliDrmError::InvalidCertificate {
                reason: "DER length overflow".to_owned(),
            });
        };
        let Some(value) = self.buf.get(header_len..end) else {
            return Err(BiliDrmError::InvalidCertificate {
                reason: "truncated DER element value".to_owned(),
            });
        };
        self.buf = &self.buf[end..];
        Ok(value)
    }

    fn read_positive_integer(&mut self) -> Result<BigUint, BiliDrmError> {
        let bytes = self.read_tag(0x02)?;
        if bytes.is_empty() {
            return Err(BiliDrmError::InvalidCertificate {
                reason: "empty DER INTEGER".to_owned(),
            });
        }
        if bytes[0] & 0x80 != 0 {
            return Err(BiliDrmError::InvalidCertificate {
                reason: "negative DER INTEGER in RSA key".to_owned(),
            });
        }
        let stripped = bytes.strip_prefix(&[0x00]).unwrap_or(bytes);
        if stripped.is_empty() {
            return Err(BiliDrmError::InvalidCertificate {
                reason: "zero DER INTEGER in RSA key".to_owned(),
            });
        }
        Ok(BigUint::from_bytes_be(stripped))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    /// Deterministic 1024-bit RSA test keypair (two 512-bit primes, e = 65537)
    /// used strictly for verifying OAEP-SHA1 encrypt/decrypt and SPC round trips.
    struct TestRsa1024 {
        n: BigUint,
        d: BigUint,
        spki_pem: Vec<u8>,
        pkcs1_pem: Vec<u8>,
    }

    impl TestRsa1024 {
        fn shared() -> &'static Self {
            static KEY: OnceLock<TestRsa1024> = OnceLock::new();
            KEY.get_or_init(Self::generate)
        }

        fn generate() -> Self {
            let base = BigUint::from(1u32) << 511usize;
            let e = BigUint::from(65537u32);
            let p = find_prime(&(&base + BigUint::from(0x1357_9bdf_u64)), &e);
            let q = find_prime(&(&base + BigUint::from(0x2468_ace1_u64)), &e);
            let n = &p * &q;
            assert_eq!(n.to_bytes_be().len(), RSA_1024_BYTES);

            let one = BigUint::from(1u32);
            let phi = (&p - &one) * (&q - &one);
            let d = mod_inverse(&e, &phi).expect("e invertible mod phi");

            let pkcs1_der = der_sequence(&[&der_integer(&n), &der_integer(&e)]);
            let spki_alg =
                der_sequence(&[&der_tlv(0x06, &OID_RSA_ENCRYPTION), &der_tlv(0x05, &[])]);
            let mut bit_str = Vec::with_capacity(1 + pkcs1_der.len());
            bit_str.push(0x00);
            bit_str.extend_from_slice(&pkcs1_der);
            let spki_der = der_sequence(&[&spki_alg, &der_tlv(0x03, &bit_str)]);

            let b64 = base64::engine::general_purpose::STANDARD;
            let spki_pem = format!(
                "-----BEGIN PUBLIC KEY-----\n{}\n-----END PUBLIC KEY-----\n",
                b64.encode(&spki_der)
            )
            .into_bytes();
            let pkcs1_pem = format!(
                "-----BEGIN RSA PUBLIC KEY-----\n{}\n-----END RSA PUBLIC KEY-----\n",
                b64.encode(&pkcs1_der)
            )
            .into_bytes();

            Self {
                n,
                d,
                spki_pem,
                pkcs1_pem,
            }
        }

        fn oaep_sha1_decrypt(&self, ct: &[u8; RSA_1024_BYTES]) -> Vec<u8> {
            let c = BigUint::from_bytes_be(ct);
            let m = c.modpow(&self.d, &self.n);
            let m_bytes = m.to_bytes_be();
            let mut em = [0u8; RSA_1024_BYTES];
            em[RSA_1024_BYTES - m_bytes.len()..].copy_from_slice(&m_bytes);

            assert_eq!(em[0], 0x00, "OAEP leading zero byte");
            let mut seed = [0u8; SHA1_LEN];
            seed.copy_from_slice(&em[1..1 + SHA1_LEN]);
            let mut db = [0u8; RSA_1024_BYTES - SHA1_LEN - 1];
            db.copy_from_slice(&em[1 + SHA1_LEN..]);

            mgf1_sha1_xor(&db, &mut seed);
            mgf1_sha1_xor(&seed, &mut db);

            assert_eq!(&db[..SHA1_LEN], &SHA1_EMPTY_LABEL);
            let mut idx = SHA1_LEN;
            while idx < db.len() && db[idx] == 0 {
                idx += 1;
            }
            assert_eq!(db[idx], 0x01, "OAEP separator 0x01");
            db[idx + 1..].to_vec()
        }
    }

    fn der_tlv(tag: u8, value: &[u8]) -> Vec<u8> {
        let mut out = vec![tag];
        if value.len() < 0x80 {
            out.push(value.len() as u8);
        } else if value.len() < 0x100 {
            out.push(0x81);
            out.push(value.len() as u8);
        } else {
            out.push(0x82);
            out.push((value.len() >> 8) as u8);
            out.push((value.len() & 0xff) as u8);
        }
        out.extend_from_slice(value);
        out
    }

    fn der_sequence(items: &[&[u8]]) -> Vec<u8> {
        let mut body = Vec::new();
        for item in items {
            body.extend_from_slice(item);
        }
        der_tlv(0x30, &body)
    }

    fn der_integer(val: &BigUint) -> Vec<u8> {
        let raw = val.to_bytes_be();
        let mut bytes = Vec::with_capacity(raw.len() + 1);
        if raw[0] & 0x80 != 0 {
            bytes.push(0x00);
        }
        bytes.extend_from_slice(&raw);
        der_tlv(0x02, &bytes)
    }

    fn find_prime(start: &BigUint, e: &BigUint) -> BigUint {
        let mut candidate = start.clone();
        if !candidate.bit(0) {
            candidate += 1u32;
        }
        let two = BigUint::from(2u32);
        let one = BigUint::from(1u32);
        loop {
            if is_probable_prime(&candidate) && gcd(&(&candidate - &one), e) == one {
                return candidate;
            }
            candidate += &two;
        }
    }

    fn gcd(a: &BigUint, b: &BigUint) -> BigUint {
        let mut x = a.clone();
        let mut y = b.clone();
        while y != BigUint::ZERO {
            let r = &x % &y;
            x = y;
            y = r;
        }
        x
    }

    fn is_probable_prime(n: &BigUint) -> bool {
        const SMALL: [u32; 12] = [2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37];
        for p in SMALL {
            if n % p == BigUint::ZERO {
                return false;
            }
        }
        let one = BigUint::from(1u32);
        let n_minus_1 = n - &one;
        let mut d = n_minus_1.clone();
        let mut s = 0u32;
        while !d.bit(0) {
            d >>= 1;
            s += 1;
        }
        'witness: for a_small in SMALL {
            let mut x = BigUint::from(a_small).modpow(&d, n);
            if x == one || x == n_minus_1 {
                continue;
            }
            for _ in 1..s {
                x = (&x * &x) % n;
                if x == n_minus_1 {
                    continue 'witness;
                }
            }
            return false;
        }
        true
    }

    fn mod_inverse(a: &BigUint, m: &BigUint) -> Option<BigUint> {
        let (mut r0, mut r1) = (m.clone(), a.clone());
        let (mut t0, mut t1) = (BigUint::ZERO, BigUint::from(1u32));
        let (mut neg0, mut neg1) = (false, false);
        while r1 != BigUint::ZERO {
            let q = &r0 / &r1;
            let r2 = &r0 % &r1;
            let qt1 = &q * &t1;
            let (t2, neg2) = if neg0 == neg1 {
                if t0 >= qt1 {
                    (&t0 - &qt1, neg0)
                } else {
                    (&qt1 - &t0, !neg0)
                }
            } else {
                (&t0 + &qt1, neg0)
            };
            r0 = r1;
            r1 = r2;
            t0 = t1;
            neg0 = neg1;
            t1 = t2;
            neg1 = neg2;
        }
        if r0 != BigUint::from(1u32) {
            return None;
        }
        Some(if neg0 { m - (t0 % m) } else { t0 % m })
    }

    fn build_ckc(aes_key: &[u8; 16], header_iv: [u8; 16], tllv_plain: &[u8]) -> Vec<u8> {
        let enc = Aes128Enc::new(aes_key.into());
        let mut encrypted = tllv_plain.to_vec();
        let full_len = encrypted.len() - (encrypted.len() % 16);
        aes_cbc_encrypt_in_place(&enc, &header_iv, &mut encrypted[..full_len]);
        let rem = encrypted.len() - full_len;
        if rem > 0 {
            let prev = if full_len >= 16 {
                &encrypted[full_len - 16..full_len]
            } else {
                &header_iv[..]
            };
            let prev_copy: Vec<u8> = prev.to_vec();
            for i in 0..rem {
                encrypted[full_len + i] ^= prev_copy[i];
            }
        }

        let mut ckc = Vec::with_capacity(CKC_HEADER_SIZE + encrypted.len());
        ckc.extend_from_slice(&CKC_VERSION.to_be_bytes());
        ckc.extend_from_slice(&0u32.to_be_bytes());
        ckc.extend_from_slice(&[0xaa; 8]);
        ckc.extend_from_slice(&header_iv);
        ckc.extend_from_slice(&(encrypted.len() as u32).to_be_bytes());
        ckc.extend_from_slice(&encrypted);
        ckc
    }

    fn encode_tllv(tag: u64, value: &[u8], len_b: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(TLLV_HEADER_SIZE + value.len());
        out.extend_from_slice(&tag.to_be_bytes());
        out.extend_from_slice(&(value.len() as u32).to_be_bytes());
        out.extend_from_slice(&(len_b as u32).to_be_bytes());
        out.extend_from_slice(value);
        out
    }

    #[test]
    fn gen_spc_round_trip_verifies_rsa_oaep_sha1_and_content_key_ctx() {
        let rsa = TestRsa1024::shared();
        let spki_cert = ParsedCertificate::from_bytes(&rsa.spki_pem).expect("parse SPKI PEM");
        let pkcs1_cert = ParsedCertificate::from_bytes(&rsa.pkcs1_pem).expect("parse PKCS#1 PEM");
        assert_eq!(spki_cert.n, pkcs1_cert.n);
        assert_eq!(spki_cert.e, pkcs1_cert.e);

        let kid: [u8; 16] = [
            0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0xfe, 0xdc, 0xba, 0x98, 0x76, 0x54,
            0x32, 0x10,
        ];
        let aes_key = *b"0123456789abcdef";
        let nonce = [0x42u8; 16];
        let oaep_seed = [0x77u8; SHA1_LEN];

        let spc_b64 =
            gen_spc_deterministic(&kid, &aes_key, &spki_cert, 1_700_000_000, nonce, oaep_seed)
                .expect("gen_spc");
        let spc = base64::engine::general_purpose::STANDARD
            .decode(&spc_b64)
            .expect("base64 decode");
        assert_eq!(spc.len(), SPC_TOTAL_SIZE);
        assert_eq!(&spc[0..8], b"bilibili");
        assert_eq!(u32::from_be_bytes(spc[8..12].try_into().unwrap()), 1);
        assert_eq!(u32::from_be_bytes(spc[12..16].try_into().unwrap()), 0);
        assert_eq!(
            u64::from_be_bytes(spc[16..24].try_into().unwrap()),
            1_700_000_000
        );
        assert_eq!(&spc[24..40], &nonce);

        let wrapped: [u8; RSA_1024_BYTES] = spc[40..168].try_into().unwrap();
        assert_eq!(rsa.oaep_sha1_decrypt(&wrapped), aes_key);

        let expected_sha1: [u8; SHA1_LEN] = Sha1::digest(&rsa.spki_pem).into();
        assert_eq!(&spc[168..188], &expected_sha1);
        assert_eq!(u32::from_be_bytes(spc[188..192].try_into().unwrap()), 48);

        let dec = Aes128Dec::new((&aes_key).into());
        let plain_ctx = aes_cbc_decrypt_no_pad(&dec, &nonce, &spc[192..240]);
        assert_eq!(&plain_ctx[0..8], &CONTENT_KEY_CTX_MAGIC);
        assert_eq!(u32::from_be_bytes(plain_ctx[8..12].try_into().unwrap()), 32);
        assert_eq!(
            u32::from_be_bytes(plain_ctx[12..16].try_into().unwrap()),
            32
        );

        let mut first_half: Block<Aes128Dec> = [0u8; 16].into();
        first_half.copy_from_slice(&plain_ctx[16..32]);
        dec.decrypt_block(&mut first_half);
        assert_eq!(first_half.as_slice(), b"0123456789abcdef");
        assert_eq!(&plain_ctx[32..48], b"fedcba9876543210");
    }

    #[test]
    fn parse_ckc_decrypts_content_key_and_rejects_malformed_inputs() {
        let aes_key = *b"a1b2c3d4e5f60718";
        let header_iv = [0x11u8; 16];
        let content_iv = [0x22u8; 16];
        let content_key = [0x33u8; 16];

        let enc = Aes128Enc::new((&aes_key).into());
        let mut enc_key: Block<Aes128Enc> = content_key.into();
        enc.encrypt_block(&mut enc_key);

        let mut magic_val = [0u8; 32];
        magic_val[..16].copy_from_slice(&content_iv);
        magic_val[16..32].copy_from_slice(&enc_key);

        // Include unknown TLLV before and non-16-byte-multiple unknown TLLV after.
        let mut tllv = encode_tllv(0x1111_2222_3333_4444, &[1, 2, 3, 4], 4);
        tllv.extend_from_slice(&encode_tllv(CKC_MAGIC_TAG, &magic_val, 32));
        tllv.extend_from_slice(&encode_tllv(0x9999_8888_7777_6666, &[9, 8, 7], 3));
        assert_ne!(tllv.len() % 16, 0, "exercise streaming CBC tail");

        let ckc = build_ckc(&aes_key, header_iv, &tllv);
        let parsed = parse_ckc(&ckc, &aes_key).expect("valid CKC");
        assert_eq!(parsed.iv, content_iv);
        assert_eq!(parsed.key, content_key);

        // Wrong version.
        let mut bad_ver = ckc.clone();
        bad_ver[3] = 2;
        assert!(parse_ckc(&bad_ver, &aes_key).is_err());

        // Length mismatch.
        let mut bad_len = ckc.clone();
        bad_len.push(0);
        assert!(parse_ckc(&bad_len, &aes_key).is_err());

        // Missing magic tag.
        let missing = build_ckc(&aes_key, header_iv, &encode_tllv(0x1234, &[1; 16], 16));
        assert!(parse_ckc(&missing, &aes_key).is_err());

        // Duplicate magic tag.
        let mut dup = encode_tllv(CKC_MAGIC_TAG, &magic_val, 32);
        dup.extend_from_slice(&encode_tllv(CKC_MAGIC_TAG, &magic_val, 32));
        assert!(parse_ckc(&build_ckc(&aes_key, header_iv, &dup), &aes_key).is_err());

        // Zero lenA must fail instead of looping forever.
        let zero_len = build_ckc(&aes_key, header_iv, &encode_tllv(0x1234, &[], 0));
        assert!(parse_ckc(&zero_len, &aes_key).is_err());

        // Truncated magic TLLV payloads (< 32 bytes) must fail rather than zero-pad keys.
        let short_16 = build_ckc(
            &aes_key,
            header_iv,
            &encode_tllv(CKC_MAGIC_TAG, &magic_val[..16], 16),
        );
        assert!(parse_ckc(&short_16, &aes_key).is_err());

        let short_len_b = build_ckc(
            &aes_key,
            header_iv,
            &encode_tllv(CKC_MAGIC_TAG, &magic_val, 31),
        );
        assert!(parse_ckc(&short_len_b, &aes_key).is_err());

        // len_b > len_a must fail.
        let len_b_gt_a = build_ckc(
            &aes_key,
            header_iv,
            &encode_tllv(CKC_MAGIC_TAG, &magic_val[..16], 32),
        );
        assert!(parse_ckc(&len_b_gt_a, &aes_key).is_err());
    }

    #[test]
    fn validate_drm_url_blocks_non_https_credentials_and_non_public_hosts() {
        assert!(validate_drm_url("https://api.live.bilibili.com/drm/license").is_ok());
        assert!(validate_drm_url("https://[2606:4700:4700::1111]/cert.pem").is_ok());

        for blocked in [
            "http://api.live.bilibili.com/drm/license",
            "https://user:pass@api.live.bilibili.com/drm/license",
            "https://user@api.live.bilibili.com/drm/license",
            "https://localhost/lic",
            "https://sub.localhost/lic",
            "https://foo.local/lic",
            "https://127.0.0.1/lic",
            "https://0x7f.0.0.1/lic",
            "https://10.0.0.1/lic",
            "https://172.16.0.1/lic",
            "https://192.168.1.1/lic",
            "https://100.64.0.1/lic",
            "https://169.254.169.254/latest",
            "https://192.0.2.1/lic",
            "https://198.18.0.1/lic",
            "https://[::1]/lic",
            "https://[::ffff:127.0.0.1]/lic",
            "https://[fe80::1]/lic",
            "https://[fc00::1]/lic",
            // Documentation range 2001:db8::/32
            "https://[2001:db8::1]/lic",
            // NAT64 well-known prefix 64:ff9b::/96
            "https://[64:ff9b::127.0.0.1]/lic",
            // 6to4 embedding 127.0.0.1 (0x7f00:0001)
            "https://[2002:7f00:0001::1]/lic",
            // Teredo embedding private server 10.0.0.1 (0x0a00:0001)
            "https://[2001:0000:0a00:0001:0000:0000:ffff:ffff]/lic",
            // Teredo embedding private inverted client 127.0.0.1 (~0x7f00 = 0x80ff, ~0x0001 = 0xfffe)
            "https://[2001:0000:0808:0808:0000:0000:80ff:fffe]/lic",
        ] {
            assert!(
                validate_drm_url(blocked).is_err(),
                "expected URL to be rejected: {blocked}"
            );
        }

        // Cookie host gating allows only bilibili.com and its subdomains.
        assert!(is_bilibili_cookie_host(
            &Url::parse("https://api.live.bilibili.com/drm/license").unwrap()
        ));
        assert!(is_bilibili_cookie_host(
            &Url::parse("https://bilibili.com/drm/license").unwrap()
        ));
        assert!(!is_bilibili_cookie_host(
            &Url::parse("https://i0.hdslb.com/cert.pem").unwrap()
        ));
        assert!(!is_bilibili_cookie_host(
            &Url::parse("https://evilbilibili.com/license").unwrap()
        ));
    }

    #[test]
    fn parse_bili_uri_kid_extracts_valid_non_zero_kids() {
        assert_eq!(
            parse_bili_uri_kid("bili://00112233445566778899aabbccddeeff"),
            Some([
                0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd,
                0xee, 0xff
            ])
        );
        assert_eq!(
            parse_bili_uri_kid("bili://00000000000000000000000000000000"),
            None
        );
        assert_eq!(
            parse_bili_uri_kid("skd://00112233445566778899aabbccddeeff"),
            None
        );
        assert_eq!(parse_bili_uri_kid("bili://short"), None);
    }

    #[tokio::test]
    async fn bili_drm_client_caches_cert_retries_transient_5xx_blocks_redirects_and_strips_tokens()
    {
        let rsa = TestRsa1024::shared();
        let expected_key = [0x5au8; 16];
        let cert_hits = Arc::new(AtomicUsize::new(0));
        let license_hits = Arc::new(AtomicUsize::new(0));
        let fail_first_cert = Arc::new(AtomicUsize::new(1));
        let fail_first_license = Arc::new(AtomicUsize::new(1));
        let saw_cookie_on_cert = Arc::new(AtomicBool::new(false));
        let saw_refresh_token_on_license = Arc::new(AtomicBool::new(false));
        let saw_sessdata_on_license = Arc::new(AtomicBool::new(false));
        let redirect_target_hit = Arc::new(AtomicBool::new(false));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let cert_hits_srv = Arc::clone(&cert_hits);
        let license_hits_srv = Arc::clone(&license_hits);
        let fail_first_cert_srv = Arc::clone(&fail_first_cert);
        let fail_first_lic_srv = Arc::clone(&fail_first_license);
        let saw_cookie_on_cert_srv = Arc::clone(&saw_cookie_on_cert);
        let saw_refresh_srv = Arc::clone(&saw_refresh_token_on_license);
        let saw_sessdata_srv = Arc::clone(&saw_sessdata_on_license);
        let redirect_target_srv = Arc::clone(&redirect_target_hit);

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let cert_hits = Arc::clone(&cert_hits_srv);
                let license_hits = Arc::clone(&license_hits_srv);
                let fail_first_cert = Arc::clone(&fail_first_cert_srv);
                let fail_first_lic = Arc::clone(&fail_first_lic_srv);
                let saw_cookie_on_cert = Arc::clone(&saw_cookie_on_cert_srv);
                let saw_refresh = Arc::clone(&saw_refresh_srv);
                let saw_sessdata = Arc::clone(&saw_sessdata_srv);
                let redirect_target = Arc::clone(&redirect_target_srv);

                tokio::spawn(async move {
                    let mut req_buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let header_end = loop {
                        let n = stream.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        req_buf.extend_from_slice(&tmp[..n]);
                        if let Some(pos) = req_buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break pos + 4;
                        }
                    };
                    let header_str = String::from_utf8_lossy(&req_buf[..header_end]).to_string();
                    let content_len = header_str
                        .lines()
                        .find_map(|line| {
                            let (k, v) = line.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    let cookie_header = header_str.lines().find_map(|line| {
                        let (k, v) = line.split_once(':')?;
                        k.eq_ignore_ascii_case("cookie")
                            .then(|| v.trim().to_owned())
                    });
                    while req_buf.len() < header_end + content_len {
                        let n = stream.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        req_buf.extend_from_slice(&tmp[..n]);
                    }

                    let first_line = header_str.lines().next().unwrap_or("");
                    let path = first_line.split_whitespace().nth(1).unwrap_or("");

                    let (status, extra_header, body) = if path == "/cert.pem" {
                        if cookie_header.is_some() {
                            saw_cookie_on_cert.store(true, Ordering::SeqCst);
                        }
                        let hit = cert_hits.fetch_add(1, Ordering::SeqCst);
                        if hit == 0 && fail_first_cert.swap(0, Ordering::SeqCst) == 1 {
                            ("503 Service Unavailable", "", b"transient cert".to_vec())
                        } else {
                            ("200 OK", "", rsa.spki_pem.clone())
                        }
                    } else if path == "/cert-redirect" {
                        (
                            "302 Found",
                            "Location: http://127.0.0.1/internal-secret\r\n",
                            Vec::new(),
                        )
                    } else if path == "/internal-secret" {
                        redirect_target.store(true, Ordering::SeqCst);
                        ("200 OK", "", b"should-never-be-contacted".to_vec())
                    } else if path == "/license-ok" {
                        if let Some(ref c) = cookie_header {
                            if c.contains("SESSDATA=ok") {
                                saw_sessdata.store(true, Ordering::SeqCst);
                            }
                            if c.contains("refresh_token") {
                                saw_refresh.store(true, Ordering::SeqCst);
                            }
                        }
                        let hit = license_hits.fetch_add(1, Ordering::SeqCst);
                        if hit == 0 && fail_first_lic.swap(0, Ordering::SeqCst) == 1 {
                            ("502 Bad Gateway", "", b"transient".to_vec())
                        } else {
                            let body_slice = &req_buf[header_end..];
                            let v: serde_json::Value = serde_json::from_slice(body_slice).unwrap();
                            let spc_b64 = v["spc"].as_str().unwrap();
                            let spc = base64::engine::general_purpose::STANDARD
                                .decode(spc_b64)
                                .unwrap();
                            let wrapped: [u8; RSA_1024_BYTES] = spc[40..168].try_into().unwrap();
                            let aes_key: [u8; 16] =
                                rsa.oaep_sha1_decrypt(&wrapped).try_into().unwrap();

                            let enc = Aes128Enc::new((&aes_key).into());
                            let mut enc_key: Block<Aes128Enc> = expected_key.into();
                            enc.encrypt_block(&mut enc_key);
                            let mut magic_val = [0u8; 32];
                            magic_val[..16].copy_from_slice(&[0x33; 16]);
                            magic_val[16..32].copy_from_slice(&enc_key);
                            let tllv = encode_tllv(CKC_MAGIC_TAG, &magic_val, 32);
                            let ckc = build_ckc(&aes_key, [0x12; 16], &tllv);
                            let ckc_b64 = base64::engine::general_purpose::STANDARD.encode(ckc);
                            let json = serde_json::json!({
                                "status": 200,
                                "ckc": ckc_b64,
                            });
                            ("200 OK", "", serde_json::to_vec(&json).unwrap())
                        }
                    } else if path == "/license-403" {
                        license_hits.fetch_add(1, Ordering::SeqCst);
                        ("403 Forbidden", "", b"forbidden".to_vec())
                    } else if path == "/license-redirect" {
                        (
                            "307 Temporary Redirect",
                            "Location: http://127.0.0.1/internal-secret\r\n",
                            Vec::new(),
                        )
                    } else {
                        ("404 Not Found", "", Vec::new())
                    };

                    let resp = format!(
                        "HTTP/1.1 {status}\r\n{extra_header}Content-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                    let _ = stream.write_all(&body).await;
                });
            }
        });

        // 1. Transient 503 on cert + transient 502 on license both recover within 3 attempts,
        //    cert receives no cookies, license receives SESSDATA without refresh_token.
        let ok_info = BiliDrmStreamInfo {
            license_url: format!("http://{addr}/license-ok"),
            certificate_url: format!("http://{addr}/cert.pem"),
            drm_uri: None,
        };
        let drm = BiliDrmClient::new_for_test(
            &ok_info,
            Some("SESSDATA=ok; refresh_token=super_secret_token".into()),
        )
        .unwrap();

        let kid1 = [0x01u8; 16];
        let kid2 = [0x02u8; 16];
        assert_eq!(drm.fetch_content_key(&kid1).await.unwrap(), expected_key);
        assert_eq!(drm.fetch_content_key(&kid2).await.unwrap(), expected_key);
        assert_eq!(
            cert_hits.load(Ordering::SeqCst),
            2,
            "cert retried once after 503 then stayed cached"
        );
        assert_eq!(license_hits.load(Ordering::SeqCst), 3);
        assert!(
            !saw_cookie_on_cert.load(Ordering::SeqCst),
            "cookies must never be sent to certificate_url"
        );
        assert!(saw_sessdata_on_license.load(Ordering::SeqCst));
        assert!(
            !saw_refresh_token_on_license.load(Ordering::SeqCst),
            "refresh_token must be stripped from cookies"
        );

        // 2. 403 must fail fast without retrying.
        license_hits.store(0, Ordering::SeqCst);
        let denied_info = BiliDrmStreamInfo {
            license_url: format!("http://{addr}/license-403"),
            certificate_url: format!("http://{addr}/cert.pem"),
            drm_uri: None,
        };
        let denied = BiliDrmClient::new_for_test(&denied_info, None).unwrap();
        let err = denied.fetch_content_key(&kid1).await.unwrap_err();
        assert!(matches!(
            err,
            BiliDrmError::Unauthorized { status: 403, .. }
        ));
        assert_eq!(license_hits.load(Ordering::SeqCst), 1, "no retry on 403");

        // 3. 3xx redirects on certificate or license must be rejected BEFORE dialling target.
        let cert_redir_info = BiliDrmStreamInfo {
            license_url: format!("http://{addr}/license-ok"),
            certificate_url: format!("http://{addr}/cert-redirect"),
            drm_uri: None,
        };
        let cert_redir = BiliDrmClient::new_for_test(&cert_redir_info, None).unwrap();
        assert!(matches!(
            cert_redir.fetch_content_key(&kid1).await,
            Err(BiliDrmError::UnsafeUrl { .. })
        ));

        let lic_redir_info = BiliDrmStreamInfo {
            license_url: format!("http://{addr}/license-redirect"),
            certificate_url: format!("http://{addr}/cert.pem"),
            drm_uri: None,
        };
        let lic_redir = BiliDrmClient::new_for_test(&lic_redir_info, None).unwrap();
        assert!(matches!(
            lic_redir.fetch_content_key(&kid1).await,
            Err(BiliDrmError::UnsafeUrl { .. })
        ));
        assert!(
            !redirect_target_hit.load(Ordering::SeqCst),
            "redirect target must never be contacted"
        );

        server.abort();
    }
}
