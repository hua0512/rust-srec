//! Checks that a new media file holds the content of its sources before a
//! processor deletes them.
//!
//! FFmpeg exits successfully although it skipped damaged parts of a file or
//! stopped at a read error, so its exit status does not prove a complete
//! result. The check compares what `ffprobe` reads from the sources and from
//! the result:
//!
//! - A copied track has to keep every packet. FFmpeg drops a video track's
//!   packets before its first keyframe, which no player can show, so those do
//!   not count.
//! - The packets of a re-encoded track differ from the source's, so its playing
//!   time is compared.
//!
//! Both sides agree when `ffprobe` skips the same damage as FFmpeg did.
//! Therefore a source also has to be readable to its end, and an FLV or
//! MPEG-TS file, as recordings are, has to be an unbroken chain of tags or
//! packets. For other containers only the error messages of `ffprobe` tell of
//! skipped data. Their wording changes between FFmpeg versions, so a message
//! proves no loss, but the source stays. FFmpeg's `-xerror` is no substitute:
//! it misses damage in FLV and Matroska files, and fails for healthy recordings
//! whose last packet is cut off or that lack an MPEG-TS segment.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::io;
use std::ops::Range;
use std::path::Path;
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use process_utils::{ContainedChild, tokio_command};
use srec_core::{CoreError, CoreResult};
use tokio::io::AsyncReadExt;
use tokio::process::{ChildStderr, ChildStdout};
use tokio::time::timeout;
use tokio_util::task::AbortOnDropHandle;
use tracing::warn;

use super::ProcessorContext;
use super::utils::{CappedLines, get_extension, is_audio};
use srec_core::domain::processor::JobLogEntry;

/// How long a read or `ffprobe` may stay silent. Reading a long recording can
/// take many minutes, so the total time has no limit.
const IDLE_TIMEOUT: Duration = Duration::from_secs(120);

/// Pauses in the packets of a track that are longer than this do not count as
/// playing time: FFmpeg closes such jumps in some containers and keeps them in
/// others.
const PAUSE_SECS: f64 = 1.5;

/// The pause that counts in a result made from `sources`. Encoders with a
/// constant frame rate move packets by up to an interval, so a recording with
/// one frame a second can have two seconds between frames.
fn result_pause_secs(sources: &[Track]) -> f64 {
    let longest_interval = sources
        .iter()
        .map(|track| track.playing_secs / track.packets as f64)
        .fold(0.0, f64::max);
    PAUSE_SECS + 1.5 * longest_interval
}

/// Playing time that encoding may cut from a track: the ends of a track are
/// rounded to whole frames, and timestamps to the units of the container.
fn encoding_tolerance_secs(playing_secs: f64) -> f64 {
    1.0 + playing_secs / 1000.0
}

/// Messages about a file that ends early, which matter no more than the cut-off
/// end of an FLV file. With another wording the source stays.
const CUT_OFF_MESSAGES: [&str; 2] = ["File ended prematurely", "partial file"];

/// MPEG-TS packet lengths: plain, with a timestamp (`.m2ts`), and with error
/// correction data.
const TS_PACKET_LENGTHS: [usize; 3] = [188, 192, 204];
const TS_SYNC_BYTE: u8 = 0x47;
/// Consecutive sync bytes that tell packets from chance.
const TS_SYNC_RUN: usize = 5;
const FLV_TAG_HEADER_LEN: usize = 11;
const SCAN_CHUNK_LEN: usize = 1024 * 1024;

/// Error messages of `ffprobe` to remember, one for each of its parts.
const MAX_ERROR_SOURCES: usize = 64;

/// Sources that stay although their settings ask for removal.
pub(super) type KeptSources = Mutex<HashSet<String>>;

/// What the settings ask FFmpeg to do with the tracks of one kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TrackHandling {
    Copied,
    Encoded,
    LeftOut,
}

impl TrackHandling {
    pub(super) fn of_codec(codec: Option<&str>) -> Self {
        match codec {
            None => Self::LeftOut,
            Some(codec) if codec.eq_ignore_ascii_case("copy") => Self::Copied,
            Some(_) => Self::Encoded,
        }
    }
}

