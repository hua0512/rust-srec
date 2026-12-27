//! The playlist watcher task (the only place playlists are fetched).
//!
//! Publishes `PlaylistSnapshot` values through a coalescing, single-slot,
//! latest-wins `tokio::sync::watch` channel. Coalescing can drop intermediate
//! generations; that is safe only because the planner detects MSN-base gaps
//! explicitly (see `plan`) — a live window is a sliding window, not a
//! superset.
//!
//! The watcher decides nothing about segments: no eligibility, no in-flight
//! tracking, no per-segment retry, and no consumer-facing events. The terminal
//! cause is carried *on the snapshot* (`TerminalCause`), never inferred from a
//! sender drop, so a watcher crash can never masquerade as a clean ENDLIST.

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use hls::MediaPlaylist;
use tokio::sync::watch;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tracing::{debug, error, info, warn};
use url::Url;

use crate::DownloadError;
use crate::downloader::ClientPool;
use crate::error::SharedError;
use crate::hls::config::HlsConfig;
use crate::hls::playlist::document_base_url;
use crate::hls::twitch_processor::{TwitchPlaylistProcessor, preprocess_twitch_playlist};
use crate::redact::Redacted;
use crate::segment_engine::refresh::AdaptiveRefreshTracker;
use crate::session::{DownloadEvent, EventSink, ResourceId};

use super::source_refresh::{
    RefreshedPlaylistSource, SourceRefreshDriver, continues, refuses_source,
};

pub use crate::segment_engine::control::TerminalCause;

/// One observed playlist generation. Cheap to clone — the reactor clones the
/// borrowed value on every read, so the parsed playlist sits behind an `Arc`.
#[derive(Debug, Clone)]
pub struct PlaylistSnapshot {
    /// Monotonic refresh generation, for tracing and staleness checks.
    pub generation: u64,
    pub playlist: Arc<MediaPlaylist>,
    pub base_url: Arc<str>,
    /// Query string of the media-playlist URL; segment URLs missing these
    /// params inherit them (query-param inheritance, see the planner).
    pub parent_query: Option<Arc<str>>,
    /// The base URL that segments are identified against, for a source whose
    /// URL gets replaced (see [`super::source_refresh::stable_identity`]).
    /// Identity follows the fetched URL when unset.
    pub identity_base: Option<Arc<Url>>,
    /// `End` once `EXT-X-ENDLIST` is seen; a failure cause once refresh
    /// retries are exhausted.
    pub terminal: Option<TerminalCause>,
}

pub struct PlaylistWatcher {
    clients: Arc<ClientPool>,
    config: Arc<HlsConfig>,
    playlist_url: Url,
    base_url: Arc<str>,
    cancel: CancellationToken,
    events: Option<EventSink>,
    source_refresh: Option<SourceRefreshDriver>,
}

/// What carries over from one published playlist to the next.
struct Published {
    tx: watch::Sender<PlaylistSnapshot>,
    generation: u64,
    /// Follows redirects per refresh: the playlist URL may be re-routed to a
    /// different edge, and its relative URIs resolve against that edge.
    base_url: Arc<str>,
    parent_query: Option<Arc<str>>,
    identity_base: Option<Arc<Url>>,
    target_duration: f64,
    /// End of the last window, to feed the adaptive refresh tracker with "how
    /// many segments were new this refresh".
    window_end: u64,
    /// When the server last confirmed the published playlist.
    confirmed_at: Instant,
    tracker: AdaptiveRefreshTracker,
}

/// Whether the watcher goes on after publishing a playlist.
#[derive(Debug, PartialEq, Eq)]
enum Next {
    Continue,
    /// The playlist ended, or nobody reads the snapshots any more.
    Stop,
}

/// What became of a finished source refresh.
#[derive(Debug, PartialEq, Eq)]
enum SwapOutcome {
    Swapped(Next),
    Failed,
    /// The fresh playlist does not continue the one being recorded.
    Mismatched,
}

