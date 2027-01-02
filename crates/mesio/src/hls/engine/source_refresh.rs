//! Schedules source refreshes for the playlist watcher and decides whether a
//! refreshed playlist continues the one being recorded.

use std::sync::Arc;
use std::time::Duration;

use hls::{MediaPlaylist, MediaSegment};
use jiff::Timestamp;
use reqwest::StatusCode;
use tokio::task::JoinSet;
use tokio::time::Instant;
use url::Url;

use crate::DownloadError;
use crate::hls::config::HlsPlaylistConfig;
use crate::hls::playlist::{MediaPlaylistDetails, PlaylistEngine};
use crate::hls::source_refresh::{HlsSourceRefresh, RefreshedSource, SourceRefresher};
use crate::hls::twitch_processor::PREFETCH_SEGMENT_TITLE;

/// Bound on one refresh: the refresher's call plus loading the new playlist.
const REFRESH_TIMEOUT: Duration = Duration::from_secs(30);

/// Refreshes one run of refused playlist requests may trigger.
const MAX_FORCED_REFRESHES: u32 = 2;

/// Cap on the growth of the delay between failed refreshes, in multiples of
/// the configured interval.
const MAX_RETRY_BACKOFF: u32 = 10;

/// How far apart the live edges of two servers may be, on top of the time that
/// has passed, when their playlists share no segment.
const EDGE_SKEW: Duration = Duration::from_secs(10);

/// A refreshed source with its playlist, not yet compared with the recording.
pub(crate) struct RefreshedPlaylistSource {
    pub(crate) source: RefreshedSource,
    pub(crate) media: MediaPlaylistDetails,
}

pub(crate) struct SourceRefreshDriver {
    refresher: Arc<dyn SourceRefresher>,
    playlists: Arc<PlaylistEngine>,
    lead: Duration,
    retry_interval: Duration,
    source_url: Url,
    expires_at: Option<Timestamp>,
    due: Option<Instant>,
    failures: u32,
    forced: u32,
    last_swap: Option<Instant>,
    /// Holds at most one refresh; dropping the driver aborts it.
    running: JoinSet<Result<RefreshedPlaylistSource, DownloadError>>,
}

impl SourceRefreshDriver {
    pub(crate) fn new(
        refresh: HlsSourceRefresh,
        source_url: Url,
        playlists: Arc<PlaylistEngine>,
        config: &HlsPlaylistConfig,
    ) -> Self {
        let mut driver = Self {
            refresher: refresh.refresher,
            playlists,
            lead: config.source_refresh_lead,
            retry_interval: config.source_refresh_retry_interval,
            source_url,
            expires_at: refresh.expires_at,
            due: None,
            failures: 0,
            forced: 0,
            last_swap: None,
            running: JoinSet::new(),
        };
        driver.schedule(Duration::ZERO);
        driver
    }

    /// Waits until a refresh is due, runs it, and returns its result. Never
    /// resolves while none is due. Cancel-safe: a dropped call leaves the
    /// running refresh for the next one to collect.
    pub(crate) async fn next(&mut self) -> Result<RefreshedPlaylistSource, DownloadError> {
        if self.running.is_empty() {
            let Some(due) = self.due else {
                return std::future::pending().await;
            };
            tokio::time::sleep_until(due).await;
            self.due = None;
            let refresher = Arc::clone(&self.refresher);
            let playlists = Arc::clone(&self.playlists);
            let current = self.source_url.clone();
            self.running
                .spawn(async move { refresh_source(&*refresher, &playlists, &current).await });
        }
        match self.running.join_next().await {
            Some(Ok(result)) => result,
            Some(Err(e)) => Err(DownloadError::Internal {
                reason: format!("source refresh task failed: {e}"),
            }),
            None => std::future::pending().await,
        }
    }

    /// Makes a refresh due now because the server refused the current URL.
    /// `false` when this run of refusals has used up its refreshes, or when the
    /// URL is itself fresh, so another one would fare no better.
    pub(crate) fn force(&mut self) -> bool {
        let fresh = self
            .last_swap
            .is_some_and(|at| at.elapsed() < self.retry_interval);
        if fresh || self.forced >= MAX_FORCED_REFRESHES {
            return false;
        }
        self.forced += 1;
        self.due = Some(Instant::now());
        true
    }