/// One finished FFmpeg run whose sources are about to be deleted.
#[derive(Debug)]
pub(super) struct ContentCheck<'a> {
    ffprobe_path: &'a str,
    sources: &'a [String],
    result: &'a Path,
    video: TrackHandling,
    audio: TrackHandling,
    /// Part of the source, in seconds from its start, that the result covers.
    cut: Option<Range<f64>>,
    tracks_chosen: bool,
    custom_processing: bool,
    run_logs: &'a [JobLogEntry],
    idle_timeout: Duration,
}

#[derive(Debug, PartialEq)]
enum Verdict {
    Complete,
    /// Content is missing.
    Incomplete(String),
    /// Whether content is missing cannot be told.
    Unknown(String),
}

impl<'a> ContentCheck<'a> {
    /// A check of `result`, to which all tracks of `sources` were copied one
    /// after the other.
    pub(super) fn of_copy(ffprobe_path: &'a str, sources: &'a [String], result: &'a Path) -> Self {
        Self {
            ffprobe_path,
            sources,
            result,
            video: TrackHandling::Copied,
            audio: TrackHandling::Copied,
            cut: None,
            tracks_chosen: false,
            custom_processing: false,
            run_logs: &[],
            idle_timeout: IDLE_TIMEOUT,
        }
    }

    pub(super) fn with_tracks(mut self, video: TrackHandling, audio: TrackHandling) -> Self {
        self.video = video;
        self.audio = audio;
        self
    }

    pub(super) fn with_cut(mut self, cut: Option<Range<f64>>) -> Self {
        self.cut = cut;
        self
    }

    /// The settings name the tracks to keep, so another one is not missed.
    pub(super) fn with_chosen_tracks(mut self, chosen: bool) -> Self {
        self.tracks_chosen |= chosen;
        self
    }

    /// What FFmpeg logged while it wrote the result.
    pub(super) fn with_run_logs(mut self, logs: &'a [JobLogEntry]) -> Self {
        self.run_logs = logs;
        self
    }

    /// Takes the user's own FFmpeg output options into account.
    pub(super) fn with_output_options(mut self, options: &[String]) -> Self {
        for option in options {
            match option.as_str() {
                "-an" => self.audio = TrackHandling::LeftOut,
                "-vn" => self.video = TrackHandling::LeftOut,
                "-map" => self.tracks_chosen = true,
                _ => {}
            }
        }
        self.with_custom_processing(!options.is_empty())
    }

    /// The user's own options or filters can shorten or replace content in ways
    /// this check does not know, so a difference proves no loss.
    pub(super) fn with_custom_processing(mut self, custom: bool) -> Self {
        self.custom_processing |= custom;
        self
    }

    /// Whether the sources may be deleted. Keeps them, with a warning in the
    /// job log, if the content cannot be compared, and fails if the result
    /// lacks content.
    pub(super) async fn sources_may_be_removed(&self, ctx: &ProcessorContext) -> CoreResult<bool> {
        let sources = self.sources.join(", ");
        ctx.info(format!(
            "Checking the new file against {sources} before removing it"
        ));
        let start = Instant::now();
        match self.verdict().await {
            Verdict::Complete => {
                ctx.info(format!(
                    "The new file holds the content of {sources} (checked in {:.1}s)",
                    start.elapsed().as_secs_f64()
                ));
                Ok(true)
            }
            Verdict::Unknown(reason) => {
                warn!(%sources, %reason, "Could not check the new file; keeping its source");
                ctx.warn(format!(
                    "Keeping {sources}: could not check that the new file holds the same content ({reason})"
                ));
                Ok(false)
            }
            Verdict::Incomplete(reason) => {
                let message = format!(
                    "The new file does not hold all of the content of {sources}: {reason}. The new file is discarded and the source is kept"
                );
                ctx.error(message.clone());
                Err(CoreError::PipelineError(message))
            }
        }
    }

