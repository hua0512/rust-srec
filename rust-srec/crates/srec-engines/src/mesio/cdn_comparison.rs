//! Tells a slow CDN from a slow broadcaster and from a slow connection.
//!
//! A server that sends video slower than it is broadcast causes no error; the
//! recording only falls behind. The speed alone does not show the cause: a
//! struggling broadcaster and a busy connection look the same. So when video
//! has arrived slowly for a while, the same stream is opened from a second
//! server for a few seconds, next to the recording, and both are measured over
//! the same time. Only a server that is slow while the other one keeps up is at
//! fault.

use std::collections::VecDeque;
use std::convert::Infallible;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::task::{Context, Poll, ready};
use std::time::Duration;

use flv::data::FlvData;
use futures::{Stream, StreamExt};
use mesio::{BoxMediaStream, DownloadError};
use parking_lot::Mutex;
use tokio::time::{Instant, sleep, timeout};
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use crate::traits::{ComparisonSources, DownloadConfig};
use crate::utils::sanitize_engine_message;

/// Below this share of real time a server is slow.
const SLOW_SPEED: f64 = 0.8;

/// From this share of real time on a server keeps up. The gap to
/// [`SLOW_SPEED`] keeps two servers of nearly the same speed from being told
/// apart by chance.
const NORMAL_SPEED: f64 = 0.9;

/// Longest step between two frames that counts as received video, in
/// milliseconds. A server that drops video to catch up leaves a longer one.
const MAX_FRAME_STEP_MS: u32 = 1000;

/// How many times faster than in production comparisons run.
static SPEED_UP: AtomicU32 = AtomicU32::new(1);

/// Run comparisons `factor` times faster, so end-to-end tests can observe one
/// without recording at length. Applies to recordings started afterwards.
#[doc(hidden)]
pub fn speed_up_cdn_comparisons(factor: u32) {
    SPEED_UP.store(factor.max(1), Ordering::Relaxed);
}

/// How long each part of the check takes.
#[derive(Debug, Clone, Copy)]
pub(super) struct Timing {
    /// Time between two looks at the recording's speed.
    pub check_every: Duration,
    /// How long video has to arrive slowly before another server is opened.
    /// Shorter dips pass by themselves, but some servers hang up on a client
    /// that falls behind within a minute.
    pub suspect_after: Duration,
    /// How long the other server may take to answer.
    pub open_within: Duration,
    /// Time after opening the other server that is not measured. Servers start
    /// with the last few seconds of video at once, whatever their speed.
    pub settle: Duration,
    /// How long both servers are measured.
    pub measure: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        let speed_up = SPEED_UP.load(Ordering::Relaxed);
        Self {
            check_every: Duration::from_secs(5) / speed_up,
            suspect_after: Duration::from_secs(30) / speed_up,
            open_within: Duration::from_secs(10),
            settle: Duration::from_secs(6) / speed_up,
            measure: Duration::from_secs(12) / speed_up,
        }
    }
}

/// How much video has arrived over one connection.
#[derive(Debug)]
pub(super) struct Meter {
    timing: Timing,
    last_timestamp: Option<u32>,
    received: Duration,
    /// Time spent waiting for the server.
    waited: Duration,
    waiting_since: Option<Instant>,
    /// The reading when video last arrived.
    last_video: Option<Reading>,
    /// Earlier readings, oldest first. They begin with the opening of the
    /// connection, or with one [`Timing::suspect_after`] before `last_video`.
    history: VecDeque<Reading>,
}

impl Meter {
    fn new(timing: Timing) -> Self {
        let mut meter = Self {
            timing,
            last_timestamp: None,
            received: Duration::ZERO,
            waited: Duration::ZERO,
            waiting_since: None,
            last_video: None,
            history: VecDeque::new(),
        };
        meter.keep_reading();
        meter
    }

    /// Whether the server had been slow for [`Timing::suspect_after`] when
    /// video last arrived. Silence after that does not count: once a broadcast
    /// is over, a server can wait a while before it hangs up. After too long a
    /// silence nothing can be told, as the stream may go on without video.
    fn has_been_slow(&self) -> bool {
        let (Some(earliest), Some(last)) = (self.history.front(), &self.last_video) else {
            return false;
        };
        last.at.elapsed() < self.timing.suspect_after
            && last.elapsed_since(earliest) >= self.timing.suspect_after
            && last.received > earliest.received
            && last.server_was_slow_since(earliest)
    }

