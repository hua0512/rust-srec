//! Ordered CENC decryption sink wrapping [`AssemblerSink`].
//!
//! Because [`crate::segment_engine::assembler::SequenceAssembler`] guarantees
//! that every fMP4 initialization segment is delivered immediately before the
//! media segments it governs, decrypting here always has the authoritative
//! `moov` protection metadata (`tenc`/`schm`/`seig`/`pssh`) available without
//! racing concurrent segment downloads.

use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use bytes::Bytes;
use mp4::cenc::{
    CencError, ContentKey, InitEncryptionInfo, KeyId, PreparedMediaSegment, ProtectionScheme,
    PsshBox, decrypt_init, format_kid, parse_pssh_box,
};

use crate::DownloadError;
use crate::drm::{KeyProvider, KeyRequest, ManifestKey, parse_key_id};
use crate::segment_engine::assembler::{AssembledItem, AssemblerSink, SinkError};
use crate::segment_engine::crypto::CryptoExecutor;
use crate::segment_engine::descriptor::{EncryptionMethod, SegmentDescriptor, SegmentMeta};
use crate::segment_engine::metrics::PerformanceMetrics;
use crate::segment_engine::payload::SegmentPayload;

/// Default TTL for resolved DRM keys in the single-flight cache.
pub(crate) const DEFAULT_DRM_KEY_CACHE_TTL: Duration = Duration::from_secs(60 * 60);
/// Default maximum cached DRM keys.
pub(crate) const DEFAULT_DRM_KEY_CACHE_MAX_ENTRIES: u64 = 128;

/// Single-flight TTL cache of resolved DRM keys shared across tracks of a session.
#[derive(Clone)]
pub(crate) struct CencKeyCache {
    provider: Arc<dyn KeyProvider>,
    cache: moka::future::Cache<KeyId, ContentKey>,
}

impl CencKeyCache {
    pub(crate) fn new(provider: Arc<dyn KeyProvider>, ttl: Duration, max_entries: u64) -> Self {
        Self {
            provider,
            cache: moka::future::Cache::builder()
                .max_capacity(max_entries.max(1))
                .time_to_live(ttl)
                .build(),
        }
    }

    /// Fast-path lookup for a cached non-zero KID without constructing a
    /// [`KeyRequest`]. Returns `None` on cache miss or for all-zero KIDs.
    pub(crate) async fn get_cached(&self, kid: &KeyId) -> Option<ContentKey> {
        if *kid == [0u8; 16] {
            return None;
        }
        self.cache.get(kid).await
    }

    /// Resolve the content key for `request.kid`, coalescing concurrent lookups
    /// for the same non-zero KID across tracks. Missing keys, provider errors,
    /// and all-zero KIDs (`[0u8; 16]`) are never cached so tracks or rotated
    /// keys that omit a non-zero KID cannot collide.
    pub(crate) async fn resolve(&self, request: KeyRequest) -> Result<ContentKey, DownloadError> {
        let kid = request.kid;
        if kid == [0u8; 16] {
            return self.resolve_uncached(&request).await;
        }
        let provider = Arc::clone(&self.provider);
        let entry = self
            .cache
            .entry(kid)
            .or_try_insert_with(async move { resolve_from_provider(&*provider, &request).await })
            .await
            .map_err(|err| match err.as_ref() {
                DownloadError::Decryption { reason } => DownloadError::Decryption {
                    reason: reason.clone(),
                },
                DownloadError::Unsupported { protocol, feature } => DownloadError::Unsupported {
                    protocol,
                    feature: feature.clone(),
                },
                DownloadError::Configuration { reason } => DownloadError::Configuration {
                    reason: reason.clone(),
                },
                DownloadError::HttpStatus {
                    status,
                    url,
                    operation,
                } => DownloadError::HttpStatus {
                    status: *status,
                    url: url.clone(),
                    operation,
                },
                DownloadError::RateLimited {
                    status,
                    url,
                    operation,
                    retry_in,
                } => DownloadError::RateLimited {
                    status: *status,
                    url: url.clone(),
                    operation,
                    retry_in: *retry_in,
                },
                DownloadError::Network { source } => DownloadError::StreamNetwork {
                    reason: format!(
                        "DRM key provider network error for KID {}: {source}",
                        format_kid(&kid)
                    ),
                },
                DownloadError::StreamNetwork { reason } => DownloadError::StreamNetwork {
                    reason: reason.clone(),
                },
                DownloadError::Timeout { reason } => DownloadError::Timeout {
                    reason: reason.clone(),
                },
                DownloadError::Cancelled => DownloadError::Cancelled,
                other => DownloadError::Decryption {
                    reason: format!(
                        "DRM key provider failed for KID {}: {other}",
                        format_kid(&kid)
                    ),
                },
            })?;
        Ok(entry.into_value())
    }