    async fn verdict(&self) -> Verdict {
        let mut expected = Vec::new();
        let mut doubt = None;
        for source in self.sources {
            let content = match self.read_source(source).await {
                Ok(content) => content,
                Err(verdict) => return verdict,
            };
            append_tracks(&mut expected, content.tracks);
            doubt = doubt.or(content.doubt);
        }
        let result = match self
            .probe(self.result, None, result_pause_secs(&expected))
            .await
        {
            Ok(result) => result,
            Err(ProbeFailure::Unreadable(reason)) => {
                return Verdict::Incomplete(format!("it cannot be read ({reason})"));
            }
            Err(ProbeFailure::Unavailable(reason)) => return Verdict::Unknown(reason),
        };
        match (
            self.compare(&expected, &result.tracks),
            doubt.or(result.doubt),
        ) {
            (Verdict::Complete, Some(doubt)) => Verdict::Unknown(doubt),
            (verdict, _) => verdict,
        }
    }

    async fn read_source(&self, source: &str) -> Result<Content, Verdict> {
        let path = Path::new(source);
        // Reading both at once lets the second reader use the first one's
        // cached data, so the disk is read once.
        let (content, scan) = tokio::join!(
            self.probe(path, self.cut.clone(), PAUSE_SECS),
            scan(path, self.idle_timeout),
        );
        let damaged = |reason: String| {
            Err(Verdict::Incomplete(format!(
                "part of {source} was skipped, because {reason}"
            )))
        };
        let scan = match scan {
            Ok(scan) => scan,
            Err(error) if error.kind() == io::ErrorKind::TimedOut => {
                return Err(Verdict::Unknown(format!("reading {source} timed out")));
            }
            Err(error) => return damaged(format!("it cannot be read to its end ({error})")),
        };
        let mut content = match content {
            Ok(content) => content,
            Err(ProbeFailure::Unreadable(reason) | ProbeFailure::Unavailable(reason)) => {
                return Err(Verdict::Unknown(reason));
            }
        };
        match content.format.as_str() {
            "mpegts" if scan.packets.lost_bytes > 0 => {
                let lost_bytes = scan.packets.lost_bytes;
                return damaged(format!("{lost_bytes} bytes of it are damaged"));
            }
            "flv" if scan.tags.broken => return damaged("it is damaged".to_owned()),
            _ => {}
        }
        if content.tracks.is_empty() {
            return Err(Verdict::Unknown(format!("no media was found in {source}")));
        }
        if content.late_tracks > 0 {
            match self.check_late_tracks(source, content.late_tracks) {
                Err(Verdict::Unknown(reason)) => content.doubt = Some(reason),
                checked => checked?,
            }
        }
        Ok(content)
    }

    /// FFmpeg only takes the tracks it finds at the start of a file, and logs
    /// those it leaves out: `New audio stream with index 1 at pos:…`. FLV files
    /// often gain a data track, which no result needs. The messages do not name
    /// the file, and among several joined sources a track is only new once, so
    /// there they cannot excuse a late track.
    fn check_late_tracks(&self, source: &str, late_tracks: usize) -> Result<(), Verdict> {
        let mut announced = 0;
        for entry in self.run_logs {
            let Some((before, _)) = entry.message.split_once(" stream with index ") else {
                continue;
            };
            let Some((_, kind)) = before.rsplit_once("New ") else {
                continue;
            };
            announced += 1;
            let handling = match kind {
                "video" => self.video,
                "audio" => self.audio,
                _ => continue,
            };
            if handling == TrackHandling::LeftOut {
                continue;
            }
            // A choice such as `0` or `0:a?` asks for the track, and one such as
            // `0:v` does not. FFmpeg succeeds without it either way.
            return Err(if self.tracks_chosen {
                Verdict::Unknown(format!(
                    "the {kind} of {source} starts late, so it was left out although the chosen tracks may include it"
                ))
            } else {
                Verdict::Incomplete(format!(
                    "it lacks a track of {source}, because the {kind} starts late"
                ))
            });
        }
        if announced < late_tracks || self.sources.len() > 1 {
            return Err(Verdict::Unknown(format!(
                "a track of {source} starts late, and FFmpeg does not say whether it was left out"
            )));
        }
        Ok(())
    }