impl Published {
    fn publish(&mut self, playlist: MediaPlaylist) -> Next {
        self.generation += 1;
        self.confirmed_at = Instant::now();
        self.target_duration =
            super::planner::clamp_target_duration(playlist.target_duration as f64);
        let window_end = window_end(&playlist);
        self.tracker
            .record_refresh(window_end.saturating_sub(self.window_end) as usize);
        self.window_end = window_end;

        let terminal = playlist.end_list.then_some(TerminalCause::End);
        let ended = terminal.is_some();
        let snapshot = PlaylistSnapshot {
            generation: self.generation,
            playlist: Arc::new(playlist),
            base_url: Arc::clone(&self.base_url),
            parent_query: self.parent_query.clone(),
            identity_base: self.identity_base.clone(),
            terminal,
        };
        if self.tx.send(snapshot).is_err() {
            debug!("Playlist snapshot receiver dropped; watcher exiting");
            return Next::Stop;
        }
        if ended {
            // The Endlist snapshot is retained as the latest value; dropping
            // the sender after it is unambiguous.
            info!("Playlist watcher finished (ENDLIST)");
            return Next::Stop;
        }
        Next::Continue
    }
}

fn window_end(playlist: &MediaPlaylist) -> u64 {
    playlist
        .media_sequence
        .saturating_add(playlist.segments.len() as u64)
}

impl PlaylistWatcher {
    pub fn new(
        clients: Arc<ClientPool>,
        config: Arc<HlsConfig>,
        playlist_url: Url,
        base_url: Arc<str>,
        cancel: CancellationToken,
    ) -> Self {
        Self {
            clients,
            config,
            playlist_url,
            base_url,
            cancel,
            events: None,
            source_refresh: None,
        }
    }

    pub fn with_source_refresh(mut self, source_refresh: Option<SourceRefreshDriver>) -> Self {
        self.source_refresh = source_refresh;
        self
    }

    pub fn with_events(mut self, events: Option<EventSink>) -> Self {
        self.events = events;
        self
    }

    /// Spawn the watcher task. The initial playlist (already fetched during
    /// setup) becomes generation 0 and is retained as the channel's first
    /// value; a VOD/ENDLIST initial playlist terminates immediately.
    pub fn spawn(
        self,
        initial_playlist: MediaPlaylist,
    ) -> (
        watch::Receiver<PlaylistSnapshot>,
        tokio::task::JoinHandle<()>,
    ) {
        let parent_query: Option<Arc<str>> = self.playlist_url.query().map(Arc::from);
        let identity_base = self
            .source_refresh
            .as_ref()
            .and_then(|_| Url::parse(&self.base_url).ok())
            .map(Arc::new);
        let initial_terminal = initial_playlist.end_list.then_some(TerminalCause::End);
        let ended = initial_terminal.is_some();
        let target_duration =
            super::planner::clamp_target_duration(initial_playlist.target_duration as f64);
        let window_end = window_end(&initial_playlist);
        let (tx, rx) = watch::channel(PlaylistSnapshot {
            generation: 0,
            playlist: Arc::new(initial_playlist),
            base_url: Arc::clone(&self.base_url),
            parent_query: parent_query.clone(),
            identity_base: identity_base.clone(),
            terminal: initial_terminal,
        });
        let playlist_config = &self.config.playlist;
        let published = Published {
            tx,
            generation: 0,
            base_url: Arc::clone(&self.base_url),
            parent_query,
            identity_base,
            target_duration,
            window_end,
            confirmed_at: Instant::now(),
            tracker: AdaptiveRefreshTracker::new(
                playlist_config.adaptive_refresh_enabled,
                playlist_config.adaptive_refresh_min_interval,
                playlist_config.adaptive_refresh_max_interval,
            ),
        };

        let handle = tokio::spawn(async move {
            if ended {
                // VOD: the retained generation-0 snapshot already carries
                // Endlist; nothing to refresh.
                return;
            }
            self.run(published).await;
        });
        (rx, handle)
    }