    async fn resolve_uncached(&self, request: &KeyRequest) -> Result<ContentKey, DownloadError> {
        resolve_from_provider(&*self.provider, request).await
    }
}

async fn resolve_from_provider(
    provider: &dyn KeyProvider,
    request: &KeyRequest,
) -> Result<ContentKey, DownloadError> {
    match provider.resolve_key(request).await? {
        Some(key) => Ok(key),
        None => Err(DownloadError::Decryption {
            reason: format!(
                "no DRM decryption key available for KID {}",
                format_kid(&request.kid)
            ),
        }),
    }
}

/// Manifest-derived DRM metadata attached to a DASH Representation or HLS segment.
#[derive(Default)]
struct ManifestDrmContext {
    kid: Option<KeyId>,
    pssh_boxes: Vec<PsshBox>,
    key_uri: Option<String>,
    key_format: Option<String>,
    manifest_keys: Vec<ManifestKey>,
}

struct ActiveCencInit {
    info: Arc<InitEncryptionInfo>,
    manifest: ManifestDrmContext,
    /// Clear rewritten `Mp4Init` held until the first media segment under it
    /// decrypts cleanly, so a missing key fails without emitting a stray init.
    pending_clear_init: Option<SegmentPayload>,
}

/// [`AssemblerSink`] decorator that decrypts CENC-protected fMP4 initialization
/// and media segments in sequence order before forwarding them downstream.
pub(crate) struct CencDecryptSink<S> {
    inner: S,
    key_cache: Arc<CencKeyCache>,
    crypto: CryptoExecutor,
    metrics: Option<Arc<PerformanceMetrics>>,
    protocol: &'static str,
    active_init: Option<ActiveCencInit>,
}

impl<S: AssemblerSink> CencDecryptSink<S> {
    pub(crate) fn new(
        inner: S,
        key_cache: Arc<CencKeyCache>,
        crypto: CryptoExecutor,
        metrics: Option<Arc<PerformanceMetrics>>,
        protocol: &'static str,
    ) -> Self {
        Self {
            inner,
            key_cache,
            crypto,
            metrics,
            protocol,
            active_init: None,
        }
    }

    async fn handle_init(
        &mut self,
        data: Bytes,
        descriptor: Arc<SegmentDescriptor>,
    ) -> Result<(), SinkError> {
        let expects_cenc = self.protocol == "dash" || descriptor_expects_cenc(&descriptor);
        let parsed = match decrypt_init(&data) {
            Ok(dec) => dec,
            Err(err) if expects_cenc => {
                return Err(SinkError::Failed(map_cenc_error(err, self.protocol)));
            }
            Err(_) => {
                // Non-CENC HLS init (e.g. non-ISOBMFF test/edge payload) passes through.
                self.active_init = None;
                return self
                    .inner
                    .send(Ok(AssembledItem::Payload(SegmentPayload::Mp4Init {
                        data,
                        descriptor,
                    })))
                    .await;
            }
        };

        let manifest = extract_manifest_drm_context(&descriptor);
        let is_encrypted = parsed.info.is_encrypted;
        let clear_payload = SegmentPayload::Mp4Init {
            data: parsed.data,
            descriptor,
        };

        self.active_init = Some(ActiveCencInit {
            info: Arc::new(parsed.info),
            manifest,
            pending_clear_init: is_encrypted.then(|| clear_payload.clone()),
        });

        if !is_encrypted {
            self.inner
                .send(Ok(AssembledItem::Payload(clear_payload)))
                .await?;
        }
        Ok(())
    }

