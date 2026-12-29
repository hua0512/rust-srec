//! Fresh URLs for a running download whose signed URLs expire.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use futures::future::BoxFuture;
use parking_lot::Mutex;
use platforms_parser::media::StreamInfo;
use tracing::warn;

use super::startup_task::normalized_hostname;
use crate::credentials::CredentialBinding;
use crate::downloader::engine::{RefreshedUrl, StreamUrlRefresher, UrlRefreshError};
use crate::monitor::ServerChoice;
use crate::recorder::prober::RecorderProber;

/// Resolves the streams of one download attempt again, with the account the
/// attempt is bound to.
pub(super) struct RecordingUrlRefresher {
    prober: Arc<RecorderProber>,
    streamer_id: String,
    binding: Option<CredentialBinding>,
    sources: Mutex<Sources>,
}

impl RecordingUrlRefresher {
    pub(super) fn new(
        prober: Arc<RecorderProber>,
        streamer_id: String,
        binding: Option<CredentialBinding>,
        streams: &[StreamInfo],
    ) -> Self {
        Self {
            prober,
            streamer_id,
            binding,
            sources: Mutex::new(Sources::new(streams)),
        }
    }

    async fn fresh_url(&self, current: &str) -> Result<RefreshedUrl, UrlRefreshError> {
        let stream = self
            .sources
            .lock()
            .stream_of(current)
            .ok_or(UrlRefreshError::UnknownSource)?;
        let resolved = self
            .prober
            .resolve_stream_again(
                &self.streamer_id,
                self.binding.as_ref(),
                &stream,
                ServerChoice::Any,
            )
            .await
            .map_err(|error| UrlRefreshError::Lookup(Box::new(error)))?
            .ok_or(UrlRefreshError::ServerGone)?;
        let url = same_server_url(&resolved, current).ok_or(UrlRefreshError::ServerGone)?;
        self.sources.lock().replace(current, &url, stream);
        Ok(RefreshedUrl {
            url,
            expires_at: resolved.expires_at,
        })
    }
}

impl fmt::Debug for RecordingUrlRefresher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecordingUrlRefresher")
            .field("streamer_id", &self.streamer_id)
            .finish_non_exhaustive()
    }
}

impl StreamUrlRefresher for RecordingUrlRefresher {
    fn refresh<'a>(
        &'a self,
        current: &'a str,
    ) -> BoxFuture<'a, Result<RefreshedUrl, UrlRefreshError>> {
        Box::pin(async move {
            let refreshed = self.fresh_url(current).await;
            // The engine leaves the reason out of its log, as it cannot tell
            // whether the text holds account material.
            if let Err(error) = &refreshed {
                warn!(
                    streamer_id = %self.streamer_id,
                    %error,
                    "Could not get a fresh URL for a recording"
                );
            }
            refreshed
        })
    }
}

/// The stream each URL in use belongs to. A download's backup sources can be
/// other renditions, and a refresh must not move it to one of those.
struct Sources(HashMap<String, Arc<StreamInfo>>);

impl Sources {
    fn new(streams: &[StreamInfo]) -> Self {
        let mut sources = HashMap::new();
        for stream in streams {
            let shared = Arc::new(stream.clone());
            for url in std::iter::once(&stream.url).chain(&stream.fallback_urls) {
                sources
                    .entry(normalized(url))
                    .or_insert_with(|| Arc::clone(&shared));
            }
        }
        Self(sources)
    }

    fn stream_of(&self, url: &str) -> Option<Arc<StreamInfo>> {
        self.0.get(&normalized(url)).cloned()
    }

    fn replace(&mut self, old: &str, new: &str, stream: Arc<StreamInfo>) {
        self.0.remove(&normalized(old));
        self.0.insert(normalized(new), stream);
    }
}

/// Engines report URLs as their parser writes them.
fn normalized(url: &str) -> String {
    url::Url::parse(url).map_or_else(|_| url.to_owned(), String::from)
}

/// The URL of `resolved` on the server that `current` uses. Servers number
/// segments independently, so another one may not continue the recording.
fn same_server_url(resolved: &StreamInfo, current: &str) -> Option<String> {
    let host = normalized_hostname(current)?;
    std::iter::once(&resolved.url)
        .chain(&resolved.fallback_urls)
        .find(|url| normalized_hostname(url).as_deref() == Some(host.as_str()))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use platforms_parser::media::{StreamFormat, formats::MediaFormat};

    fn stream(codec: &str, url: &str, fallback_urls: &[&str]) -> StreamInfo {
        StreamInfo::builder(url, StreamFormat::Hls, MediaFormat::Fmp4)
            .codec(codec)
            .fallback_urls(fallback_urls.iter().map(ToString::to_string).collect())
            .build()
    }

    #[test]
    fn a_refresh_stays_on_the_server_in_use() {
        let resolved = stream(
            "avc",
            "https://a.example.com/2222/index.m3u8?expires=2",
            &["https://B.example.com/3333/index.m3u8?expires=2"],
        );

        assert_eq!(
            same_server_url(&resolved, "https://b.example.com/1111/index.m3u8?expires=1")
                .as_deref(),
            Some("https://B.example.com/3333/index.m3u8?expires=2")
        );
        assert_eq!(
            same_server_url(&resolved, "https://c.example.com/1111/index.m3u8"),
            None
        );
    }

    #[test]
    fn a_source_keeps_its_rendition_across_refreshes() {
        let mut sources = Sources::new(&[
            stream(
                "avc",
                "https://a.example.com/avc.m3u8?sign=a b",
                &["https://b.example.com/avc.m3u8"],
            ),
            stream("hevc", "https://c.example.com/hevc.m3u8", &[]),
        ]);
        let codec = |sources: &Sources, url: &str| sources.stream_of(url).map(|s| s.codec.clone());

        assert_eq!(
            codec(&sources, "https://a.example.com/avc.m3u8?sign=a%20b").as_deref(),
            Some("avc")
        );
        let hevc = sources
            .stream_of("https://c.example.com/hevc.m3u8")
            .expect("known source");
        sources.replace(
            "https://c.example.com/hevc.m3u8",
            "https://c.example.com/new.m3u8",
            hevc,
        );
        assert_eq!(
            codec(&sources, "https://c.example.com/new.m3u8").as_deref(),
            Some("hevc")
        );
        assert_eq!(codec(&sources, "https://c.example.com/hevc.m3u8"), None);
    }
}