    /// Only video counts. A server that drops video to catch up often keeps
    /// sending all of the audio.
    fn record(&mut self, item: &FlvData) {
        let FlvData::Tag(tag) = item else { return };
        if !tag.is_video_tag() {
            return;
        }
        if let Some(last) = self.last_timestamp.replace(tag.timestamp_ms) {
            let step = tag.timestamp_ms.wrapping_sub(last);
            if step <= MAX_FRAME_STEP_MS {
                self.received += Duration::from_millis(step.into());
            }
        }
        self.last_video = Some(self.read());
        self.keep_reading();
    }

    /// Keeps a reading for [`Self::has_been_slow`] now and then, and drops
    /// those it no longer needs.
    fn keep_reading(&mut self) {
        let now = self.read();
        while self
            .history
            .get(1)
            .is_some_and(|reading| now.elapsed_since(reading) >= self.timing.suspect_after)
        {
            self.history.pop_front();
        }
        if self
            .history
            .back()
            .is_none_or(|last| now.elapsed_since(last) >= self.timing.check_every)
        {
            self.history.push_back(now);
        }
    }

    fn read(&self) -> Reading {
        let at = Instant::now();
        let waiting = self
            .waiting_since
            .map_or(Duration::ZERO, |since| at.duration_since(since));
        Reading {
            at,
            received: self.received,
            waited: self.waited + waiting,
        }
    }
}

/// A [`Meter`] at one moment.
#[derive(Debug, Clone, Copy)]
struct Reading {
    at: Instant,
    received: Duration,
    waited: Duration,
}

impl Reading {
    fn elapsed_since(&self, earlier: &Self) -> Duration {
        self.at.duration_since(earlier.at)
    }

    /// Seconds of video received per second.
    fn speed_since(&self, earlier: &Self) -> f64 {
        let elapsed = self.elapsed_since(earlier).as_secs_f64();
        if elapsed > 0.0 {
            (self.received - earlier.received).as_secs_f64() / elapsed
        } else {
            0.0
        }
    }

    /// Whether the server sent video slower than it is broadcast. When the
    /// recording rarely had to wait for the server, writing was the slow part.
    fn server_was_slow_since(&self, earlier: &Self) -> bool {
        self.speed_since(earlier) < SLOW_SPEED
            && self.waited - earlier.waited >= self.elapsed_since(earlier) / 2
    }
}

/// The [`Meter`] of a stream that someone else reads.
pub(super) type SharedMeter = Arc<Mutex<Meter>>;

/// Measures the video that passes through an FLV stream.
///
/// A clean end counts as a failure when the server had been slow: some servers
/// hang up on a client that falls behind, in the middle of the broadcast.
pub(super) struct Metered<S> {
    inner: S,
    meter: SharedMeter,
}

impl<S> Metered<S> {
    pub(super) fn new(inner: S, timing: Timing) -> Self {
        Self {
            inner,
            meter: Arc::new(Mutex::new(Meter::new(timing))),
        }
    }

    pub(super) fn meter(&self) -> SharedMeter {
        Arc::clone(&self.meter)
    }
}

impl<S> Stream for Metered<S>
where
    S: Stream<Item = Result<FlvData, DownloadError>> + Unpin,
{
    type Item = S::Item;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let polled = self.inner.poll_next_unpin(cx);
        let mut meter = self.meter.lock();
        if polled.is_pending() {
            meter.waiting_since.get_or_insert_with(Instant::now);
        }
        let item = ready!(polled);
        if let Some(since) = meter.waiting_since.take() {
            meter.waited += since.elapsed();
        }
        let item = match item {
            Some(Ok(item)) => {
                meter.record(&item);
                Some(Ok(item))
            }
            None if meter.has_been_slow() => Some(Err(DownloadError::StreamNetwork {
                reason: "the server closed the connection after video arrived too slowly"
                    .to_owned(),
            })),
            end => end,
        };
        drop(meter);
        Poll::Ready(item)
    }
}

/// What a comparison showed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    /// The recording's server is slow and the other one is not.
    SlowCdn,
    /// The other server is no better, so the broadcaster or the connection is
    /// slow.
    NotTheCdn,
    /// The recording's server keeps up again.
    Recovered,
}