    fn compare(&self, expected: &[Track], result: &[Track]) -> Verdict {
        if result.is_empty() {
            return Verdict::Incomplete("it has no media".to_owned());
        }
        if self.cut.is_some() && expected.iter().all(|track| track.playing_secs == 0.0) {
            return Verdict::Unknown("the source has no media in the chosen part".to_owned());
        }
        for (kind, handling) in [(Kind::Video, self.video), (Kind::Audio, self.audio)] {
            // An audio format such as MP3 has no place for video.
            let audio_format = kind == Kind::Video
                && get_extension(&self.result.to_string_lossy())
                    .is_some_and(|extension| is_audio(&extension));
            if handling == TrackHandling::LeftOut || audio_format {
                continue;
            }
            // A cut can start or end between two keyframes, so packets cannot
            // be counted.
            let by_packets = handling == TrackHandling::Copied && self.cut.is_none();
            let sources: Vec<&Track> = expected
                .iter()
                .filter(|track| track.kind == kind)
                .filter(|track| self.cut.is_none() || track.playing_secs > 0.0)
                .collect();
            let results: Vec<&Track> = result.iter().filter(|track| track.kind == kind).collect();
            if !by_packets
                && let Some(track) = sources
                    .iter()
                    .find(|track| track.playing_secs == 0.0 && track.packets > 1)
            {
                return Verdict::Unknown(format!(
                    "the {} {kind} packets of the source are too far apart",
                    track.packets
                ));
            }
            if self.tracks_chosen {
                // The result does not say which source track it took, so with
                // several of them it has to be as long as one of them.
                let several = sources.len() > 1;
                for track in results {
                    if !sources.iter().any(|source| {
                        track.keeps(source, by_packets)
                            && (!several || source.can_fill(track, by_packets))
                    }) {
                        return self.difference(format!(
                            "its {kind} has {}, which no {kind} track of the source has",
                            track.amount(by_packets)
                        ));
                    }
                }
                continue;
            }
            for (index, source) in sources.iter().enumerate() {
                match results.get(index) {
                    Some(track) if track.keeps(source, by_packets) => {}
                    Some(track) => {
                        return self.difference(format!(
                            "its {kind} has {} instead of {}",
                            track.amount(by_packets),
                            source.amount(by_packets)
                        ));
                    }
                    None if index == 0 => {
                        return self.difference(format!("its {kind} is missing"));
                    }
                    // Without a choice of tracks FFmpeg takes one of each kind.
                    None => {
                        return self.difference(format!(
                            "it has {} of the {} {kind} tracks",
                            results.len(),
                            sources.len()
                        ));
                    }
                }
            }
        }
        Verdict::Complete
    }

    fn difference(&self, reason: String) -> Verdict {
        if self.custom_processing {
            Verdict::Unknown(format!("{reason}, which the custom options may intend"))
        } else {
            Verdict::Incomplete(reason)
        }
    }

