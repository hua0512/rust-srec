use crate::{
    amf::{
        builder::{FixedSizeMetadata, FixedSizeMetadataError, OnMetaDataBuilder},
        model::AmfScriptData,
    },
    analyzer::{AnalyzerError, FlvAnalyzer, FlvStats},
    constants::METADATA_CREATOR,
    utils::FLV_PREVIOUS_TAG_SIZE,
};
use bytes::Bytes;
use flv::{
    FlvData, FlvHeader, FlvTag, FlvTagType, FlvWriter, framing::TAG_HEADER_SIZE,
    script::ScriptData, tag::CodecKind,
};
use pipeline_common::SplitReason;
use pipeline_common::{
    FormatStrategy, PostWriteAction, WriterConfig, WriterState, expand_filename_template,
};
use std::{
    fs::OpenOptions,
    io::{BufWriter, Seek, Write},
    path::{Path, PathBuf},
    time::Instant,
};

#[cfg(feature = "progress")]
use tracing::Span;
use tracing::info;
#[cfg(feature = "progress")]
use tracing_indicatif::span_ext::IndicatifSpanExt;

const METADATA_PATCH_RESERVATION_BYTES: usize = 256;

/// Encoded size of one reserved keyframe index slot, an AMF0 number.
const KEYFRAME_SLOT_BYTES: usize = 9;