    /// The current URL was accepted again.
    pub(crate) fn source_accepted(&mut self) {
        self.forced = 0;
    }

    /// The session moved to `source`.
    pub(crate) fn swapped(&mut self, source: RefreshedSource) {
        self.source_url = source.url;
        self.expires_at = source.expires_at;
        self.failures = 0;
        self.last_swap = Some(Instant::now());
        self.schedule(self.retry_interval);
    }

    /// The refresh failed or did not fit; try again later. Without a known
    /// expiry only another refusal calls for one.
    pub(crate) fn retry_later(&mut self) {
        self.failures = self.failures.saturating_add(1);
        self.due = self.expires_at.and_then(|_| {
            Instant::now()
                .checked_add(self.retry_interval * self.failures.clamp(1, MAX_RETRY_BACKOFF))
        });
    }

    pub(crate) fn expired(&self) -> bool {
        has_expired(self.expires_at)
    }

    /// Plans the next refresh ahead of the expiry, but not before `earliest`.
    ///
    /// An expiry that has already passed plans nothing: right after a URL was
    /// issued it means this machine's clock runs ahead, and the server refusing
    /// the URL is then the only reliable signal.
    fn schedule(&mut self, earliest: Duration) {
        self.due = self.expires_at.and_then(|expires_at| {
            let lifetime = Duration::try_from(expires_at.duration_since(Timestamp::now())).ok()?;
            if lifetime.is_zero() {
                return None;
            }
            let lead = self.lead.min(lifetime / 2);
            // Spreads out sessions that started together.
            let jitter = lead.mul_f64(rand::random_range(0.0..0.2));
            Instant::now().checked_add((lifetime - lead + jitter).max(earliest))
        });
    }
}

/// Asks `refresher` for a fresh URL and loads its media playlist.
pub(crate) async fn refresh_source(
    refresher: &dyn SourceRefresher,
    playlists: &PlaylistEngine,
    current: &Url,
) -> Result<RefreshedPlaylistSource, DownloadError> {
    tokio::time::timeout(REFRESH_TIMEOUT, async {
        let source = refresher.refresh(current).await?;
        let media = playlists.load_media_playlist(source.url.as_str()).await?;
        Ok(RefreshedPlaylistSource { source, media })
    })
    .await
    .unwrap_or_else(|_| {
        Err(DownloadError::Timeout {
            reason: format!(
                "source refresh did not finish within {}s",
                REFRESH_TIMEOUT.as_secs()
            ),
        })
    })
}

pub(crate) fn has_expired(expires_at: Option<Timestamp>) -> bool {
    expires_at.is_some_and(|at| at <= Timestamp::now())
}

/// Whether the server refused the URL itself, so a fresh one may be accepted.
/// Past the expiry any client error counts, since servers differ in how they
/// answer an expired signature.
pub(crate) fn refuses_source(error: &DownloadError, expired: bool) -> bool {
    match error {
        DownloadError::HttpStatus { status, .. } => {
            matches!(*status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN)
                || (expired && status.is_client_error())
        }
        _ => false,
    }
}

/// What segments are identified against while the URL of their playlist changes.
#[derive(Debug, Clone)]
pub enum IdentityBase {
    /// The source has a refresher: the base URL the session started with (see
    /// [`stable_identity`]).
    ReplacedSource(Url),
    /// The playlist moved to another URL, by an HTTP redirect or a master
    /// playlist in its place: the base URL and query parameters it had before, so that what it lists keeps the identity of its old URLs.
    /// Nothing says that the query of a segment is only a signature, so it
    /// still counts.
    MovedPlaylist {
        url: Url,
        params: Vec<(String, String)>,
    },
}

impl IdentityBase {
    pub(crate) fn url(&self) -> &Url {
        match self {
            Self::ReplacedSource(url) | Self::MovedPlaylist { url, .. } => url,
        }
    }
}

/// The identity of a resource listed as `raw_uri`: resolved against the base
/// URL the session started with, without query and fragment. A refreshed source
/// may use another directory and other signatures for the same segments, and a
/// changed identity would download them again.
pub(crate) fn stable_identity(identity_base: &Url, raw_uri: &str) -> Option<Url> {
    let mut url = identity_base.join(raw_uri).ok()?;
    url.set_query(None);
    url.set_fragment(None);
    Some(url)
}