    /// Lists every packet of `path` with `ffprobe`.
    async fn probe(
        &self,
        path: &Path,
        cut: Option<Range<f64>>,
        pause_secs: f64,
    ) -> Result<Content, ProbeFailure> {
        let unavailable =
            |error: &dyn fmt::Display| ProbeFailure::Unavailable(format!("ffprobe: {error}"));
        let mut command = tokio_command(self.ffprobe_path);
        srec_core::utils::configure_ffmpeg_locale(&mut command);
        command
            .args(["-v", "level+error", "-show_entries"])
            .arg(
                "packet=codec_type,stream_index,pts_time,dts_time,size,flags\
                 :stream=index:stream_disposition=attached_pic:format=format_name,nb_streams",
            )
            .args(["-of", "compact", "-i"])
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        process_utils::use_system_thp(&mut command);
        let mut child = ContainedChild::spawn(&mut command).map_err(|e| unavailable(&e))?;
        let (Some(stdout), Some(stderr)) = (child.take_stdout(), child.take_stderr()) else {
            return Err(unavailable(&"no output"));
        };
        let errors = AbortOnDropHandle::new(tokio::spawn(read_errors(stderr)));

        // Dropping the child on an early return ends it.
        let mut content = read_content(stdout, cut, pause_secs, self.idle_timeout)
            .await
            .map_err(|e| unavailable(&e))?;
        let finish = async {
            let status = child.wait().await.map_err(|e| unavailable(&e))?;
            let errors = errors.await.map_err(|e| unavailable(&e))?;
            Ok::<(ExitStatus, ProbeErrors), ProbeFailure>((status, errors))
        };
        let (status, mut errors) = timeout(self.idle_timeout, finish)
            .await
            .map_err(|_| unavailable(&"timed out"))??;
        if !status.success() {
            let reason = errors.last.unwrap_or_else(|| status.to_string());
            return Err(ProbeFailure::Unreadable(format!("ffprobe: {reason}")));
        }
        if !matches!(content.format.as_str(), "flv" | "mpegts") {
            content.doubt = errors
                .by_source
                .remove(&content.format)
                .map(|message| format!("ffprobe may have skipped data: {message}"));
        }
        Ok(content)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Video,
    Audio,
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Video => "video",
            Self::Audio => "audio",
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Track {
    kind: Kind,
    packets: u64,
    /// The packets that FFmpeg copies: from the first keyframe on, or all of
    /// them if there is none, because FFmpeg then drops the whole track.
    copied_packets: u64,
    /// Time from the first keyframe on, without pauses.
    playing_secs: f64,
}

impl Track {
    fn keeps(&self, source: &Self, by_packets: bool) -> bool {
        if by_packets {
            self.packets >= source.copied_packets
        } else {
            self.playing_secs + encoding_tolerance_secs(source.playing_secs) >= source.playing_secs
        }
    }

    /// Whether this source track has enough content for `result`.
    fn can_fill(&self, result: &Self, by_packets: bool) -> bool {
        if by_packets {
            self.packets >= result.packets
        } else {
            result.playing_secs <= self.playing_secs + encoding_tolerance_secs(self.playing_secs)
        }
    }

    fn amount(&self, by_packets: bool) -> String {
        if by_packets {
            format!("{} packets", self.copied_packets)
        } else {
            format!("{:.1} s", self.playing_secs)
        }
    }
}

/// Adds the tracks of the next source to those of the sources before it, by
/// their rank among the tracks of the same kind.
fn append_tracks(joined: &mut Vec<Track>, next: Vec<Track>) {
    for kind in [Kind::Video, Kind::Audio] {
        for (rank, track) in next.iter().filter(|track| track.kind == kind).enumerate() {
            match joined.iter_mut().filter(|base| base.kind == kind).nth(rank) {
                Some(base) => {
                    base.packets += track.packets;
                    base.copied_packets += track.copied_packets;
                    base.playing_secs += track.playing_secs;
                }
                None => joined.push(track.clone()),
            }
        }
    }
}

/// What `ffprobe` read from a file.
#[derive(Debug, Default)]
struct Content {
    format: String,
    /// The video and audio tracks with packets, without cover pictures.
    tracks: Vec<Track>,
    /// Tracks that appear after the start of the file. `ffprobe` counts them
    /// but does not list them or their packets.
    late_tracks: usize,
    /// Why the file may hold more than what was read: a late track, or a
    /// message about data that the container's reader could not use, for the
    /// containers that [`scan`] does not follow. It only matters if the
    /// comparison finds nothing missing.
    doubt: Option<String>,
}

#[derive(Debug)]
enum ProbeFailure {
    /// `ffprobe` could not run or stopped answering.
    Unavailable(String),
    /// `ffprobe` rejected the file.
    Unreadable(String),
}

/// Counts the packets of one track while they arrive.
struct TrackReader {
    kind: Kind,
    packets: u64,
    after_keyframe: Option<u64>,
    playing_secs: f64,
    last_secs: Option<f64>,
}

impl TrackReader {
    fn new(kind: Kind) -> Self {
        Self {
            kind,
            packets: 0,
            after_keyframe: None,
            playing_secs: 0.0,
            last_secs: None,
        }
    }

    fn add(&mut self, keyframe: bool, secs: Option<f64>, in_cut: bool, pause_secs: f64) {
        self.packets += 1;
        match &mut self.after_keyframe {
            Some(count) => *count += 1,
            None if keyframe => self.after_keyframe = Some(1),
            None => return,
        }
        let Some(secs) = secs else { return };
        if let Some(last) = self.last_secs.replace(secs) {
            let step = secs - last;
            if in_cut && step > 0.0 && step <= pause_secs {
                self.playing_secs += step;
            }
        }
    }

    fn finish(self) -> Track {
        Track {
            kind: self.kind,
            packets: self.packets,
            copied_packets: self.after_keyframe.unwrap_or(self.packets),
            playing_secs: self.playing_secs,
        }
    }
}

/// Reads the `compact` output of `ffprobe`: one `section|key=value|…` line for
/// each packet, then the streams and the format.
async fn read_content(
    stdout: ChildStdout,
    cut: Option<Range<f64>>,
    pause_secs: f64,
    idle_timeout: Duration,
) -> io::Result<Content> {
    let mut lines = CappedLines::new(stdout, Arc::new(AtomicUsize::new(0)));
    let mut tracks = BTreeMap::<u32, TrackReader>::new();
    let mut listed = HashSet::<u32>::new();
    let mut format = String::new();
    let mut stream_count = 0;
    let mut start_secs = None;
    while let Some(line) = timeout(idle_timeout, lines.next_line())
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "timed out"))??
    {
        let mut fields = line.split('|');
        let section = fields.next().unwrap_or_default();
        let value = |key: &str| {
            fields
                .clone()
                .find_map(|field| field.strip_prefix(key)?.strip_prefix('='))
        };
        match section {
            "packet" => {
                let kind = match value("codec_type") {
                    Some("video") => Kind::Video,
                    Some("audio") => Kind::Audio,
                    _ => continue,
                };
                let Some(index) = value("stream_index").and_then(|index| index.parse().ok()) else {
                    continue;
                };
                // Muxers drop packets without data.
                if value("size") == Some("0") {
                    continue;
                }
                let time = |key| value(key).and_then(|secs| secs.parse::<f64>().ok());
                let secs = time("dts_time").or_else(|| time("pts_time"));
                let in_cut = match (&cut, secs) {
                    (Some(cut), Some(secs)) => {
                        cut.contains(&(secs - *start_secs.get_or_insert(secs)))
                    }
                    _ => true,
                };
                let keyframe = value("flags").is_some_and(|flags| flags.contains('K'));
                tracks
                    .entry(index)
                    .or_insert_with(|| TrackReader::new(kind))
                    .add(keyframe, secs, in_cut, pause_secs);
            }
            "stream" => {
                if let Some(index) = value("index").and_then(|index| index.parse().ok()) {
                    listed.insert(index);
                    if value("disposition:attached_pic") == Some("1") {
                        tracks.remove(&index);
                    }
                }
            }
            "format" => {
                format = value("format_name").unwrap_or_default().to_owned();
                stream_count = value("nb_streams")
                    .and_then(|count| count.parse().ok())
                    .unwrap_or(0);
            }
            _ => {}
        }
    }
    Ok(Content {
        format,
        tracks: tracks.into_values().map(TrackReader::finish).collect(),
        late_tracks: usize::saturating_sub(stream_count, listed.len()),
        doubt: None,
    })
}