/// The speed of two servers over the same time.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Comparison {
    cdn: Option<String>,
    other_cdn: Option<String>,
    speed: f64,
    other_speed: f64,
    verdict: Verdict,
}

impl Comparison {
    pub(super) fn log(&self, streamer_id: &str) {
        let cdn = self.cdn.as_deref().unwrap_or("unknown");
        let other_cdn = self.other_cdn.as_deref().unwrap_or("unknown");
        let speed = format!("{:.2}x", self.speed);
        let other_speed = format!("{:.2}x", self.other_speed);
        match self.verdict {
            Verdict::SlowCdn => warn!(
                streamer_id,
                cdn,
                speed,
                other_cdn,
                other_speed,
                "CDN sends video slower than it is broadcast, while another CDN keeps up"
            ),
            Verdict::NotTheCdn => info!(
                streamer_id,
                cdn,
                speed,
                other_cdn,
                other_speed,
                "Video arrives slowly from two CDNs, so the broadcaster or this computer's \
                 connection is slow"
            ),
            Verdict::Recovered => info!(
                streamer_id,
                cdn,
                speed,
                other_cdn,
                other_speed,
                "Video arrived slowly for a while, but the CDN keeps up again"
            ),
        }
    }
}

/// Watches the speed of one recording and compares servers when it is low.
pub(super) struct SpeedWatch<'a, Open> {
    pub config: &'a DownloadConfig,
    pub sources: &'a dyn ComparisonSources,
    /// The URL the recording was opened with.
    pub url: &'a str,
    /// Opens the FLV stream at a URL until the token is cancelled.
    pub open: Open,
    pub timing: Timing,
}

