//! Replacing a signed playlist URL while its download keeps running.

use std::fmt;
use std::sync::Arc;

use futures::future::BoxFuture;
use jiff::Timestamp;
use url::Url;

use crate::DownloadError;

/// Supplies fresh URLs for an HLS source whose URL stops working after a time.
///
/// The engine calls [`Self::refresh`] shortly before the URL expires, and when
/// the server starts refusing it, then continues the same session on the
/// returned URL. It only switches when the new playlist lists the same segments
/// under the same media sequence numbers; otherwise it stays on the old URL.
///
/// With a refresher attached, segments are identified by the URI the playlist
/// lists without its query, because a fresh URL may carry other signatures and
/// may be served from another directory. Do not attach one to a source that
/// tells segments apart by query parameters alone.
pub trait SourceRefresher: Send + Sync + fmt::Debug {
    /// A fresh URL for the source at `current`: the same rendition from the
    /// same server. `current` is the request's URL, a failover source's, or the
    /// one last returned here.
    ///
    /// The engine gives up on the call after a while and may drop the future
    /// at any point.
    fn refresh<'a>(
        &'a self,
        current: &'a Url,
    ) -> BoxFuture<'a, Result<RefreshedSource, DownloadError>>;
}

/// A replacement source URL.
#[derive(Clone)]
pub struct RefreshedSource {
    pub url: Url,
    /// When the server stops accepting `url`, if known.
    pub expires_at: Option<Timestamp>,
}

impl fmt::Debug for RefreshedSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RefreshedSource")
            .field("url", &crate::redact::redact_url_for_log(self.url.as_str()))
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

/// How an HLS request keeps its source URL valid.
#[derive(Debug, Clone)]
pub struct HlsSourceRefresh {
    pub refresher: Arc<dyn SourceRefresher>,
    /// When the server stops accepting the request's URL and its failover
    /// sources. Without it, a refresh waits until the server refuses the URL.
    pub expires_at: Option<Timestamp>,
}