    async fn run(mut self, mut published: Published) {
        let mut source_refresh = self.source_refresh.take();
        let mut retries: u32 = 0;
        // When the refreshes started being rate limited, while they are.
        let mut throttled_since: Option<Instant> = None;
        let mut last_playlist_bytes: Option<bytes::Bytes> = None;

        loop {
            let base_refresh_interval =
                Duration::try_from_secs_f64(published.target_duration * 0.5)
                    .unwrap_or(Duration::from_secs(1800))
                    .max(self.config.playlist.live_refresh_interval);
            let mut refresh_delay = published.tracker.next_interval(base_refresh_interval);
            // While rate limited, the next refresh must not land past the
            // bound on it.
            if let Some(since) = throttled_since {
                let policy = self.clients.rate_limiter().policy();
                refresh_delay = refresh_delay.min(policy.allowance_left(since).unwrap_or_default());
            }

            let refreshed_source = tokio::select! {
                biased;
                _ = self.cancel.cancelled() => {
                    info!("Playlist watcher cancelled: {}", Redacted(&self.playlist_url));
                    return;
                }
                _ = published.tx.closed() => {
                    debug!("Playlist snapshot receiver dropped; watcher exiting");
                    return;
                }
                refreshed = next_source(&mut source_refresh) => Some(refreshed),
                _ = tokio::time::sleep(refresh_delay) => None,
            };
            if let Some((driver, refreshed)) = refreshed_source {
                match self.swap_source(driver, refreshed, &mut published) {
                    SwapOutcome::Swapped(Next::Stop) => return,
                    SwapOutcome::Swapped(Next::Continue) => {
                        retries = 0;
                        throttled_since = None;
                        last_playlist_bytes = None;
                    }
                    SwapOutcome::Failed | SwapOutcome::Mismatched => {}
                }
                continue;
            }

            // A refresh nobody will read is abandoned, so the session settles
            // as soon as its pipeline has.
            let started = Instant::now();
            // Waiting for a cooling server counts towards the bound on rate
            // limiting like refused refreshes do.
            let throttle_deadline = throttled_since.unwrap_or(started)
                + self.clients.rate_limiter().policy().max_throttled;
            let fetched = tokio::select! {
                fetched = self.fetch_and_parse(&last_playlist_bytes, &published.base_url, throttle_deadline) => fetched,
                _ = published.tx.closed() => {
                    debug!("Playlist snapshot receiver dropped; watcher exiting");
                    return;
                }
            };
            match fetched {
                Ok(Some(refreshed)) => {
                    let RefreshedPlaylist {
                        playlist,
                        bytes: raw_bytes,
                        base_url: refreshed_base_url,
                    } = refreshed;
                    published.base_url = refreshed_base_url;
                    retries = 0;
                    throttled_since = None;
                    if let Some(driver) = source_refresh.as_mut() {
                        driver.source_accepted();
                    }
                    last_playlist_bytes = Some(raw_bytes);
                    if published.publish(playlist) == Next::Stop {
                        return;
                    }
                }
                Ok(None) => {
                    // Unchanged playlist: nothing to publish (URLs unchanged
                    // means there is no fetch metadata to refresh either).
                    retries = 0;
                    throttled_since = None;
                    if let Some(driver) = source_refresh.as_mut() {
                        driver.source_accepted();
                    }
                    published.confirmed_at = Instant::now();
                    published.tracker.record_refresh(0);
                }
                Err(e) => {
                    if matches!(e, DownloadError::Cancelled) {
                        return;
                    }
                    // A refused URL stays refused, so the source is replaced
                    // at once instead of retrying through the live window.
                    let mut replaceable = true;
                    if let Some(driver) = source_refresh.as_mut()
                        && refuses_source(&e, driver.expired())
                        && driver.force()
                    {
                        warn!(
                            url = %Redacted(&self.playlist_url),
                            error = %crate::redact::redact_diagnostic(&e),
                            "playlist URL refused; refreshing the source"
                        );
                        let refreshed = tokio::select! {
                            biased;
                            _ = self.cancel.cancelled() => return,
                            _ = published.tx.closed() => return,
                            refreshed = driver.next() => refreshed,
                        };
                        match self.swap_source(driver, refreshed, &mut published) {
                            SwapOutcome::Swapped(Next::Stop) => return,
                            SwapOutcome::Swapped(Next::Continue) => {
                                retries = 0;
                                throttled_since = None;
                                last_playlist_bytes = None;
                                continue;
                            }
                            SwapOutcome::Failed => {}
                            // An expired URL never recovers, and its
                            // replacement cannot continue this recording.
                            SwapOutcome::Mismatched => replaceable = !driver.expired(),
                        }
                    }
                    let rate_limiter = self.clients.rate_limiter();
                    // Rate limiting does not spend the retry budget; it
                    // fails the stream only once it has lasted its bound.
                    let delay = if let DownloadError::RateLimited { retry_in, .. } = &e {
                        let since = *throttled_since.get_or_insert(started);
                        warn!(
                            url = %Redacted(&self.playlist_url),
                            throttled_secs = since.elapsed().as_secs(),
                            error = %crate::redact::redact_diagnostic(&e),
                            "playlist refresh rate limited"
                        );
                        rate_limiter
                            .policy()
                            .allowance_left(since)
                            .map(|left| (*retry_in).min(left))
                    } else {
                        error!(
                            "Error refreshing playlist {}: {}",
                            Redacted(&self.playlist_url),
                            crate::redact::redact_diagnostic(&e)
                        );
                        retries += 1;
                        (replaceable && retries <= self.config.playlist.live_max_refresh_retries)
                            .then(|| self.config.playlist.live_refresh_retry_delay * retries)
                    };
                    let Some(delay) = delay else {
                        // Publish the explicit failure cause before dropping
                        // the sender, so the reactor can distinguish this from
                        // a clean end.
                        let cause = TerminalCause::Failed(SharedError::new(e));
                        published
                            .tx
                            .send_modify(|snapshot| snapshot.terminal = Some(cause));
                        return;
                    };
                    tokio::select! {
                        biased;
                        _ = self.cancel.cancelled() => return,
                        _ = published.tx.closed() => return,
                        _ = tokio::time::sleep(delay) => {}
                    }
                }
            }
        }
    }