/// Whether `candidate` lists the same numbered segments as `published`, which
/// was current `age` ago.
///
/// Segments are ordered by media sequence number across the swap, so a playlist
/// that numbers them differently would drop or misplace media. Numbers both
/// windows list must name the same segment. Windows that share none can only be
/// told apart by whether the stream can have advanced that far in the meantime.
pub(crate) fn continues(
    published: &MediaPlaylist,
    candidate: &MediaPlaylist,
    identity_base: &Url,
    age: Duration,
) -> bool {
    let published_segments = committed_segments(published);
    let candidate_segments = committed_segments(candidate);
    if candidate_segments.is_empty() {
        return false;
    }
    let published_end = published
        .media_sequence
        .saturating_add(published_segments.len() as u64);
    let candidate_end = candidate
        .media_sequence
        .saturating_add(candidate_segments.len() as u64);

    let first_shared = published.media_sequence.max(candidate.media_sequence);
    let shared_end = published_end.min(candidate_end);
    if first_shared < shared_end {
        let shared = (shared_end - first_shared) as usize;
        let skip = |start: u64| (first_shared - start) as usize;
        return published_segments
            .iter()
            .skip(skip(published.media_sequence))
            .zip(
                candidate_segments
                    .iter()
                    .skip(skip(candidate.media_sequence)),
            )
            .take(shared)
            .all(|(a, b)| {
                a.byte_range == b.byte_range
                    && stable_identity(identity_base, &a.uri)
                        == stable_identity(identity_base, &b.uri)
            });
    }

    let Some(missing) = candidate.media_sequence.checked_sub(published_end) else {
        return false;
    };
    let listed_secs: f64 = candidate_segments
        .iter()
        .map(|segment| f64::from(segment.duration))
        .sum();
    let missing_secs = listed_secs / candidate_segments.len() as f64 * missing as f64;
    missing == 0
        || (missing_secs > 0.0 && missing_secs <= age.saturating_add(EDGE_SKEW).as_secs_f64())
}

/// The segments of `playlist` that carry a media sequence number for good;
/// speculative prefetch entries may be renumbered.
fn committed_segments(playlist: &MediaPlaylist) -> Vec<&MediaSegment> {
    playlist
        .segments
        .iter()
        .filter(|segment| segment.title.as_deref() != Some(PREFETCH_SEGMENT_TITLE))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(start: u64, segments: &[&str]) -> MediaPlaylist {
        let mut body = format!(
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:{start}\n"
        );
        for segment in segments {
            body.push_str("#EXTINF:2.0,\n");
            body.push_str(segment);
            body.push('\n');
        }
        hls::parse_media_playlist(body.as_bytes()).expect("playlist parses")
    }

    fn accepts(candidate: &MediaPlaylist, age_secs: u64) -> bool {
        let base = Url::parse("https://cdn.example.com/live/1111/").unwrap();
        let published = window(10, &["a.ts?sign=1", "b.ts?sign=1", "c.ts?sign=1"]);
        continues(&published, candidate, &base, Duration::from_secs(age_secs))
    }

    #[test]
    fn overlapping_windows_must_name_the_same_segments() {
        assert!(accepts(
            &window(11, &["b.ts?sign=2", "c.ts?sign=2", "d.ts"]),
            0
        ));
        // A server that lags behind still continues the recording.
        assert!(accepts(&window(9, &["z.ts", "a.ts", "b.ts"]), 0));
        // The same segments, numbered by a server that started later.
        assert!(!accepts(&window(12, &["a.ts", "b.ts", "c.ts"]), 0));
        assert!(!accepts(
            &window(12, &["https://other.example.com/x/c.ts"]),
            0
        ));
    }

    #[test]
    fn disjoint_windows_are_accepted_only_within_the_time_that_passed() {
        assert!(accepts(&window(13, &["d.ts"]), 0));
        // 20 segments of 2 s went by.
        assert!(accepts(&window(33, &["x.ts"]), 40));
        assert!(!accepts(&window(33, &["x.ts"]), 5));
        assert!(!accepts(&window(1, &["x.ts", "y.ts"]), 3600));
        assert!(!accepts(&window(13, &[]), 0));
    }
}