/// Error type for FLV strategy
#[derive(Debug, thiserror::Error)]
pub enum FlvStrategyError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("FLV error: {0}")]
    Flv(#[from] flv::FlvError),
    #[error("Analysis error: {0}")]
    Analysis(#[from] AnalyzerError),
    #[error("Fixed-size metadata error: {0}")]
    FixedSizeMetadata(#[from] FixedSizeMetadataError),
}

/// Typed configuration for FLV writer.
pub struct FlvWriterConfig {
    pub output_dir: PathBuf,
    pub base_name: String,
}

/// FLV-specific format strategy implementation
pub struct FlvFormatStrategy {
    // FLV-specific state
    analyzer: FlvAnalyzer,
    pending_header: Option<FlvHeader>,
    // Internal state
    file_start_instant: Option<Instant>,
    current_tag_count: u64,
    last_status_update: Option<Instant>,
    last_status_bytes: u64,
    /// The most recent split reason received, if any.
    last_split_reason: Option<SplitReason>,
    metadata_patch: Option<MetadataPatch>,
    /// Byte 4 (`TypeFlags`) written in the current segment's FLV header.
    written_header_flags: Option<u8>,
}

/// The `onMetaData` tag to rewrite in place when the file closes.
struct MetadataPatch {
    tag_start: u64,
    timestamp_ms: u32,
    payload_size: usize,
    model: AmfScriptData,
    include_keyframes: bool,
    /// The video sequence header, if it directly follows the metadata tag.
    video_header: Option<FlvTag>,
    /// The AAC sequence header, if audio only started after the first keyframe.
    ///
    /// FLV has no track table, so demuxers take the tracks from the first tags
    /// of the file: FFmpeg stops looking after 5 MB by default and leaves out a
    /// track that starts later. An AAC sequence header is enough for it to keep
    /// the track, so closing the file puts a copy at the start.
    late_audio_header: Option<FlvTag>,
}

impl MetadataPatch {
    fn end(&self) -> u64 {
        self.tag_start + (TAG_HEADER_SIZE + self.payload_size + FLV_PREVIOUS_TAG_SIZE) as u64
    }
}

/// Copies the payload, so a tag kept until the file closes does not hold on to
/// the decoder buffer it was sliced from.
fn detached(tag: &FlvTag) -> FlvTag {
    let mut tag = tag.clone();
    tag.set_data(Bytes::copy_from_slice(tag.data()));
    tag
}

impl Default for FlvFormatStrategy {
    fn default() -> Self {
        Self::new()
    }
}

impl FlvFormatStrategy {
    pub fn new() -> Self {
        Self {
            analyzer: FlvAnalyzer::default(),
            pending_header: None,
            file_start_instant: None,
            current_tag_count: 0,
            last_status_update: None,
            last_status_bytes: 0,
            last_split_reason: None,
            metadata_patch: None,
            written_header_flags: None,
        }
    }

    fn header_flags(has_audio: bool, has_video: bool) -> u8 {
        (u8::from(has_audio) << 2) | u8::from(has_video)
    }

    fn calculate_duration(&self) -> f64 {
        self.analyzer.calculate_duration()
    }

    fn should_update_status(&mut self, state: &WriterState) -> bool {
        const MIN_UPDATE_INTERVAL: std::time::Duration = std::time::Duration::from_millis(250);
        const MIN_BYTES_DELTA: u64 = 512 * 1024; // 512KiB

        let now = Instant::now();
        let last = self.last_status_update.get_or_insert(now);

        let time_due = now.duration_since(*last) >= MIN_UPDATE_INTERVAL;
        let bytes_due = state
            .bytes_written_current_file
            .saturating_sub(self.last_status_bytes)
            >= MIN_BYTES_DELTA;

        if time_due || bytes_due {
            *last = now;
            self.last_status_bytes = state.bytes_written_current_file;
            true
        } else {
            false
        }
    }

    fn update_status(&self, state: &WriterState) {
        // Decorate the current writer span with a progress bar; compiled out
        // when the `progress` feature is disabled (headless library builds).
        #[cfg(feature = "progress")]
        {
            let span = Span::current();
            span.pb_set_position(state.bytes_written_current_file);
            span.pb_set_message(&format!(
                "{} | {} tags | {}s",
                state.current_path.display(),
                self.current_tag_count,
                self.calculate_duration()
            ));
        }
        #[cfg(not(feature = "progress"))]
        let _ = state;
    }

    fn prepare_metadata_patch(
        &mut self,
        tag: &FlvTag,
        tag_start: u64,
    ) -> Result<Option<FlvTag>, FlvStrategyError> {
        if self.metadata_patch.is_some() || !tag.is_script_tag() || tag.is_filtered() {
            return Ok(None);
        }

        let mut cursor = std::io::Cursor::new(tag.data().clone());
        let Ok(script) = ScriptData::demux(&mut cursor) else {
            return Ok(None);
        };
        let Some(properties) =
            crate::amf::on_metadata_value(&script).and_then(amf0::Amf0Value::as_object_properties)
        else {
            return Ok(None);
        };
        let Ok(mut model) = AmfScriptData::from_amf_object_ref(properties) else {
            return Ok(None);
        };
        model.metadatacreator = Some(METADATA_CREATOR.to_owned());

        let include_keyframes = model.spacer_size.is_some() || model.keyframes.is_some();
        let prepared_tag = if model.spacer_size.is_none() {
            let builder = OnMetaDataBuilder::from_script_data(model.clone());
            let (canonical, _) = builder
                .clone()
                .build_bytes(0, false)
                .map_err(FixedSizeMetadataError::from)?;
            let reserved =
                builder.build_fixed_size(canonical.len() + METADATA_PATCH_RESERVATION_BYTES)?;
            Some(FlvTag::new(
                tag.timestamp_ms,
                tag.stream_id,
                tag.tag_type(),
                tag.is_filtered(),
                Bytes::from(reserved.bytes),
            ))
        } else {
            None
        };
        let payload_size = prepared_tag
            .as_ref()
            .map_or_else(|| tag.data().len(), |prepared| prepared.data().len());

        self.metadata_patch = Some(MetadataPatch {
            tag_start,
            timestamp_ms: tag.timestamp_ms,
            payload_size,
            model,
            include_keyframes,
            video_header: None,
            late_audio_header: None,
        });
        Ok(prepared_tag)
    }

    /// Keeps the sequence headers that closing the file may need. Call before
    /// `tag` is analyzed.
    fn note_sequence_header(&mut self, tag: &FlvTag, tag_start: u64) {
        let Some(patch) = &mut self.metadata_patch else {
            return;
        };
        let stats = &self.analyzer.stats;
        if tag.is_video_sequence_header() && tag_start == patch.end() {
            patch.video_header = Some(detached(tag));
        } else if tag.is_audio_sequence_header()
            && tag.classification().codec == Some(CodecKind::Aac)
            && !stats.has_audio
            && stats
                .video_stats
                .as_ref()
                .is_some_and(|video| video.first_keyframe_timestamp.is_some())
        {
            patch.late_audio_header = Some(detached(tag));
        }
    }

    /// Builds the final metadata payload, `released` bytes smaller than the
    /// reserved one.
    fn build_final_metadata(
        patch: &MetadataPatch,
        stats: &FlvStats,
        released: usize,
    ) -> Result<FixedSizeMetadata, FixedSizeMetadataError> {
        let mut model = patch.model.clone();
        if let Some(slots) = &mut model.spacer_size {
            *slots = slots.saturating_sub(released.div_ceil(KEYFRAME_SLOT_BYTES));
        }
        let mut builder = OnMetaDataBuilder::from_script_data(model).with_stats(stats);
        if patch.include_keyframes
            && let Some(video_stats) = &stats.video_stats
        {
            let (times, filepositions) = video_stats
                .keyframes
                .iter()
                .map(|keyframe| (keyframe.timestamp_s, keyframe.file_position))
                .unzip();
            builder = builder.with_final_keyframes(times, filepositions);
        }
        builder.build_fixed_size(patch.payload_size.saturating_sub(released))
    }

    /// Rewrites the metadata tag with the final stats, and gives part of its
    /// reserved space to a copy of a late audio header. The rewritten tags take
    /// up exactly the bytes they replace, so no media moves.
    fn rewrite_metadata(
        writer: &mut FlvWriter<BufWriter<std::fs::File>>,
        path: &Path,
        patch: MetadataPatch,
        stats: &FlvStats,
    ) -> Result<(), FlvStrategyError> {
        // The video header stays first: demuxers number tracks in the order
        // they appear, and joining files by stream index needs the same order
        // in each one.
        let mut headers = match (&patch.video_header, &patch.late_audio_header) {
            (Some(video), Some(audio)) => {
                let mut audio = audio.clone();
                audio.timestamp_ms = video.timestamp_ms;
                vec![video.clone(), audio]
            }
            _ => Vec::new(),
        };
        let audio_size = headers
            .last()
            .map_or(0, |audio| audio.size() + FLV_PREVIOUS_TAG_SIZE);
        let mut metadata = Self::build_final_metadata(&patch, stats, audio_size);
        if audio_size > 0 && matches!(metadata, Err(FixedSizeMetadataError::TooLarge { .. })) {
            headers.clear();
            metadata = Self::build_final_metadata(&patch, stats, 0);
        }

        let metadata = match metadata {
            Ok(metadata) => metadata,
            Err(FixedSizeMetadataError::TooLarge { target, minimum }) => {
                tracing::warn!(
                    path = %path.display(),
                    target,
                    minimum,
                    "Metadata reservation is too small; leaving the script tag unchanged"
                );
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        };
        if metadata.truncated {
            tracing::warn!(
                path = %path.display(),
                keyframes_written = metadata.keyframes_written,
                "Reduced FLV keyframe index to fit the reserved metadata space"
            );
        }
        if !headers.is_empty() {
            info!(path = %path.display(), "Audio started late; adding its header to the start of the file");
        }

        writer
            .writer
            .seek(std::io::SeekFrom::Start(patch.tag_start))?;
        writer.write_tag(FlvTagType::ScriptData, &metadata.bytes, patch.timestamp_ms)?;
        for header in &headers {
            writer.write_tag_f(header)?;
        }
        writer.flush()?;
        Ok(())
    }
}

impl FormatStrategy<FlvData> for FlvFormatStrategy {
    type Writer = FlvWriter<BufWriter<std::fs::File>>;
    type StrategyError = FlvStrategyError;

    fn create_writer(&self, path: &Path) -> Result<Self::Writer, Self::StrategyError> {
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)?;
        let buf_writer = BufWriter::with_capacity(1024 * 1024, file);
        Ok(FlvWriter::new(buf_writer)?)
    }

    fn should_open_file(&mut self, item: &FlvData) -> bool {
        match item {
            FlvData::Header(header) => {
                self.pending_header = Some(header.clone());
                false
            }
            FlvData::Tag(_) => true,
            FlvData::Split(_) | FlvData::EndOfSequence(_) => false,
        }
    }

    fn write_item(
        &mut self,
        writer: &mut Self::Writer,
        item: &FlvData,
    ) -> Result<u64, Self::StrategyError> {
        match item {
            FlvData::Header(header) => {
                self.pending_header = Some(header.clone());
                Ok(0)
            }
            FlvData::Tag(tag) => {
                let mut bytes_written = 0;

                // If a header is pending, write it first.
                if let Some(header) = self.pending_header.take() {
                    self.analyzer
                        .analyze_header(&header)
                        .map_err(FlvStrategyError::Analysis)?;
                    writer.write_header(&header)?;
                    self.written_header_flags =
                        Some(Self::header_flags(header.has_audio, header.has_video));
                    bytes_written += 13;
                }

                self.current_tag_count += 1;

                let tag_start = self.analyzer.stats.file_size;
                let prepared_tag = self.prepare_metadata_patch(tag, tag_start)?;
                let tag = prepared_tag.as_ref().unwrap_or(tag);
                self.note_sequence_header(tag, tag_start);

                self.analyzer
                    .analyze_tag(tag)
                    .map_err(FlvStrategyError::Analysis)?;

                writer.write_tag_f(tag)?;
                bytes_written += (11 + 4 + tag.data().len()) as u64;
                Ok(bytes_written)
            }
            FlvData::Split(reason) => {
                self.last_split_reason = Some(reason.clone());
                Ok(0)
            }
            FlvData::EndOfSequence(_) => {
                tracing::debug!("Received EndOfSequence, stream ending");
                Ok(0)
            }
        }
    }

    fn should_rotate_file(&self, _config: &WriterConfig, _state: &WriterState) -> bool {
        false
    }

    fn next_file_path(&self, config: &WriterConfig, state: &WriterState) -> PathBuf {
        let sequence = state.file_sequence_number;

        let extension = &config.file_extension;
        let file_name = expand_filename_template(&config.file_name_template, Some(sequence));
        config.base_path.join(format!("{file_name}.{extension}"))
    }

    fn on_file_open(
        &mut self,
        _writer: &mut Self::Writer,
        path: &Path,
        _config: &WriterConfig,
        _state: &WriterState,
    ) -> Result<u64, Self::StrategyError> {
        self.file_start_instant = Some(Instant::now());
        self.analyzer.reset();
        self.current_tag_count = 0;
        self.last_status_update = None;
        self.last_status_bytes = 0;
        self.last_split_reason = None;
        self.metadata_patch = None;
        self.written_header_flags = None;

        info!(path = %path.display(), "Opening segment");

        // Initialize the span's progress bar (compiled out without `progress`).
        #[cfg(feature = "progress")]
        {
            let span = Span::current();
            span.pb_set_message(&format!("Writing {}", path.display()));
        }

        Ok(0)
    }

    fn on_file_close(
        &mut self,
        writer: &mut Self::Writer,
        path: &Path,
        _config: &WriterConfig,
        _state: &WriterState,
    ) -> Result<u64, Self::StrategyError> {
        writer.flush()?;

        let duration_secs = self.calculate_duration();
        let tag_count = self.current_tag_count;
        let written_header_flags = self.written_header_flags.take();
        let mut analyzer = std::mem::take(&mut self.analyzer);

        if let Ok(stats) = analyzer.build_stats() {
            info!("Path : {}: {}", path.display(), stats);
            let observed_flags = Self::header_flags(stats.has_audio, stats.has_video);
            if written_header_flags.is_some_and(|written| written != observed_flags) {
                writer.writer.seek(std::io::SeekFrom::Start(4))?;
                writer.writer.write_all(&[observed_flags])?;
                writer.writer.flush()?;
            }
            if let Some(patch) = self.metadata_patch.take() {
                Self::rewrite_metadata(writer, path, patch, stats)?;
            }

            info!(
                path = %path.display(),
                tags = tag_count,
                duration_secs = ?duration_secs,
                "Closed segment"
            );
        } else {
            info!(
                path = %path.display(),
                tags = tag_count,
                duration_secs = ?duration_secs,
                "Closed segment"
            );
        }

        // Reset the analyzer and place it back into the strategy object for the next file segment.
        analyzer.reset();
        self.analyzer = analyzer;

        Ok(0)
    }

    fn after_item_written(
        &mut self,
        item: &FlvData,
        _bytes_written: u64,
        state: &WriterState,
    ) -> Result<PostWriteAction, Self::StrategyError> {
        if self.should_update_status(state) {
            self.update_status(state);
        }
        if state.items_written_total.is_multiple_of(50000) {
            tracing::debug!(
                tags_written = state.items_written_total,
                "Writer progress..."
            );
        }
        if self.current_tag_count > 0
            && matches!(
                item,
                FlvData::Split(_) | FlvData::EndOfSequence(_) | FlvData::Header(_)
            )
        {
            return Ok(PostWriteAction::RotateOnNextItem);
        }
        Ok(PostWriteAction::None)
    }

    fn current_media_duration_secs(&self) -> f64 {
        self.calculate_duration()
    }

    fn close_context(&self) -> Option<SplitReason> {
        self.last_split_reason.clone()
    }
}

#[cfg(test)]
mod tests {
    use std::{
        borrow::Cow,
        io::Seek,
        path::{Path, PathBuf},
        sync::{Arc, Mutex},
    };

    use amf0::Amf0Value;
    use bytes::Bytes;
    use flv::{
        audio::AudioFourCC,
        parser::FlvParser,
        script::ScriptData,
        video::{VideoCodecId, VideoFourCC},
    };
    use pipeline_common::{PipelineError, ProtocolWriter, WriterCallbacks};

    use super::*;
    use crate::writer::FlvWriter as RecordingWriter;

    fn recording_writer(output_dir: &Path) -> (RecordingWriter, Arc<Mutex<Option<PathBuf>>>) {
        let mut writer = RecordingWriter::new(FlvWriterConfig {
            output_dir: output_dir.to_path_buf(),
            base_name: "segment-%i".to_string(),
        });
        let opened_path = Arc::new(Mutex::new(None));
        let callback_path = Arc::clone(&opened_path);
        writer.set_on_segment_start_callback(move |path, _| {
            *callback_path.lock().unwrap() = Some(path.to_path_buf());
        });
        (writer, opened_path)
    }

    fn run_writer(writer: &mut RecordingWriter, items: impl IntoIterator<Item = FlvData>) {
        let items = items.into_iter().collect::<Vec<_>>();
        let (tx, rx) =
            tokio::sync::mpsc::channel::<Result<FlvData, PipelineError>>(items.len().max(1));
        for item in items {
            tx.blocking_send(Ok(item)).unwrap();
        }
        drop(tx);
        writer.run(rx.into()).unwrap();
    }

    fn recorded_path(opened_path: &Arc<Mutex<Option<PathBuf>>>) -> PathBuf {
        opened_path.lock().unwrap().clone().unwrap()
    }

    fn read_first_tag(path: &Path) -> FlvTag {
        let file = std::fs::File::open(path).unwrap();
        let mut reader = std::io::BufReader::new(file);
        FlvParser::parse_header(&mut reader).unwrap();
        reader.seek(std::io::SeekFrom::Start(13)).unwrap();
        FlvParser::parse_tag(&mut reader).unwrap().unwrap().0
    }

    fn read_metadata_properties(
        opened_path: &Arc<Mutex<Option<PathBuf>>>,
    ) -> Vec<(Cow<'static, str>, Amf0Value<'static>)> {
        let tag = read_first_tag(&recorded_path(opened_path));
        assert_eq!(tag.tag_type(), FlvTagType::ScriptData);
        let mut cursor = std::io::Cursor::new(tag.data().clone());
        let script = ScriptData::demux(&mut cursor).unwrap();
        match script.data.into_iter().next().unwrap() {
            Amf0Value::Object(properties) | Amf0Value::EcmaArray(properties) => {
                properties.into_owned()
            }
            value => panic!("expected metadata properties, got {value:?}"),
        }
    }

    fn metadata_property<'a>(
        properties: &'a [(Cow<'static, str>, Amf0Value<'static>)],
        key: &str,
    ) -> &'a Amf0Value<'static> {
        properties
            .iter()
            .find(|(candidate, _)| candidate == key)
            .map(|(_, value)| value)
            .unwrap()
    }

    #[test]
    #[ignore = "requires ffmpeg with libx264"]
    fn every_long_gop_segment_decodes_independently() {
        use std::{process::Command, time::Duration};

        use pipeline_common::{
            CancellationToken, PipelineConfig, PipelineProvider, StreamerContext,
        };

        use crate::{FlvPipeline, FlvPipelineConfig};

        let temp = tempfile::tempdir().unwrap();
        let original = temp.path().join("input.flv");
        let encode = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=128x96:rate=25",
            ])
            .args(["-f", "lavfi", "-i", "sine=sample_rate=44100", "-t", "6"])
            .args([
                "-c:v",
                "libx264",
                "-bf",
                "0",
                "-g",
                "125",
                "-sc_threshold",
                "0",
            ])
            .args(["-c:a", "aac"])
            .arg(&original)
            .output()
            .unwrap();
        assert!(
            encode.status.success(),
            "{}",
            String::from_utf8_lossy(&encode.stderr)
        );
        let decode = |path: &Path, media: &str, format: &str| {
            let decoded = Command::new("ffmpeg")
                .args(["-v", "error", "-xerror", "-i"])
                .arg(path)
                .args(["-map", media, "-fps_mode", "passthrough", "-f", format, "-"])
                .output()
                .unwrap();
            assert!(
                decoded.status.success() && !decoded.stdout.is_empty(),
                "{}: {}",
                path.display(),
                String::from_utf8_lossy(&decoded.stderr)
            );
            decoded.stdout
        };
        let expected = decode(&original, "0:v:0", "rawvideo");
        let audio_bytes = decode(&original, "0:a:0", "s16le").len();
        let mut reader = std::io::BufReader::new(std::fs::File::open(&original).unwrap());
        let mut input = vec![FlvData::Header(
            FlvParser::parse_header(&mut reader).unwrap(),
        )];
        FlvParser::parse_tags(
            &mut reader,
            |tag, _, _| input.push(FlvData::Tag(tag.clone())),
            9,
        )
        .unwrap();

        // A shorter AAC-LC configuration for the same mono 44.1 kHz
        // stream triggers a configuration change in the middle of the GOP.
        let mut changed = input.clone();
        let at = changed
            .iter()
            .position(|item| {
                matches!(item,
            FlvData::Tag(t) if t.timestamp_ms >= 2000)
            })
            .unwrap();
        changed.insert(
            at,
            FlvData::Tag(FlvTag::new(
                2000,
                0,
                FlvTagType::Audio,
                false,
                Bytes::from_static(b"\xaf\0\x12\x08"),
            )),
        );

        // Both limits are exceeded twice before the second IDR.
        for (common, items) in [
            (
                PipelineConfig::builder()
                    .max_duration(Duration::from_secs(1))
                    .build(),
                &input,
            ),
            (
                PipelineConfig::builder().max_file_size(16384).build(),
                &input,
            ),
            (PipelineConfig::default(), &changed),
        ] {
            let context = StreamerContext::arc_new(CancellationToken::new());
            let pipeline = FlvPipeline::with_config(context, &common, FlvPipelineConfig::default())
                .build_pipeline();
            let mut out = Vec::new();
            pipeline
                .run(
                    items.iter().cloned().map(Ok::<_, PipelineError>),
                    &mut |item| out.push(item.unwrap()),
                )
                .unwrap();
            let dir = tempfile::tempdir().unwrap();
            let (mut writer, _) = recording_writer(dir.path());
            run_writer(&mut writer, out);
            let mut paths: Vec<_> = std::fs::read_dir(dir.path())
                .unwrap()
                .map(|f| f.unwrap().path())
                .collect();
            paths.sort();
            assert_eq!(paths.len(), 2);
            let frames: Vec<_> = paths
                .iter()
                .flat_map(|path| decode(path, "0:v:0", "rawvideo"))
                .collect();
            // An AAC decoder opened midstream has fresh overlap state. Check
            // the sample count, since the initial PCM values can differ.
            assert_eq!(
                paths
                    .iter()
                    .map(|path| decode(path, "0:a:0", "s16le").len())
                    .sum::<usize>(),
                audio_bytes
            );
            assert!(
                frames == expected,
                "independent decoding changed or lost video frames"
            );
        }
    }

    #[test]
    fn writer_patches_reserved_metadata_before_run_returns() {
        let tempdir = tempfile::tempdir().unwrap();
        let (mut writer, opened_path) = recording_writer(tempdir.path());
        let (payload, _) = OnMetaDataBuilder::new()
            .with_placeholder_keyframes(20)
            .build_bytes(0, false)
            .unwrap();

        run_writer(
            &mut writer,
            [
                FlvData::Header(FlvHeader::new(false, true)),
                FlvData::Tag(FlvTag::new(
                    0,
                    0,
                    FlvTagType::ScriptData,
                    false,
                    Bytes::from(payload),
                )),
                crate::test_utils::create_video_tag(0, true),
                crate::test_utils::create_video_tag(8_323, true),
            ],
        );

        let properties = read_metadata_properties(&opened_path);
        assert_eq!(
            metadata_property(&properties, "duration"),
            &Amf0Value::Number(8.323)
        );
    }

    #[test]
    fn writer_preserves_av1_fourcc_when_patching_metadata() {
        let tempdir = tempfile::tempdir().unwrap();
        let (mut writer, opened_path) = recording_writer(tempdir.path());
        let (payload, _) = OnMetaDataBuilder::new()
            .with_video_codec(VideoFourCC::Av01)
            .build_bytes(0, false)
            .unwrap();

        run_writer(
            &mut writer,
            [
                FlvData::Header(FlvHeader::new(false, true)),
                FlvData::Tag(FlvTag::new(
                    0,
                    0,
                    FlvTagType::ScriptData,
                    false,
                    Bytes::from(payload),
                )),
                FlvData::Tag(FlvTag::new(
                    0,
                    0,
                    FlvTagType::Video,
                    false,
                    Bytes::from_static(b"\x90av01\x81\r\x0c\0"),
                )),
            ],
        );

        let properties = read_metadata_properties(&opened_path);
        assert_eq!(
            metadata_property(&properties, "videocodecid"),
            &Amf0Value::Number(VideoFourCC::Av01.as_u32() as f64)
        );
    }

    #[test]
    fn writer_preserves_legacy_h263_codec_when_patching_metadata() {
        let tempdir = tempfile::tempdir().unwrap();
        let (mut writer, opened_path) = recording_writer(tempdir.path());
        let (payload, _) = OnMetaDataBuilder::new()
            .with_video_codec(VideoCodecId::SorensonH263)
            .build_bytes(0, false)
            .unwrap();

        run_writer(
            &mut writer,
            [
                FlvData::Header(FlvHeader::new(false, true)),
                FlvData::Tag(FlvTag::new(
                    0,
                    0,
                    FlvTagType::ScriptData,
                    false,
                    Bytes::from(payload),
                )),
                // 0x12 = KeyFrame + SorensonH263: legacy codecs never emit a
                // sequence header, so `analyze_video_tag` records no codec.
                FlvData::Tag(FlvTag::new(
                    0,
                    0,
                    FlvTagType::Video,
                    false,
                    Bytes::from_static(&[0x12, 0x00, 0x00, 0x84]),
                )),
                FlvData::Tag(FlvTag::new(
                    2_000,
                    0,
                    FlvTagType::Video,
                    false,
                    Bytes::from_static(&[0x12, 0x00, 0x00, 0x84]),
                )),
            ],
        );

        let properties = read_metadata_properties(&opened_path);
        assert_eq!(
            metadata_property(&properties, "videocodecid"),
            &Amf0Value::Number(VideoCodecId::SorensonH263 as u8 as f64)
        );
    }

    #[test]
    fn writer_preserves_opus_fourcc_when_patching_metadata() {
        let tempdir = tempfile::tempdir().unwrap();
        let (mut writer, opened_path) = recording_writer(tempdir.path());
        let (payload, _) = OnMetaDataBuilder::new()
            .with_audio_codec(AudioFourCC::Opus)
            .build_bytes(0, false)
            .unwrap();

        run_writer(
            &mut writer,
            [
                FlvData::Header(FlvHeader::new(true, false)),
                FlvData::Tag(FlvTag::new(
                    0,
                    0,
                    FlvTagType::ScriptData,
                    false,
                    Bytes::from(payload),
                )),
                // ExHeader + SequenceStart with the Opus FourCC, so
                // `analyze_audio_tag` records the enhanced codec.
                FlvData::Tag(FlvTag::new(
                    0,
                    0,
                    FlvTagType::Audio,
                    false,
                    Bytes::from_static(b"\x90Opus\x01"),
                )),
                FlvData::Tag(FlvTag::new(
                    2_000,
                    0,
                    FlvTagType::Audio,
                    false,
                    Bytes::from_static(b"\x91Opus\xAA"),
                )),
            ],
        );

        let properties = read_metadata_properties(&opened_path);
        assert_eq!(
            metadata_property(&properties, "audiocodecid"),
            &Amf0Value::Number(AudioFourCC::Opus.as_u32() as f64)
        );
    }

    #[test]
    fn writer_reserves_and_patches_unreserved_audio_metadata() {
        let tempdir = tempfile::tempdir().unwrap();
        let (mut writer, opened_path) = recording_writer(tempdir.path());

        run_writer(
            &mut writer,
            [
                FlvData::Header(FlvHeader::new(true, false)),
                crate::test_utils::create_script_tag(0, false),
                crate::test_utils::create_audio_tag(0),
                crate::test_utils::create_audio_tag(2_000),
            ],
        );

        let properties = read_metadata_properties(&opened_path);
        assert_eq!(
            metadata_property(&properties, "duration"),
            &Amf0Value::Number(2.0)
        );
        assert_eq!(
            metadata_property(&properties, "hasAudio"),
            &Amf0Value::Boolean(true)
        );
    }

    #[test]
    fn writer_preserves_filtered_script_payload_even_when_it_is_parseable() {
        let tempdir = tempfile::tempdir().unwrap();
        let (mut writer, opened_path) = recording_writer(tempdir.path());
        let FlvData::Tag(mut script_tag) = crate::test_utils::create_script_tag(0, false) else {
            unreachable!();
        };
        script_tag.set_filtered(true);
        let original_payload = script_tag.data().clone();

        run_writer(
            &mut writer,
            [
                FlvData::Header(FlvHeader::new(true, true)),
                FlvData::Tag(script_tag),
            ],
        );

        let tag = read_first_tag(&recorded_path(&opened_path));
        assert_eq!(tag.tag_type(), FlvTagType::ScriptData);
        assert!(tag.is_filtered());
        assert_eq!(tag.data(), &original_payload);
    }

    #[test]
    fn split_and_eos_immediately_close_and_patch_completed_segment_before_next_tags() {
        let tempdir = tempfile::tempdir().unwrap();
        let config = WriterConfig::new(
            tempdir.path().to_path_buf(),
            "segment-%i".to_string(),
            "flv".to_string(),
        );
        let mut task = pipeline_common::WriterTask::new(config, FlvFormatStrategy::new());

        let opened = Arc::new(Mutex::new(Vec::<(PathBuf, u32)>::new()));
        let closed = Arc::new(Mutex::new(Vec::<(
            PathBuf,
            u32,
            f64,
            u64,
            Option<SplitReason>,
        )>::new()));
        let opened_cb = Arc::clone(&opened);
        let closed_cb = Arc::clone(&closed);
        task.set_on_file_open_callback(move |path, seq| {
            opened_cb.lock().unwrap().push((path.to_path_buf(), seq));
        });
        task.set_on_file_close_callback(move |segment| {
            closed_cb.lock().unwrap().push((
                segment.path.to_path_buf(),
                segment.sequence,
                segment.duration_secs,
                segment.size_bytes,
                segment.split_reason.cloned(),
            ));
        });

        for leading in [
            FlvData::Header(FlvHeader::new(false, true)),
            FlvData::Split(SplitReason::Discontinuity),
            FlvData::Header(FlvHeader::new(false, true)),
        ] {
            task.process_item(leading).unwrap();
        }
        assert!(task.get_current_file_path().is_none());
        assert!(opened.lock().unwrap().is_empty());

        let (payload, _) = OnMetaDataBuilder::new()
            .with_placeholder_keyframes(10)
            .build_bytes(0, false)
            .unwrap();
        task.process_item(FlvData::Tag(FlvTag::new(
            0,
            0,
            FlvTagType::ScriptData,
            false,
            Bytes::from(payload),
        )))
        .unwrap();
        task.process_item(crate::test_utils::create_video_tag(0, true))
            .unwrap();
        task.process_item(crate::test_utils::create_video_tag(4_250, true))
            .unwrap();
        assert!(task.get_current_file_path().is_some());
        assert!(closed.lock().unwrap().is_empty());

        // Split immediately closes, patches onMetaData, and notifies completion
        // before any item from the next segment arrives.
        task.process_item(FlvData::Split(SplitReason::SizeLimit))
            .unwrap();
        assert!(task.get_current_file_path().is_none());
        {
            let closed_guard = closed.lock().unwrap();
            assert_eq!(closed_guard.len(), 1);
            let (ref seg0_path, seq, dur, size, ref reason) = closed_guard[0];
            assert_eq!(seq, 0);
            assert_eq!(dur, 4.25);
            assert!(size > 0);
            assert!(matches!(reason, Some(SplitReason::SizeLimit)));

            let first_tag = read_first_tag(seg0_path);
            let mut cursor = std::io::Cursor::new(first_tag.data().clone());
            let script = ScriptData::demux(&mut cursor).unwrap();
            let props = script.data[0].as_object_properties().unwrap();
            assert_eq!(
                metadata_property(props, "duration"),
                &Amf0Value::Number(4.25)
            );
        }

        // Trailing Header + EndOfSequence with no media tags must not create segment-1.flv.
        task.process_item(FlvData::Header(FlvHeader::new(false, true)))
            .unwrap();
        task.process_item(FlvData::EndOfSequence(Bytes::new()))
            .unwrap();
        task.close().unwrap();

        assert_eq!(opened.lock().unwrap().len(), 1);
        assert_eq!(closed.lock().unwrap().len(), 1);
        assert_eq!(std::fs::read_dir(tempdir.path()).unwrap().count(), 1);
    }

    #[test]
    fn writer_patches_set_data_frame_after_leading_cue_point() {
        let tempdir = tempfile::tempdir().unwrap();
        let (mut writer, opened_path) = recording_writer(tempdir.path());

        let mut cue_buf = Vec::new();
        amf0::Amf0Encoder::encode_string(&mut cue_buf, "onCuePoint").unwrap();
        amf0::Amf0Encoder::encode(
            &mut cue_buf,
            &Amf0Value::Object(Cow::Owned(vec![(
                Cow::Borrowed("name"),
                Amf0Value::String(Cow::Borrowed("intro")),
            )])),
        )
        .unwrap();
        let cue_payload = Bytes::from(cue_buf);

        let mut meta_buf = Vec::new();
        amf0::Amf0Encoder::encode_string(&mut meta_buf, "@setDataFrame").unwrap();
        amf0::Amf0Encoder::encode_string(&mut meta_buf, "onMetaData").unwrap();
        amf0::Amf0Encoder::encode(
            &mut meta_buf,
            &Amf0Value::EcmaArray(Cow::Owned(vec![(
                Cow::Borrowed("videocodecid"),
                Amf0Value::Number(VideoFourCC::Av01.as_u32() as f64),
            )])),
        )
        .unwrap();

        run_writer(
            &mut writer,
            [
                FlvData::Header(FlvHeader::new(false, true)),
                FlvData::Tag(FlvTag::new(
                    0,
                    0,
                    FlvTagType::ScriptData,
                    false,
                    cue_payload.clone(),
                )),
                FlvData::Tag(FlvTag::new(
                    0,
                    0,
                    FlvTagType::ScriptData,
                    false,
                    Bytes::from(meta_buf),
                )),
                FlvData::Tag(FlvTag::new(
                    0,
                    0,
                    FlvTagType::Video,
                    false,
                    Bytes::from_static(b"\x90av01\x81\r\x0c\0"),
                )),
                crate::test_utils::create_video_tag(3_000, true),
            ],
        );

        let file = std::fs::File::open(recorded_path(&opened_path)).unwrap();
        let mut reader = std::io::BufReader::new(file);
        FlvParser::parse_header(&mut reader).unwrap();
        reader.seek(std::io::SeekFrom::Start(13)).unwrap();

        let (tag0, _) = FlvParser::parse_tag(&mut reader).unwrap().unwrap();
        let mut prev = [0u8; 4];
        std::io::Read::read_exact(&mut reader, &mut prev).unwrap();
        assert_eq!(tag0.data(), &cue_payload);

        let (tag1, _) = FlvParser::parse_tag(&mut reader).unwrap().unwrap();
        let mut cursor = std::io::Cursor::new(tag1.data().clone());
        let script = ScriptData::demux(&mut cursor).unwrap();
        let props = crate::amf::on_metadata_value(&script)
            .unwrap()
            .as_object_properties()
            .unwrap();
        assert_eq!(
            metadata_property(props, "duration"),
            &Amf0Value::Number(3.0)
        );
        assert_eq!(
            metadata_property(props, "videocodecid"),
            &Amf0Value::Number(VideoFourCC::Av01.as_u32() as f64)
        );
    }

    #[test]
    fn late_aac_header_is_copied_to_the_start_without_moving_media() {
        use crate::test_utils::{
            create_audio_sequence_header, create_audio_tag, create_script_tag,
            create_video_sequence_header, create_video_tag,
        };

        let (reserved_index, _) = OnMetaDataBuilder::new()
            .with_placeholder_keyframes(20)
            .build_bytes(0, false)
            .unwrap();
        let reserved_index = FlvData::Tag(FlvTag::new(
            0,
            0,
            FlvTagType::ScriptData,
            false,
            Bytes::from(reserved_index),
        ));
        let late_audio = [
            create_video_sequence_header(0, 1),
            create_video_tag(0, true),
            create_video_tag(8_000, true),
            create_audio_sequence_header(8_000, 1),
            create_audio_tag(8_010),
        ];
        let early_audio = [
            create_video_sequence_header(0, 1),
            create_audio_sequence_header(0, 1),
            create_video_tag(0, true),
            create_audio_tag(10),
        ];
        for (metadata, media, copied) in [
            (reserved_index.clone(), &late_audio[..], true),
            (create_script_tag(0, false), &late_audio[..], true),
            (reserved_index, &early_audio[..], false),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let (mut writer, opened_path) = recording_writer(dir.path());
            run_writer(
                &mut writer,
                [FlvData::Header(FlvHeader::new(false, true)), metadata]
                    .into_iter()
                    .chain(media.iter().cloned()),
            );

            let path = recorded_path(&opened_path);
            let mut reader = std::io::BufReader::new(std::fs::File::open(&path).unwrap());
            let header = FlvParser::parse_header(&mut reader).unwrap();
            assert!(header.has_audio && header.has_video);
            let mut tags = Vec::new();
            FlvParser::parse_tags(
                &mut reader,
                |tag, _, position| tags.push((position, tag.clone())),
                9,
            )
            .unwrap();

            let mut expected = media.to_vec();
            if copied {
                expected.insert(1, create_audio_sequence_header(0, 1));
            }
            let written: Vec<_> = tags[1..]
                .iter()
                .map(|(_, tag)| FlvData::Tag(tag.clone()))
                .collect();
            assert_eq!(written, expected);
            assert_eq!(
                std::fs::metadata(&path).unwrap().len(),
                13 + tags
                    .iter()
                    .map(|(_, tag)| tag.size() as u64 + 4)
                    .sum::<u64>()
            );

            let properties = read_metadata_properties(&opened_path);
            let Some((_, keyframes)) = properties.iter().find(|(key, _)| key == "keyframes") else {
                continue;
            };
            let indexed: Vec<_> = keyframes
                .as_object_properties()
                .unwrap()
                .iter()
                .find(|(key, _)| key == "filepositions")
                .and_then(|(_, positions)| positions.as_array())
                .unwrap()
                .iter()
                .map(|position| position.as_number().unwrap() as u64)
                .collect();
            let keyframes: Vec<_> = tags
                .iter()
                .filter(|(_, tag)| tag.is_key_frame_nalu())
                .map(|(position, _)| *position)
                .collect();
            assert_eq!(indexed, keyframes);
        }
    }

    #[test]
    fn reconciles_flv_header_flags_on_close_from_observed_tags() {
        let dir = tempfile::tempdir().unwrap();

        // Video-only segment whose initial header advertised both audio and video
        // must have header byte 4 reconciled to video-only (0x01) on close.
        let (mut writer, opened_path) = recording_writer(dir.path());
        run_writer(
            &mut writer,
            [
                FlvData::Header(FlvHeader::new(true, true)),
                crate::test_utils::create_video_sequence_header(0, 1),
                crate::test_utils::create_video_tag(0, true),
                crate::test_utils::create_video_tag(40, false),
            ],
        );
        let video_only_header = {
            let file = std::fs::File::open(recorded_path(&opened_path)).unwrap();
            FlvParser::parse_header(&mut std::io::BufReader::new(file)).unwrap()
        };
        assert!(!video_only_header.has_audio);
        assert!(video_only_header.has_video);

        // Segment with both audio and video tags keeps both flags set.
        let dir_av = tempfile::tempdir().unwrap();
        let (mut writer_av, opened_av) = recording_writer(dir_av.path());
        run_writer(
            &mut writer_av,
            [
                FlvData::Header(FlvHeader::new(false, true)),
                crate::test_utils::create_video_sequence_header(0, 1),
                crate::test_utils::create_audio_sequence_header(0, 1),
                crate::test_utils::create_video_tag(0, true),
                crate::test_utils::create_audio_tag(0),
            ],
        );
        let av_header = {
            let file = std::fs::File::open(recorded_path(&opened_av)).unwrap();
            FlvParser::parse_header(&mut std::io::BufReader::new(file)).unwrap()
        };
        assert!(av_header.has_audio);
        assert!(av_header.has_video);
    }
}