    /// Moves the session to a refreshed source if its playlist continues the
    /// published one.
    fn swap_source(
        &mut self,
        driver: &mut SourceRefreshDriver,
        refreshed: Result<RefreshedPlaylistSource, DownloadError>,
        published: &mut Published,
    ) -> SwapOutcome {
        let swap = refreshed.and_then(|refreshed| {
            let url = Url::parse(&refreshed.media.url)
                .map_err(|e| DownloadError::invalid_url(&refreshed.media.url, e.to_string()))?;
            Ok((refreshed, url))
        });
        let (refreshed, playlist_url) = match swap {
            Ok(swap) => swap,
            Err(e) => {
                warn!(
                    url = %Redacted(&self.playlist_url),
                    error = %crate::redact::redact_diagnostic(&e),
                    "source refresh failed; keeping the current URL"
                );
                driver.retry_later();
                return SwapOutcome::Failed;
            }
        };
        let RefreshedPlaylistSource { source, media } = refreshed;
        let fits = published.identity_base.as_deref().is_some_and(|base| {
            let current = Arc::clone(&published.tx.borrow().playlist);
            continues(
                &current,
                &media.playlist,
                base,
                published.confirmed_at.elapsed(),
            )
        });
        if !fits {
            warn!(
                url = %Redacted(&self.playlist_url),
                refreshed_url = %Redacted(&playlist_url),
                media_sequence = media.playlist.media_sequence,
                recorded_until = published.window_end,
                "refreshed playlist does not continue this one; keeping the current URL"
            );
            driver.retry_later();
            return SwapOutcome::Mismatched;
        }

        info!(
            url = %Redacted(&playlist_url),
            expires_at = source.expires_at.map(tracing::field::display),
            "continuing on a refreshed source URL"
        );
        driver.swapped(source);
        published.base_url = Arc::from(media.base_url);
        published.parent_query = playlist_url.query().map(Arc::from);
        self.playlist_url = playlist_url;
        SwapOutcome::Swapped(published.publish(media.playlist))
    }