    async fn handle_media(
        &mut self,
        data: Bytes,
        descriptor: Arc<SegmentDescriptor>,
    ) -> Result<(), SinkError> {
        let Some(active) = self.active_init.as_ref() else {
            if descriptor_expects_cenc(&descriptor) {
                return Err(SinkError::Failed(DownloadError::Decryption {
                    reason: "CENC media segment arrived without an initialization segment"
                        .to_owned(),
                }));
            }
            return self
                .inner
                .send(Ok(AssembledItem::Payload(SegmentPayload::Mp4Media {
                    data,
                    descriptor,
                })))
                .await;
        };

        if !active.info.is_encrypted {
            return self
                .inner
                .send(Ok(AssembledItem::Payload(SegmentPayload::Mp4Media {
                    data,
                    descriptor,
                })))
                .await;
        }

        let prepared = PreparedMediaSegment::parse(&active.info, data)
            .map_err(|err| SinkError::Failed(map_cenc_error(err, self.protocol)))?;

        if !prepared.needs_decryption() {
            self.flush_pending_init().await?;
            return self
                .inner
                .send(Ok(AssembledItem::Payload(SegmentPayload::Mp4Media {
                    data: prepared.into_bytes(),
                    descriptor,
                })))
                .await;
        }

        let keys =
            resolve_segment_keys(&self.key_cache, active, &descriptor, prepared.key_info()).await?;

        let started = Instant::now();
        let init_info = Arc::clone(&active.info);
        let protocol = self.protocol;
        let decrypted = self
            .crypto
            .run_blocking(move || {
                prepared
                    .decrypt(&init_info, &keys)
                    .map_err(|err| map_cenc_error(err, protocol))
            })
            .await
            .map_err(SinkError::Failed)?;

        if let Some(metrics) = &self.metrics {
            metrics.record_decryption(decrypted.len() as u64, started.elapsed().as_millis() as u64);
        }

        self.flush_pending_init().await?;

        self.inner
            .send(Ok(AssembledItem::Payload(SegmentPayload::Mp4Media {
                data: decrypted,
                descriptor,
            })))
            .await
    }

    async fn flush_pending_init(&mut self) -> Result<(), SinkError> {
        if let Some(pending_init) = self
            .active_init
            .as_mut()
            .and_then(|init| init.pending_clear_init.take())
        {
            self.inner
                .send(Ok(AssembledItem::Payload(pending_init)))
                .await?;
        }
        Ok(())
    }
}

impl<S: AssemblerSink> AssemblerSink for CencDecryptSink<S> {
    async fn send(&mut self, item: Result<AssembledItem, DownloadError>) -> Result<(), SinkError> {
        match item {
            Err(err) => {
                if let Some(active) = &mut self.active_init {
                    active.pending_clear_init = None;
                }
                self.inner.send(Err(err)).await
            }
            Ok(AssembledItem::Payload(SegmentPayload::Mp4Init { data, descriptor })) => {
                self.handle_init(data, descriptor).await
            }
            Ok(AssembledItem::Payload(SegmentPayload::Mp4Media { data, descriptor })) => {
                self.handle_media(data, descriptor).await
            }
            Ok(AssembledItem::Payload(
                payload @ (SegmentPayload::Ts { .. } | SegmentPayload::TsInit { .. }),
            )) => {
                if descriptor_expects_cenc(payload.descriptor()) {
                    return Err(SinkError::Failed(DownloadError::Unsupported {
                        protocol: self.protocol,
                        feature: "MPEG-TS SAMPLE-AES decryption (only fMP4 CENC is supported)"
                            .to_owned(),
                    }));
                }
                self.inner.send(Ok(AssembledItem::Payload(payload))).await
            }
            Ok(item @ (AssembledItem::Discontinuity | AssembledItem::StreamEnded)) => {
                if let Some(active) = &mut self.active_init {
                    active.pending_clear_init = None;
                }
                self.inner.send(Ok(item)).await
            }
            Ok(other) => self.inner.send(Ok(other)).await,
        }
    }
}