#[derive(Debug, Default)]
struct ProbeErrors {
    /// The first message of each part of `ffprobe`. The container's reader
    /// uses the name of the format. Messages of decoders do not matter: they
    /// complain about the first frames of any recording that starts between
    /// two keyframes.
    by_source: BTreeMap<String, String>,
    last: Option<String>,
}

async fn read_errors(stderr: ChildStderr) -> ProbeErrors {
    let mut lines = CappedLines::new(stderr, Arc::new(AtomicUsize::new(0)));
    let mut errors = ProbeErrors::default();
    // A failure to read messages must not stop the process that writes them.
    while let Ok(Some(line)) = lines.next_line().await {
        // `[flv @ 0x55f071c55300] [error] Packet mismatch 0 12847 2553502`
        if let Some((source, message)) = line
            .strip_prefix('[')
            .and_then(|line| line.split_once(" @ "))
            .and_then(|(source, line)| Some((source, line.split_once("] ")?.1)))
            && errors.by_source.len() < MAX_ERROR_SOURCES
            && !CUT_OFF_MESSAGES.iter().any(|known| message.contains(known))
        {
            errors
                .by_source
                .entry(source.to_owned())
                .or_insert_with(|| message.trim_start_matches("[error] ").to_owned());
        }
        errors.last = Some(line);
    }
    errors
}