    /// Fetch and parse one refresh. `Ok(None)` means byte-identical to the
    /// previous fetch and served from the same base (parse skipped).
    async fn fetch_and_parse(
        &self,
        last_playlist_bytes: &Option<bytes::Bytes>,
        last_base_url: &Arc<str>,
        throttle_deadline: Instant,
    ) -> Result<Option<RefreshedPlaylist>, DownloadError> {
        if self.cancel.is_cancelled() {
            return Err(DownloadError::Cancelled);
        }

        let resource = ResourceId::HlsPlaylist {
            url: Arc::from(self.playlist_url.as_str()),
        };
        emit_event(
            &self.events,
            DownloadEvent::ResourceStarted {
                resource: resource.clone(),
                display_url: Arc::from(Redacted(&self.playlist_url).to_string()),
                content_length: None,
            },
        );
        let fetched = crate::http_util::fetch_bytes_capped(
            &self.clients,
            &self.playlist_url,
            &self.config.base.params,
            self.config.playlist.initial_playlist_fetch_timeout,
            crate::http_util::MAX_HLS_PLAYLIST_BYTES,
            "playlist refresh",
            crate::http_util::AdmissionMode::WaitUntil {
                cancel: &self.cancel,
                deadline: throttle_deadline,
            },
            Some(&self.cancel),
            |size| DownloadError::Playlist {
                reason: format!(
                    "Refreshed playlist {} exceeds {} bytes (got at least {size} bytes)",
                    Redacted(&self.playlist_url),
                    crate::http_util::MAX_HLS_PLAYLIST_BYTES,
                ),
            },
        )
        .await?;
        let base_url = match document_base_url(&fetched.final_url) {
            Ok(base) if base.as_str() == last_base_url.as_ref() => Arc::clone(last_base_url),
            Ok(base) => Arc::from(base),
            Err(e) => {
                return Err(DownloadError::Playlist {
                    reason: format!("Bad base URL for refreshed playlist: {e}"),
                });
            }
        };
        let playlist_bytes = fetched.bytes;
        emit_event(
            &self.events,
            DownloadEvent::ResourceFinished {
                resource,
                bytes: playlist_bytes.len() as u64,
            },
        );

        if let Some(last_bytes) = last_playlist_bytes.as_ref()
            && last_bytes == &playlist_bytes
            && Arc::ptr_eq(&base_url, last_base_url)
        {
            return Ok(None);
        }

        let playlist_bytes_to_parse: Cow<[u8]> =
            if TwitchPlaylistProcessor::is_twitch_playlist(self.playlist_url.as_str())
                || TwitchPlaylistProcessor::is_twitch_playlist(&base_url)
            {
                let playlist_content = String::from_utf8_lossy(&playlist_bytes);
                Cow::Owned(preprocess_twitch_playlist(&playlist_content).into_bytes())
            } else {
                Cow::Borrowed(&playlist_bytes)
            };

        match hls::parse_playlist(&playlist_bytes_to_parse) {
            Ok(hls::Playlist::MediaPlaylist(new_mp)) => Ok(Some(RefreshedPlaylist {
                playlist: new_mp,
                bytes: playlist_bytes,
                base_url,
            })),
            Ok(hls::Playlist::MasterPlaylist(_)) => Err(DownloadError::Playlist {
                reason: format!(
                    "Expected media playlist, got master for {}",
                    Redacted(&self.playlist_url)
                ),
            }),
            Err(e) => Err(DownloadError::Playlist {
                reason: format!(
                    "Failed to parse refreshed playlist {}: {e}",
                    Redacted(&self.playlist_url)
                ),
            }),
        }
    }
}

struct RefreshedPlaylist {
    playlist: MediaPlaylist,
    bytes: bytes::Bytes,
    base_url: Arc<str>,
}