struct KeyRequestContext {
    scheme: Option<ProtectionScheme>,
    pssh_boxes: Vec<PsshBox>,
    key_uri: Option<String>,
    key_format: Option<String>,
    manifest_keys: Vec<ManifestKey>,
}

impl KeyRequestContext {
    fn build(
        active: &ActiveCencInit,
        descriptor: &SegmentDescriptor,
        media_info: &mp4::cenc::MediaKeyInfo,
    ) -> Self {
        let seg_ctx = extract_manifest_drm_context(descriptor);
        let mut pssh_boxes = Vec::new();
        for pssh in active
            .manifest
            .pssh_boxes
            .iter()
            .chain(seg_ctx.pssh_boxes.iter())
            .chain(active.info.pssh_boxes.iter())
            .chain(media_info.pssh_boxes.iter())
        {
            if !pssh_boxes.contains(pssh) {
                pssh_boxes.push(pssh.clone());
            }
        }
        let scheme = media_info
            .schemes
            .first()
            .copied()
            .or_else(|| first_track_scheme(&active.info));
        let key_uri = seg_ctx.key_uri.or_else(|| active.manifest.key_uri.clone());
        let key_format = seg_ctx
            .key_format
            .or_else(|| active.manifest.key_format.clone());
        let manifest_keys = if !seg_ctx.manifest_keys.is_empty() {
            seg_ctx.manifest_keys
        } else {
            active.manifest.manifest_keys.clone()
        };
        Self {
            scheme,
            pssh_boxes,
            key_uri,
            key_format,
            manifest_keys,
        }
    }

    fn request_for(&self, kid: KeyId) -> KeyRequest {
        KeyRequest {
            kid,
            scheme: self.scheme,
            pssh_boxes: self.pssh_boxes.clone(),
            key_uri: self.key_uri.clone(),
            key_format: self.key_format.clone(),
            manifest_keys: self.manifest_keys.clone(),
        }
    }
}

async fn resolve_segment_keys(
    key_cache: &CencKeyCache,
    active: &ActiveCencInit,
    descriptor: &SegmentDescriptor,
    media_info: &mp4::cenc::MediaKeyInfo,
) -> Result<Vec<(KeyId, ContentKey)>, SinkError> {
    if media_info.required_kids.is_empty() {
        return Ok(Vec::new());
    }

    let mut resolved = Vec::with_capacity(media_info.required_kids.len());
    let mut manifest_kid: Option<Option<KeyId>> = None;
    let mut req_ctx: Option<KeyRequestContext> = None;

    for &required_kid in &media_info.required_kids {
        // When `moov/tenc` leaves `default_KID` all-zero (common with HLS
        // FairPlay `cbcs` + `#EXT-X-KEY` `KEYID` or DASH `cenc:default_KID`),
        // resolve via the manifest KID while indexing the returned slice by the box KID.
        let lookup_kid = if required_kid == [0u8; 16] {
            let fallback = *manifest_kid
                .get_or_insert_with(|| segment_manifest_kid(descriptor).or(active.manifest.kid));
            fallback.unwrap_or([0u8; 16])
        } else {
            required_kid
        };

        if let Some(cached) = key_cache.get_cached(&lookup_kid).await {
            resolved.push((required_kid, cached));
            continue;
        }

        let ctx =
            req_ctx.get_or_insert_with(|| KeyRequestContext::build(active, descriptor, media_info));
        let key = key_cache
            .resolve(ctx.request_for(lookup_kid))
            .await
            .map_err(SinkError::Failed)?;
        resolved.push((required_kid, key));
    }

    Ok(resolved)
}

/// Extract only the non-zero manifest KID for `descriptor` without allocating
/// PSSH boxes or cloning key URI strings.
fn segment_manifest_kid(descriptor: &SegmentDescriptor) -> Option<KeyId> {
    match &descriptor.meta {
        SegmentMeta::Dash(meta) => meta
            .content_protection
            .as_ref()
            .and_then(|cp| cp.default_kid)
            .filter(|&k| k != [0u8; 16]),
        SegmentMeta::Hls(seg) => {
            let iter = if !seg.keys.is_empty() {
                seg.keys.as_slice()
            } else {
                seg.key.as_slice()
            };
            iter.iter()
                .filter(|key| key.method.is_sample_aes_cenc())
                .find_map(|key| {
                    let raw = key.keyid.as_deref()?;
                    let parsed = parse_key_id(raw).ok()?;
                    (parsed != [0u8; 16]).then_some(parsed)
                })
        }
    }
}