impl<Open, Opening> SpeedWatch<'_, Open>
where
    Open: Fn(String, CancellationToken) -> Opening,
    Opening: Future<Output = Result<BoxMediaStream<FlvData, DownloadError>, DownloadError>>,
{
    /// Runs until dropped and hands every comparison to `report`.
    pub(super) async fn run(
        &self,
        recording: SharedMeter,
        mut report: impl FnMut(Comparison),
    ) -> Infallible {
        loop {
            sleep(self.timing.check_every).await;
            if !recording.lock().has_been_slow() {
                continue;
            }
            if let Some(comparison) = self.compare(&recording).await {
                report(comparison);
            }
        }
    }

    /// Measures another server next to the recording, or returns `None` when
    /// there is none to measure now.
    async fn compare(&self, recording: &SharedMeter) -> Option<Comparison> {
        let other = self.sources.find(self.url).await?;
        let cancel = CancellationToken::new();
        let _cancel_on_drop = cancel.clone().drop_guard();
        let opening = (self.open)(other.source.url, cancel);
        let mut other_stream = match timeout(self.timing.open_within, opening).await {
            Ok(Ok(stream)) => Metered::new(stream, self.timing),
            Ok(Err(error)) => {
                let error =
                    sanitize_engine_message(&error.to_string(), self.config.managed_credentials);
                self.log_unopened(other.source.cdn_key.as_deref(), &error);
                return None;
            }
            Err(_) => {
                self.log_unopened(other.source.cdn_key.as_deref(), "it did not answer in time");
                return None;
            }
        };
        let meters = [Arc::clone(recording), other_stream.meter()];
        let read = || meters.each_ref().map(|meter| meter.lock().read());

        let discard_video = async {
            while let Some(Ok(_)) = other_stream.next().await {}
            // A stream that ended counts as slow for the rest of the time.
            std::future::pending::<Infallible>().await
        };
        let measure = async {
            sleep(self.timing.settle).await;
            let before = read();
            sleep(self.timing.measure).await;
            (before, read())
        };
        let ([before, other_before], [after, other_after]) = tokio::select! {
            never = discard_video => match never {},
            readings = measure => readings,
        };

        let other_speed = other_after.speed_since(&other_before);
        Some(Comparison {
            cdn: self.config.cdn_key_for_url(self.url),
            other_cdn: other.source.cdn_key,
            speed: after.speed_since(&before),
            other_speed,
            verdict: if !after.server_was_slow_since(&before) {
                Verdict::Recovered
            } else if other_speed >= NORMAL_SPEED {
                Verdict::SlowCdn
            } else {
                Verdict::NotTheCdn
            },
        })
    }

    fn log_unopened(&self, other_cdn: Option<&str>, error: &str) {
        info!(
            streamer_id = %self.config.streamer_id,
            other_cdn = other_cdn.unwrap_or("unknown"),
            error,
            "Video arrives slowly, but no other CDN could be opened to compare with"
        );
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use bytes::Bytes;
    use flv::tag::{FlvTag, FlvTagType};
    use futures::future::BoxFuture;
    use tokio::sync::{OwnedSemaphorePermit, Semaphore};

    use super::*;
    use crate::traits::{ComparisonSource, DownloadSource};

    /// What a server sends at one moment.
    #[derive(Clone, Copy)]
    struct Sending {
        /// Seconds of the broadcast per second. At zero it sends nothing.
        speed: f64,
        /// Whether it sends the video next to the audio.
        video: bool,
    }

    fn tag(tag_type: FlvTagType, timestamp_ms: u32) -> Result<FlvData, DownloadError> {
        Ok(FlvData::Tag(FlvTag::new(
            timestamp_ms,
            0,
            tag_type,
            false,
            Bytes::from_static(&[0x17, 1, 0, 0, 0]),
        )))
    }

    /// What a server sends, by the time since it was opened.
    type Behaviour = Box<dyn Fn(Duration) -> Sending + Send>;

    fn secs(secs: u64) -> Duration {
        Duration::from_secs(secs)
    }

    fn steady(speed: f64) -> Behaviour {
        Box::new(move |_| Sending { speed, video: true })
    }

    /// Sends video at `speed`, then nothing after `end`.
    fn until(end: u64, speed: f64) -> Behaviour {
        Box::new(move |opened| Sending {
            speed: if opened < secs(end) { speed } else { 0.0 },
            video: true,
        })
    }

    fn frame(position_ms: f64, video: bool) -> Vec<Result<FlvData, DownloadError>> {
        let timestamp_ms = position_ms as u32;
        let video = video.then(|| tag(FlvTagType::Video, timestamp_ms));
        let audio = tag(FlvTagType::Audio, timestamp_ms);
        video.into_iter().chain([audio]).collect()
    }

    /// Opens a server that sends the last five seconds at once and then goes on
    /// as `behaviour` says.
    fn open(behaviour: Behaviour) -> BoxMediaStream<FlvData, DownloadError> {
        let opened = Instant::now();
        let video = behaviour(Duration::ZERO).video;
        let burst = (0..=50).flat_map(move |step| frame(f64::from(step) * 100.0, video));
        let live = futures::stream::unfold(5_000.0, move |position| {
            let Sending { speed, video } = behaviour(opened.elapsed());
            async move {
                sleep(Duration::from_millis(100)).await;
                let position = position + 100.0 * speed;
                let sent = if speed > 0.0 {
                    frame(position, video)
                } else {
                    Vec::new()
                };
                Some((futures::stream::iter(sent), position))
            }
        });
        Box::pin(futures::stream::iter(burst).chain(live.flatten()))
    }

    #[derive(Debug, Default)]
    struct Sources {
        asked: AtomicUsize,
    }

    impl ComparisonSources for Sources {
        fn find<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Option<ComparisonSource>> {
            Box::pin(async {
                self.asked.fetch_add(1, Ordering::Relaxed);
                Some(ComparisonSource {
                    source: DownloadSource::from_url("https://other.example.com/live.flv"),
                    permit: permit(),
                })
            })
        }
    }

    fn permit() -> OwnedSemaphorePermit {
        Arc::new(Semaphore::new(1))
            .try_acquire_owned()
            .expect("a new semaphore has a permit")
    }

    /// Records from `recording` for one minute, spending `writing` on every
    /// item. The server that [`Sources`] names has `other`'s speed, or refuses
    /// when that is `None`. Returns the first comparison and how often another
    /// server was asked for.
    async fn record(
        recording: Behaviour,
        writing: Duration,
        other: Option<f64>,
    ) -> (Option<Comparison>, usize) {
        let config = DownloadConfig::new(
            "https://this.example.com/live.flv",
            "unused",
            "streamer",
            "streamer",
            "session",
        );
        let sources = Sources::default();
        let mut recording = Metered::new(open(recording), Timing::default());
        let meter = recording.meter();
        let write = async {
            while recording.next().await.is_some() {
                sleep(writing).await;
            }
            std::future::pending::<Infallible>().await
        };
        let watch = SpeedWatch {
            config: &config,
            sources: &sources,
            url: &config.url,
            open: |_, _| {
                let refused = || DownloadError::source_exhausted("refused");
                std::future::ready(other.map(steady).map(open).ok_or_else(refused))
            },
            timing: Timing::default(),
        };
        let mut first = None;
        let watch = watch.run(meter, |comparison| {
            first.get_or_insert(comparison);
        });
        tokio::select! {
            biased;
            never = watch => match never {},
            never = write => match never {},
            () = sleep(Duration::from_secs(60)) => {}
        }
        (first, sources.asked.into_inner())
    }

    #[tokio::test(start_paused = true)]
    async fn only_a_server_that_another_one_outruns_is_slow() {
        let recovers = |opened: Duration| Sending {
            speed: if opened.as_secs() < 35 { 0.5 } else { 1.0 },
            video: true,
        };
        // Keeps up by leaving out two of every four seconds of video.
        let drops_video = |opened: Duration| Sending {
            speed: 1.0,
            video: opened.as_millis() % 4_000 < 2_000,
        };
        let cases: [(&str, Behaviour, f64, Verdict); 5] = [
            ("slow CDN", steady(0.5), 1.0, Verdict::SlowCdn),
            ("lost video", Box::new(drops_video), 1.0, Verdict::SlowCdn),
            (
                "slow broadcaster or connection",
                steady(0.5),
                0.5,
                Verdict::NotTheCdn,
            ),
            ("dead other CDN", steady(0.5), 0.0, Verdict::NotTheCdn),
            ("short dip", Box::new(recovers), 1.0, Verdict::Recovered),
        ];
        for (cause, recording, other, verdict) in cases {
            let (comparison, _) = record(recording, Duration::ZERO, Some(other)).await;
            let comparison = comparison.unwrap_or_else(|| panic!("{cause}: no comparison"));
            assert_eq!(comparison.verdict, verdict, "{cause}: {comparison:?}");
            assert_eq!(comparison.cdn.as_deref(), Some("this.example.com"));
            assert_eq!(comparison.other_cdn.as_deref(), Some("other.example.com"));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn other_servers_are_left_alone_when_they_cannot_tell_anything() {
        let audio_only = |_| Sending {
            speed: 1.0,
            video: false,
        };
        let cases: [(&str, Behaviour, Duration); 4] = [
            ("keeps up", steady(0.95), Duration::ZERO),
            ("broadcast over", until(35, 1.0), Duration::ZERO),
            ("no video", Box::new(audio_only), Duration::ZERO),
            // The server always has video ready, so the disk is the slow part.
            ("slow disk", steady(20.0), secs(1)),
        ];
        for (cause, recording, writing) in cases {
            let (comparison, asked) = record(recording, writing, Some(1.0)).await;
            assert_eq!((comparison, asked), (None, 0), "{cause}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn only_an_end_after_slow_video_is_a_failure() {
        let cases: [(&str, Behaviour, Duration, Duration, bool); 7] = [
            ("fell behind", steady(0.5), secs(40), Duration::ZERO, true),
            ("kept up", steady(1.0), secs(40), Duration::ZERO, false),
            (
                "too short to tell",
                steady(0.5),
                secs(20),
                Duration::ZERO,
                false,
            ),
            // The broadcast was over some time before the server hung up.
            ("over", until(60, 1.0), secs(74), Duration::ZERO, false),
            (
                "fell behind and stalled",
                until(40, 0.5),
                secs(54),
                Duration::ZERO,
                true,
            ),
            (
                "fell behind long ago",
                until(40, 0.5),
                secs(80),
                Duration::ZERO,
                false,
            ),
            ("slow disk", steady(20.0), secs(40), secs(1), false),
        ];
        for (cause, behaviour, duration, writing, failure) in cases {
            let hangs_up = open(behaviour).take_until(Box::pin(sleep(duration)));
            let mut recording = Metered::new(hangs_up, Timing::default());
            let end = loop {
                match recording.next().await {
                    Some(Ok(_)) => sleep(writing).await,
                    end => break end,
                }
            };
            let failed = matches!(end, Some(Err(DownloadError::StreamNetwork { .. })));
            assert_eq!(failed, failure, "{cause}: {end:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_server_that_does_not_open_proves_nothing() {
        let (comparison, asked) = record(steady(0.5), Duration::ZERO, None).await;
        assert_eq!(comparison, None);
        assert!(asked > 0);
    }
}