/// The next finished refresh, with the driver that ran it; pending forever for
/// a source that is never replaced.
async fn next_source(
    source_refresh: &mut Option<SourceRefreshDriver>,
) -> (
    &mut SourceRefreshDriver,
    Result<RefreshedPlaylistSource, DownloadError>,
) {
    match source_refresh {
        Some(driver) => {
            let refreshed = driver.next().await;
            (driver, refreshed)
        }
        None => std::future::pending().await,
    }
}

fn emit_event(events: &Option<EventSink>, event: DownloadEvent) {
    if let Some(events) = events {
        events.emit(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Router;
    use axum::body::Body;
    use axum::extract::State;
    use axum::http::{StatusCode, Uri};
    use axum::response::Response;

    fn media_playlist(input: &str) -> MediaPlaylist {
        hls::parse_media_playlist(input.as_bytes()).expect("playlist parses")
    }

    async fn frozen_playlist_handler(State(body): State<Arc<str>>, uri: Uri) -> Response {
        if uri.path() != "/live.m3u8" {
            return Response::builder()
                .status(StatusCode::NOT_FOUND)
                .body(Body::empty())
                .expect("response builds");
        }

        Response::builder()
            .status(StatusCode::OK)
            .body(Body::from(body.to_string()))
            .expect("response builds")
    }

    async fn serve_frozen_playlist(body: &'static str) -> Url {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock origin");
        let addr = listener.local_addr().expect("local addr");
        let app = Router::new()
            .fallback(frozen_playlist_handler)
            .with_state(Arc::from(body));
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Url::parse(&format!("http://{addr}/live.m3u8")).expect("playlist URL")
    }

    #[tokio::test]
    async fn vod_initial_playlist_publishes_endlist_terminal_and_closes() {
        let config = Arc::new(HlsConfig::default());
        let clients =
            Arc::new(crate::downloader::ClientPool::new(&config.base).expect("client pool"));
        let watcher = PlaylistWatcher::new(
            clients,
            config,
            Url::parse("https://example.com/v.m3u8").unwrap(),
            Arc::from("https://example.com/"),
            CancellationToken::new(),
        );
        let playlist = media_playlist(
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:0\n#EXTINF:2.0,\nseg0.ts\n#EXT-X-ENDLIST\n",
        );
        let (mut rx, handle) = watcher.spawn(playlist);

        let snapshot = rx.borrow_and_update().clone();
        assert_eq!(snapshot.generation, 0);
        assert_eq!(snapshot.terminal, Some(TerminalCause::End));

        handle.await.unwrap();
        // Sender dropped after the terminal value: changed() errors, and the
        // retained value still carries the cause.
        assert!(rx.changed().await.is_err());
        assert_eq!(rx.borrow().terminal, Some(TerminalCause::End));
    }

    #[tokio::test]
    async fn dropped_receiver_stops_watcher_on_unchanged_refresh_path() {
        let body = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:0\n#EXT-X-MEDIA-SEQUENCE:0\n#EXTINF:0.5,\nseg0.ts\n";
        let playlist_url = serve_frozen_playlist(body).await;
        let mut config = HlsConfig::default();
        config.playlist.live_refresh_interval = Duration::from_millis(5);
        config.playlist.adaptive_refresh_enabled = false;
        config.playlist.initial_playlist_fetch_timeout = Duration::from_secs(1);
        let config = Arc::new(config);
        let clients =
            Arc::new(crate::downloader::ClientPool::new(&config.base).expect("client pool"));
        let watcher = PlaylistWatcher::new(
            clients,
            config,
            playlist_url,
            Arc::from("http://127.0.0.1/"),
            CancellationToken::new(),
        );
        let initial = media_playlist(body);
        let (mut rx, handle) = watcher.spawn(initial);

        tokio::time::timeout(Duration::from_secs(1), rx.changed())
            .await
            .expect("first refresh")
            .expect("watcher stays open");
        assert_eq!(rx.borrow().generation, 1);

        drop(rx);

        tokio::time::timeout(Duration::from_secs(1), handle)
            .await
            .expect("watcher exits after receiver drop")
            .expect("watcher task joins");
    }
}