fn descriptor_expects_cenc(descriptor: &SegmentDescriptor) -> bool {
    if descriptor
        .encryption
        .as_ref()
        .is_some_and(|e| e.method == EncryptionMethod::SampleAesCenc)
    {
        return true;
    }
    match &descriptor.meta {
        SegmentMeta::Hls(seg) => seg
            .key
            .as_ref()
            .is_some_and(|k| k.method.is_sample_aes_cenc()),
        SegmentMeta::Dash(meta) => meta.content_protection.is_some(),
    }
}

fn first_track_scheme(info: &InitEncryptionInfo) -> Option<ProtectionScheme> {
    info.tracks
        .iter()
        .flat_map(|t| t.sample_entries.iter().flatten())
        .map(|entry| entry.scheme)
        .next()
}

fn extract_manifest_drm_context(descriptor: &SegmentDescriptor) -> ManifestDrmContext {
    match &descriptor.meta {
        SegmentMeta::Dash(meta) => {
            let Some(cp) = meta.content_protection.as_ref() else {
                return ManifestDrmContext::default();
            };
            ManifestDrmContext {
                kid: cp.default_kid.filter(|&k| k != [0u8; 16]),
                pssh_boxes: cp.pssh_boxes.clone(),
                key_uri: None,
                key_format: None,
                manifest_keys: Vec::new(),
            }
        }
        SegmentMeta::Hls(seg) => {
            let mut ctx = ManifestDrmContext::default();
            let iter = if !seg.keys.is_empty() {
                seg.keys.as_slice()
            } else {
                seg.key.as_slice()
            };
            for key in iter {
                if !key.method.is_sample_aes_cenc() {
                    continue;
                }
                let parsed_kid = key
                    .keyid
                    .as_deref()
                    .and_then(|raw| parse_key_id(raw).ok())
                    .filter(|&k| k != [0u8; 16]);
                if ctx.kid.is_none() {
                    ctx.kid = parsed_kid;
                }
                if ctx.key_uri.is_none() {
                    ctx.key_uri = key.uri.clone();
                }
                if ctx.key_format.is_none() {
                    ctx.key_format = key.keyformat.clone();
                }
                let entry = ManifestKey {
                    uri: key.uri.clone(),
                    key_format: key.keyformat.clone(),
                    key_id: parsed_kid,
                };
                if !ctx.manifest_keys.contains(&entry) {
                    ctx.manifest_keys.push(entry);
                }
                if let Some(uri) = key.uri.as_deref()
                    && let Some(box_parsed) = parse_data_uri_pssh(uri)
                    && !ctx.pssh_boxes.contains(&box_parsed)
                {
                    ctx.pssh_boxes.push(box_parsed);
                }
            }
            ctx
        }
    }
}

/// Extract a `pssh` box from an HLS `data:[<mediatype>];base64,<payload>` URI
/// (used by Widevine HLS `#EXT-X-KEY` tags).
fn parse_data_uri_pssh(uri: &str) -> Option<PsshBox> {
    let rest = uri.strip_prefix("data:")?;
    let (meta, payload) = rest.split_once(',')?;
    if !meta.to_ascii_lowercase().ends_with(";base64") {
        return None;
    }
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(payload.trim())
        .ok()?;
    parse_pssh_box(&Bytes::from(decoded)).ok()
}

fn map_cenc_error(err: CencError, protocol: &'static str) -> DownloadError {
    match err {
        CencError::UnsupportedScheme { .. } | CencError::UnsupportedProtection { .. } => {
            DownloadError::Unsupported {
                protocol,
                feature: err.to_string(),
            }
        }
        other => DownloadError::Decryption {
            reason: other.to_string(),
        },
    }
}
