//! Bilibili live DRM (BiliDRM) key provider implementing [`DrmKeyProvider`] via
//! `platforms-parser`.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use futures::future::BoxFuture;
use parking_lot::Mutex;
use platforms_parser::extractor::platforms::bilibili::drm::{
    BiliDrmClient, BiliDrmError, BiliDrmStreamInfo, parse_bili_uri_kid,
};

use crate::downloader::engine::{
    DownloadFailureKind, DrmKeyError, DrmKeyProvider, DrmKeyRequest, EngineStartError,
};
use srec_core::domain::proxy::ProxyTarget;

/// Maximum entries cached locally for zero-`tenc`-KID streams whose KID is
/// resolved from a `bili://` manifest URI (outside `mesio`'s non-zero KID cache).
const FALLBACK_KEY_CACHE_MAX_ENTRIES: usize = 64;

trait BiliKeyFetcher: Send + Sync + fmt::Debug {
    fn license_url(&self) -> &str;

    fn fetch_key<'a>(
        &'a self,
        kid: &'a [u8; 16],
    ) -> BoxFuture<'a, std::result::Result<[u8; 16], BiliDrmError>>;
}

#[derive(Debug)]
struct RealBiliKeyFetcher {
    client: BiliDrmClient,
    license_url: String,
}

impl BiliKeyFetcher for RealBiliKeyFetcher {
    fn license_url(&self) -> &str {
        &self.license_url
    }

    fn fetch_key<'a>(
        &'a self,
        kid: &'a [u8; 16],
    ) -> BoxFuture<'a, std::result::Result<[u8; 16], BiliDrmError>> {
        Box::pin(async move { self.client.fetch_content_key(kid).await })
    }
}

/// Dynamic [`DrmKeyProvider`] backed by Bilibili's BiliDRM license negotiation.
pub(crate) struct BiliDrmKeyProvider {
    fetcher: Arc<dyn BiliKeyFetcher>,
    stream_drm_uri: Option<String>,
    fallback_cache: Mutex<HashMap<[u8; 16], [u8; 16]>>,
}

impl fmt::Debug for BiliDrmKeyProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BiliDrmKeyProvider")
            .field("fetcher", &self.fetcher)
            .field("has_stream_drm_uri", &self.stream_drm_uri.is_some())
            .finish()
    }
}

impl BiliDrmKeyProvider {
    /// Construct a [`BiliDrmKeyProvider`] routed over `proxy` with the download's
    /// authentication cookies and headers.
    pub(crate) fn for_download(
        info: &BiliDrmStreamInfo,
        proxy: &ProxyTarget,
        cookies: Option<String>,
        headers: Vec<(String, String)>,
    ) -> std::result::Result<Self, EngineStartError> {
        let drm_client = BiliDrmClient::new(proxy, info, cookies, headers).map_err(|error| {
            EngineStartError::new(
                DownloadFailureKind::Configuration,
                format!("Invalid BiliDRM configuration: {error}"),
            )
        })?;
        Ok(Self {
            fetcher: Arc::new(RealBiliKeyFetcher {
                client: drm_client,
                license_url: info.license_url.clone(),
            }),
            stream_drm_uri: info.drm_uri.clone(),
            fallback_cache: Mutex::new(HashMap::new()),
        })
    }

    #[cfg(test)]
    fn with_fetcher(fetcher: Arc<dyn BiliKeyFetcher>, stream_drm_uri: Option<String>) -> Self {
        Self {
            fetcher,
            stream_drm_uri,
            fallback_cache: Mutex::new(HashMap::new()),
        }
    }
}

impl DrmKeyProvider for BiliDrmKeyProvider {
    fn resolve_key<'a>(
        &'a self,
        request: &'a DrmKeyRequest,
    ) -> BoxFuture<'a, std::result::Result<Option<[u8; 16]>, DrmKeyError>> {
        Box::pin(async move {
            let needs_local_cache = request.kid == [0u8; 16];
            let Some(kid) = resolve_effective_kid(request, self.stream_drm_uri.as_deref()) else {
                return Ok(None);
            };

            if needs_local_cache && let Some(&cached) = self.fallback_cache.lock().get(&kid) {
                return Ok(Some(cached));
            }

            let key = self
                .fetcher
                .fetch_key(&kid)
                .await
                .map_err(|err| map_bili_drm_error(err, self.fetcher.license_url()))?;

            if needs_local_cache {
                let mut cache = self.fallback_cache.lock();
                if cache.len() >= FALLBACK_KEY_CACHE_MAX_ENTRIES && !cache.contains_key(&kid) {
                    cache.clear();
                }
                cache.insert(kid, key);
            }

            Ok(Some(key))
        })
    }
}

