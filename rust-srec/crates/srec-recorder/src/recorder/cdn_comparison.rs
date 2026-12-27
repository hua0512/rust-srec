//! Other servers for recordings whose video arrives slowly.
//!
//! The engine measures both servers and judges them. The recorder finds the
//! other server and decides whether a comparison may run, because each one
//! downloads the stream a second time.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use parking_lot::Mutex;
use platforms_parser::media::StreamInfo;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;
use tracing::debug;

use crate::credentials::CredentialBinding;
use crate::downloader::engine::{ComparisonSource, ComparisonSources};
use crate::downloader::{DownloadSource, canonical_cdn_key};
use crate::monitor::ServerChoice;
use crate::recorder::prober::RecorderProber;

/// Least time between two comparisons for one streamer.
const MIN_INTERVAL: Duration = Duration::from_secs(10 * 60);

/// Keeps comparisons rare: one at a time over all recordings, so that slow
/// recordings do not load a slow connection together.
pub(super) struct ComparisonLimits {
    running: Arc<Semaphore>,
    /// When a comparison last started, by streamer.
    started: Mutex<HashMap<String, Instant>>,
}

impl ComparisonLimits {
    pub(super) fn new() -> Self {
        Self {
            running: Arc::new(Semaphore::new(1)),
            started: Mutex::default(),
        }
    }

    /// Allows one comparison for `streamer_id`, which lasts until the permit is
    /// dropped.
    fn start(&self, streamer_id: &str) -> Option<OwnedSemaphorePermit> {
        let mut started = self.started.lock();
        started.retain(|_, at| at.elapsed() < MIN_INTERVAL);
        if started.contains_key(streamer_id) {
            return None;
        }
        let permit = Arc::clone(&self.running).try_acquire_owned().ok()?;
        started.insert(streamer_id.to_owned(), Instant::now());
        Some(permit)
    }
}

/// Finds other servers for one download attempt, with the account the attempt
/// is bound to.
pub(super) struct RecordingComparisonSources {
    pub prober: Arc<RecorderProber>,
    pub streamer_id: String,
    pub binding: Option<CredentialBinding>,
    /// The stream being recorded. The attempt's backup sources carry the same
    /// rendition.
    pub stream: StreamInfo,
}

impl fmt::Debug for RecordingComparisonSources {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecordingComparisonSources")
            .field("streamer_id", &self.streamer_id)
            .finish_non_exhaustive()
    }
}

impl ComparisonSources for RecordingComparisonSources {
    fn find<'a>(&'a self, current: &'a str) -> BoxFuture<'a, Option<ComparisonSource>> {
        Box::pin(async move {
            let streamer_id = &self.streamer_id;
            let permit = self.prober.comparison_limits().start(streamer_id)?;
            match self
                .prober
                .resolve_stream_again(
                    streamer_id,
                    self.binding.as_ref(),
                    &self.stream,
                    ServerChoice::OtherThan(current),
                )
                .await
            {
                Ok(Some(stream)) => {
                    let cdn_key = canonical_cdn_key(&stream);
                    Some(ComparisonSource {
                        source: DownloadSource::new(stream.url, cdn_key),
                        permit,
                    })
                }
                Ok(None) => {
                    debug!(%streamer_id, "Video arrives slowly, and the platform offers no other CDN");
                    None
                }
                Err(error) => {
                    debug!(
                        %streamer_id,
                        %error,
                        "Video arrives slowly, but asking for another CDN failed"
                    );
                    None
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn comparisons_run_one_at_a_time_and_rarely_for_one_streamer() {
        let limits = ComparisonLimits::new();

        let running = limits.start("a").expect("nothing runs yet");
        assert!(limits.start("b").is_none());
        drop(running);
        // Being turned away does not use up the turn of "b".
        assert!(limits.start("b").is_some());
        assert!(limits.start("a").is_none());

        tokio::time::advance(MIN_INTERVAL).await;
        assert!(limits.start("a").is_some());
    }
}