/// The structure of a file, read as each container that recordings use. Only
/// the one of the file's own format has a meaning.
#[derive(Default)]
struct Scan {
    packets: TsPackets,
    tags: FlvTags,
}

/// Reads `path` to its end, which finds unreadable parts of the disk, and
/// follows its structure. FFmpeg skips what is out of place, in MPEG-TS files
/// even without a message.
async fn scan(path: &Path, idle_timeout: Duration) -> io::Result<Scan> {
    let timed_out = |_| io::Error::from(io::ErrorKind::TimedOut);
    let mut file = timeout(idle_timeout, tokio::fs::File::open(path))
        .await
        .map_err(timed_out)??;
    let mut chunk = vec![0; SCAN_CHUNK_LEN];
    let mut scan = Scan::default();
    loop {
        // Files return short reads only at their end, but the search for the
        // packet length needs a full chunk, so make sure of it.
        let mut filled = 0;
        while filled < chunk.len() {
            let read = timeout(idle_timeout, file.read(&mut chunk[filled..]))
                .await
                .map_err(timed_out)??;
            if read == 0 {
                break;
            }
            filled += read;
        }
        let end = filled < chunk.len();
        scan.packets.add(&chunk[..filled], end);
        scan.tags.add(&chunk[..filled], end);
        if end {
            return Ok(scan);
        }
    }
}

/// Follows the packets of an MPEG-TS file and counts the bytes between them.
#[derive(Default)]
struct TsPackets {
    buffer: Vec<u8>,
    packet_len: Option<usize>,
    not_mpegts: bool,
    /// Bytes since the last packet, while looking for the next one.
    searched: Option<usize>,
    lost_bytes: u64,
}

impl TsPackets {
    fn add(&mut self, chunk: &[u8], end: bool) {
        if self.not_mpegts {
            return;
        }
        self.buffer.extend_from_slice(chunk);
        let packet_len = match self.packet_len {
            Some(packet_len) => packet_len,
            None => {
                let found = (0..self.buffer.len()).find_map(|at| {
                    TS_PACKET_LENGTHS
                        .into_iter()
                        .find(|len| self.starts_packets(at, *len, end) == Some(true))
                });
                let Some(packet_len) = found else {
                    self.not_mpegts = true;
                    self.lost_bytes = self.buffer.len() as u64;
                    self.buffer = Vec::new();
                    return;
                };
                self.searched = Some(0);
                *self.packet_len.insert(packet_len)
            }
        };

        let mut at = 0;
        while at < self.buffer.len() {
            if let Some(searched) = self.searched {
                match self.starts_packets(at, packet_len, end) {
                    Some(true) => {
                        self.end_search(searched, packet_len);
                    }
                    Some(false) => {
                        self.searched = Some(searched + 1);
                        at += 1;
                    }
                    None => break,
                }
            } else if self.buffer[at] == TS_SYNC_BYTE {
                if !end && at + packet_len > self.buffer.len() {
                    break;
                }
                at += packet_len;
            } else {
                self.searched = Some(0);
            }
        }
        if end {
            if let Some(searched) = self.searched {
                self.end_search(searched, packet_len);
            }
        } else {
            self.buffer.drain(..at);
        }
    }