fn resolve_effective_kid(
    request: &DrmKeyRequest,
    stream_drm_uri: Option<&str>,
) -> Option<[u8; 16]> {
    if request.kid != [0u8; 16] {
        return Some(request.kid);
    }
    // Prefer explicit `bili://<32hex>` URIs across all active manifest key tags,
    // then any non-zero parsed manifest KEYID, then the first key_uri, then the
    // playinfo-level `drm_uri`.
    if let Some(kid) = request
        .manifest_keys
        .iter()
        .find_map(|entry| entry.uri.as_deref().and_then(parse_bili_uri_kid))
    {
        return Some(kid);
    }
    if let Some(kid) = request
        .manifest_keys
        .iter()
        .find_map(|entry| entry.key_id.filter(|&k| k != [0u8; 16]))
    {
        return Some(kid);
    }
    if let Some(kid) = request.key_uri.as_deref().and_then(parse_bili_uri_kid) {
        return Some(kid);
    }
    stream_drm_uri.and_then(parse_bili_uri_kid)
}

fn map_bili_drm_error(error: BiliDrmError, license_url: &str) -> DrmKeyError {
    match error {
        BiliDrmError::Unauthorized { status, message } => DrmKeyError::Unauthorized {
            status,
            url: license_url.to_owned(),
            message,
        },
        BiliDrmError::RateLimited {
            status,
            retry_after,
        } => DrmKeyError::RateLimited {
            status,
            url: license_url.to_owned(),
            retry_after,
        },
        BiliDrmError::UnsafeUrl { reason }
        | BiliDrmError::InvalidCertificate { reason }
        | BiliDrmError::LicenseRejected {
            message: reason, ..
        } => DrmKeyError::Unsupported(reason),
        BiliDrmError::Timeout { reason } => DrmKeyError::Timeout(reason),
        BiliDrmError::Network { reason } => DrmKeyError::Network(reason),
        BiliDrmError::Protocol { reason } => DrmKeyError::Decryption(reason),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::downloader::engine::DrmManifestKey;

    #[derive(Debug)]
    struct StubFetcher {
        calls: AtomicUsize,
        key: [u8; 16],
    }

    impl BiliKeyFetcher for StubFetcher {
        fn license_url(&self) -> &str {
            "https://api.live.bilibili.com/drm/license"
        }

        fn fetch_key<'a>(
            &'a self,
            _kid: &'a [u8; 16],
        ) -> BoxFuture<'a, std::result::Result<[u8; 16], BiliDrmError>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let key = self.key;
            Box::pin(async move { Ok(key) })
        }
    }

    #[tokio::test]
    async fn bili_drm_provider_resolves_multi_drm_bili_uri_and_caches_zero_kid_lookups() {
        let fetcher = Arc::new(StubFetcher {
            calls: AtomicUsize::new(0),
            key: [0x77; 16],
        });
        let provider = BiliDrmKeyProvider::with_fetcher(fetcher.clone(), None);

        // Multi-DRM playlist where FairPlay appears before BiliDRM and `tenc` KID is zero.
        let req = DrmKeyRequest {
            kid: [0u8; 16],
            key_uri: Some("skd://fairplay-key".to_owned()),
            key_format: Some("com.apple.streamingkeydelivery".to_owned()),
            manifest_keys: vec![
                DrmManifestKey {
                    uri: Some("skd://fairplay-key".to_owned()),
                    key_format: Some("com.apple.streamingkeydelivery".to_owned()),
                    key_id: None,
                },
                DrmManifestKey {
                    uri: Some("bili://00112233445566778899aabbccddeeff".to_owned()),
                    key_format: Some("com.bilibili.drm".to_owned()),
                    key_id: None,
                },
            ],
        };

        assert_eq!(provider.resolve_key(&req).await.unwrap(), Some([0x77; 16]));
        // Second call with the same zero-tenc KID hits the local fallback cache.
        assert_eq!(provider.resolve_key(&req).await.unwrap(), Some([0x77; 16]));
        assert_eq!(fetcher.calls.load(Ordering::SeqCst), 1);

        // Request with no resolvable KID returns Ok(None).
        let empty_req = DrmKeyRequest {
            kid: [0u8; 16],
            key_uri: Some("skd://fairplay-only".to_owned()),
            key_format: None,
            manifest_keys: Vec::new(),
        };
        assert_eq!(provider.resolve_key(&empty_req).await.unwrap(), None);
    }
}