    /// Whether packets follow each other from `at` on. `None` if that takes
    /// more data.
    fn starts_packets(&self, at: usize, packet_len: usize, end: bool) -> Option<bool> {
        for index in 0..TS_SYNC_RUN {
            match self.buffer.get(at + index * packet_len) {
                Some(&TS_SYNC_BYTE) => {}
                Some(_) => return Some(false),
                None => return end.then_some(index > 0),
            }
        }
        Some(true)
    }

    /// Less than a packet is what is left of one that was cut off where two
    /// segments of a stream meet.
    fn end_search(&mut self, searched: usize, packet_len: usize) {
        self.searched = None;
        if searched >= packet_len {
            self.lost_bytes += searched as u64;
        }
    }
}

/// Follows the tags of an FLV file. Each one tells where the next starts.
#[derive(Default)]
struct FlvTags {
    /// From the start of a tag on.
    buffer: Vec<u8>,
    started: bool,
    not_flv: bool,
    /// Something other than a tag was found where one had to start.
    broken: bool,
}

impl FlvTags {
    fn add(&mut self, chunk: &[u8], end: bool) {
        if self.not_flv || self.broken {
            return;
        }
        self.buffer.extend_from_slice(chunk);
        let mut at = 0;
        if !self.started {
            // `FLV`, version, flags, header length, and the length of the tag
            // before the first one.
            let header_len = (self.buffer.starts_with(b"FLV"))
                .then(|| be_u32(&self.buffer, 5))
                .flatten();
            let Some(header_len) = header_len else {
                self.not_flv = true;
                self.buffer = Vec::new();
                return;
            };
            at = header_len as usize + 4;
            self.started = true;
        }
        while let Some(tag_len) = flv_tag_len(&self.buffer, at)
            && let Some(repeated_len) = be_u32(&self.buffer, at + tag_len)
        {
            // Some muxers write a wrong length after the tag or an unusual
            // header, but not both.
            if repeated_len as usize != tag_len && !starts_flv_tag(&self.buffer, at) {
                self.broken = true;
                self.buffer = Vec::new();
                return;
            }
            at += tag_len + 4;
        }
        self.buffer.drain(..at.min(self.buffer.len()));
        if end {
            // A recording can end inside a tag. Whole tags in what is left
            // show that the length of this one is wrong instead.
            let cut_off = self.buffer.len() < FLV_TAG_HEADER_LEN
                || starts_flv_tag(&self.buffer, 0)
                    && !(1..self.buffer.len()).any(|at| {
                        starts_flv_tag(&self.buffer, at)
                            && flv_tag_len(&self.buffer, at).is_some_and(|tag_len| {
                                be_u32(&self.buffer, at + tag_len) == Some(tag_len as u32)
                            })
                    });
            self.broken = !cut_off;
        }
    }
}

fn be_u32(bytes: &[u8], at: usize) -> Option<u32> {
    let bytes = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes(bytes.try_into().ok()?))
}

/// Header and data of the FLV tag at `at`.
fn flv_tag_len(bytes: &[u8], at: usize) -> Option<usize> {
    // The type takes the first of these bytes, and the length the others.
    Some(FLV_TAG_HEADER_LEN + (be_u32(bytes, at)? & 0x00ff_ffff) as usize)
}

/// Whether an audio, video or script tag starts at `at`: the stream ID, its
/// last three header bytes, is always 0.
fn starts_flv_tag(bytes: &[u8], at: usize) -> bool {
    bytes
        .get(at..at + FLV_TAG_HEADER_LEN)
        .is_some_and(|header| matches!(header[0], 8 | 9 | 18) && header[8..] == [0; 3])
}

#[cfg(test)]
mod tests;
