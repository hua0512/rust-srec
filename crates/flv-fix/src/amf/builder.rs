use crate::amf::model::{AmfScriptData, KeyframeData};
use crate::analyzer::FlvStats;
use crate::constants::METADATA_CREATOR;
use amf0::{Amf0Encoder, Amf0Marker, Amf0Value, Amf0WriteError};
use byteorder::{BigEndian, WriteBytesExt};
use std::borrow::Cow;
use tracing::debug;

const NATURAL_METADATA_KEY_ORDER: &[&str] = &[
    "duration",
    "width",
    "height",
    "videodatarate",
    "framerate",
    "videocodecid",
    "audiodatarate",
    "audiosamplerate",
    "audiosamplesize",
    "stereo",
    "audiocodecid",
    "filesize",
    "datasize",
    "videosize",
    "audiosize",
    "lasttimestamp",
    "lastkeyframetimestamp",
    "lastkeyframelocation",
    "hasVideo",
    "hasAudio",
    "hasMetadata",
    "hasKeyframes",
    "canSeekToEnd",
    "metadatacreator",
    "creationdate",
    "keyframes",
];

/// A fluent builder for creating `onMetaData` script data.
const FIXED_PADDING_KEY: &str = "__srec_padding";
const FIXED_PADDING_OVERHEAD: usize = 2 + FIXED_PADDING_KEY.len() + 1 + 4;
const MAX_FLV_TAG_PAYLOAD_SIZE: usize = 0xFF_FFFF;

#[derive(Debug, thiserror::Error)]
pub enum FixedSizeMetadataError {
    #[error(transparent)]
    Amf0(#[from] Amf0WriteError),
    #[error("metadata requires at least {minimum} bytes, target is {target} bytes")]
    TooLarge { target: usize, minimum: usize },
    #[error("cannot pad metadata from {actual} to exactly {target} bytes")]
    CannotPad { target: usize, actual: usize },
    #[error("metadata target exceeds the FLV 24-bit payload limit: {0} bytes")]
    TargetTooLarge(usize),
}

#[derive(Debug)]
pub struct FixedSizeMetadata {
    pub bytes: Vec<u8>,
    pub keyframes_written: usize,
    /// The fixed payload could only hold a subset of the keyframe pairs.
    pub truncated: bool,
}

#[derive(Debug, Default, Clone)]
pub struct OnMetaDataBuilder {
    data: AmfScriptData,
}

impl OnMetaDataBuilder {
    /// Creates a new builder from an existing `AmfScriptData` object,
    /// preserving any custom properties.
    pub fn from_script_data(data: AmfScriptData) -> Self {
        Self { data }
    }

    /// Populates the builder with data from an `FlvStats` object.
    pub fn with_stats(mut self, stats: &FlvStats) -> Self {
        self.data.duration = Some(stats.duration);
        if let Some(video_stats) = &stats.video_stats {
            if let Some(res) = &video_stats.resolution {
                self.data.width = Some(res.width as f64);
                self.data.height = Some(res.height as f64);
            }
            self.data.framerate = Some(video_stats.video_frame_rate as f64);
            // `FlvAnalyzer::analyze_video_tag` only records `video_codec` from
            // sequence-header tags, so keep the `videocodecid` that
            // `from_script_data` parsed from the source `onMetaData` when the
            // analyzer saw none; `get_amf_value_for_key` would otherwise emit
            // its 0.0 fallback.
            if video_stats.video_codec.is_some() {
                self.data.videocodecid = video_stats.video_codec;
            }
            self.data.videosize = Some(video_stats.video_data_size);
            self.data.lastkeyframetimestamp = Some(video_stats.last_keyframe_timestamp);
            self.data.lastkeyframelocation = Some(video_stats.last_keyframe_position);
            self.data.has_keyframes = Some(!video_stats.keyframes.is_empty());
            self.data.can_seek_to_end =
                Some(video_stats.last_keyframe_timestamp == stats.last_timestamp);
        }
        // Same as `videocodecid`: `FlvAnalyzer::analyze_audio_tag` only records
        // `audio_codec` from sequence-header tags, so preserve the value parsed
        // from the source metadata when the analyzer saw none.
        if stats.audio_codec.is_some() {
            self.data.audiocodecid = stats.audio_codec;
        }
        self.data.filesize = Some(stats.file_size);
        self.data.datasize = Some(stats.tags_size);
        self.data.audiosize = Some(stats.audio_data_size);
        self.data.lasttimestamp = Some(stats.last_timestamp);
        self.data.has_video = Some(stats.has_video);
        self.data.has_audio = Some(stats.has_audio);
        self.data.has_metadata = Some(true);
        self
    }

    /// Configures the builder to generate a complete `keyframes` object.
    pub fn with_final_keyframes(mut self, times: Vec<f64>, filepositions: Vec<u64>) -> Self {
        self.data.keyframes = Some(KeyframeData::Final {
            times,
            filepositions,
        });
        self
    }

    /// Configures the builder to generate a `keyframes` object with placeholders.
    pub fn with_placeholder_keyframes(mut self, spacer_size: usize) -> Self {
        self.data.keyframes = Some(KeyframeData::Placeholder { spacer_size });
        self
    }

    pub fn build_fixed_size(
        mut self,
        target_size: usize,
    ) -> Result<FixedSizeMetadata, FixedSizeMetadataError> {
        if target_size > MAX_FLV_TAG_PAYLOAD_SIZE {
            return Err(FixedSizeMetadataError::TargetTooLarge(target_size));
        }
        let target_u32 = target_size as u32;
        self.data.custom_properties.remove(FIXED_PADDING_KEY);
        if self.data.metadatadate.is_none() {
            self.data.metadatadate = Some(time::OffsetDateTime::now_utc());
        }

        let requested_keyframes = self.final_keyframe_count();
        let mut max_keyframes = requested_keyframes;
        if let Some(spacer_size) = self.data.spacer_size {
            max_keyframes = max_keyframes.min(spacer_size / 2);
        }

        // Reserved spacer slots keep the encoded size constant as they are
        // replaced by keyframes. Try the largest permitted index once; only
        // return early when serialization confirms the exact target size.
        if self.data.spacer_size.is_some() {
            let candidate = self.clone().with_keyframe_limit(max_keyframes);
            let (bytes, _) = candidate.build_bytes_inner(target_u32, true, Some(0))?;
            if bytes.len() == target_size {
                return Ok(FixedSizeMetadata {
                    bytes,
                    keyframes_written: max_keyframes,
                    truncated: max_keyframes < requested_keyframes,
                });
            }
        }

        let mut low = 0usize;
        let mut high = max_keyframes;
        let mut best = None;
        while low <= high {
            let candidate_count = low + (high - low) / 2;
            let candidate = self.clone().with_keyframe_limit(candidate_count);
            let (bytes, _) = candidate.build_bytes_inner(target_u32, true, Some(0))?;
            if bytes.len() <= target_size {
                best = Some((candidate_count, bytes.len()));
                low = candidate_count.saturating_add(1);
            } else if candidate_count == 0 {
                break;
            } else {
                high = candidate_count - 1;
            }
        }

        let Some((keyframes_written, minimum_size)) = best else {
            let (bytes, _) =
                self.clone()
                    .with_keyframe_limit(0)
                    .build_bytes_inner(target_u32, true, Some(0))?;
            return Err(FixedSizeMetadataError::TooLarge {
                target: target_size,
                minimum: bytes.len(),
            });
        };

        let mut candidate = self.with_keyframe_limit(keyframes_written);
        let (mut bytes, _) = candidate
            .clone()
            .build_bytes_inner(target_u32, true, Some(0))?;
        if bytes.len() < target_size {
            candidate = candidate.with_fixed_padding(target_size - bytes.len())?;
            (bytes, _) = candidate.build_bytes_inner(target_u32, true, Some(0))?;
        }
        if bytes.len() != target_size {
            return Err(FixedSizeMetadataError::CannotPad {
                target: target_size,
                actual: bytes.len().max(minimum_size),
            });
        }

        Ok(FixedSizeMetadata {
            bytes,
            keyframes_written,
            truncated: keyframes_written < requested_keyframes,
        })
    }

    fn final_keyframe_count(&self) -> usize {
        match &self.data.keyframes {
            Some(KeyframeData::Final {
                times,
                filepositions,
            }) => times.len().min(filepositions.len()),
            _ => 0,
        }
    }

    fn with_keyframe_limit(mut self, limit: usize) -> Self {
        if let Some(KeyframeData::Final {
            times,
            filepositions,
        }) = &mut self.data.keyframes
        {
            let available = times.len().min(filepositions.len());
            let keep = limit.min(available);
            // A single slot keeps the first keyframe. With more room, round
            // evenly spaced indices across the complete pairs, including both
            // ends. Each source is at or after its destination, so compact in
            // place without overwriting a later sample.
            if keep >= 2 && keep < available {
                let intervals = (keep - 1) as u128;
                let span = (available - 1) as u128;
                for dst in 1..keep {
                    let src = ((dst as u128 * span + intervals / 2) / intervals) as usize;
                    times[dst] = times[src];
                    filepositions[dst] = filepositions[src];
                }
            }
            times.truncate(keep);
            filepositions.truncate(keep);
        }
        self
    }

    fn with_fixed_padding(mut self, padding_bytes: usize) -> Result<Self, FixedSizeMetadataError> {
        let mut creator = self
            .data
            .metadatacreator
            .take()
            .unwrap_or_else(|| METADATA_CREATOR.to_string());
        if creator.len().saturating_add(padding_bytes) <= u16::MAX as usize {
            creator.extend(std::iter::repeat_n(' ', padding_bytes));
            self.data.metadatacreator = Some(creator);
            return Ok(self);
        }

        if padding_bytes < FIXED_PADDING_OVERHEAD {
            return Err(FixedSizeMetadataError::CannotPad {
                target: padding_bytes,
                actual: 0,
            });
        }

        self.data.metadatacreator = Some(creator);
        self.data.custom_properties.insert(
            FIXED_PADDING_KEY.to_string(),
            Amf0Value::LongString(Cow::Owned(
                " ".repeat(padding_bytes - FIXED_PADDING_OVERHEAD),
            )),
        );
        Ok(self)
    }

    /// Builds the AMF0 byte payload, ready for writing to a file.
    ///
    /// # Arguments
    ///
    /// * `original_payload_size` - The size of the original script data payload.
    ///   This is used to calculate the size difference and adjust keyframe file positions.
    /// * `low_latency_mode` - Whether to use low-latency mode for metadata modification.
    ///   This will reduce the latency of script data modification, but it will also increase the size of the output file.
    ///
    /// # Returns
    ///
    /// A tuple containing the new byte payload and the size difference.
    pub fn build_bytes(
        self,
        original_payload_size: u32,
        low_latency_mode: bool,
    ) -> Result<(Vec<u8>, i64), Amf0WriteError> {
        self.build_bytes_inner(original_payload_size, low_latency_mode, None)
    }

    fn build_bytes_inner(
        mut self,
        original_payload_size: u32,
        low_latency_mode: bool,
        file_position_offset: Option<i64>,
    ) -> Result<(Vec<u8>, i64), Amf0WriteError> {
        // arbitrary buffer size
        let estimated_size = original_payload_size as usize + 128;
        let mut buf = Vec::with_capacity(estimated_size);

        // start the main object
        Amf0Encoder::encode_string(&mut buf, "onMetaData")?;
        buf.write_u8(Amf0Marker::Object as u8)?;

        // encode all properties *except* keyframes
        for &key in NATURAL_METADATA_KEY_ORDER {
            if key == "keyframes" {
                continue;
            }
            if let Some(value) = self.get_amf_value_for_key(key) {
                Amf0Encoder::write_property_key(&mut buf, key)?;
                Amf0Encoder::encode(&mut buf, &value)?;
            }
        }

        for (key, value) in &self.data.custom_properties {
            Amf0Encoder::write_property_key(&mut buf, key)?;
            Amf0Encoder::encode(&mut buf, value)?;
        }

        // calculate the size difference
        let metadata_size_without_keyframes = buf.len() + 3; // +3 for object_eof

        let file_positions_size = self
            .data
            .keyframes
            .as_ref()
            .map(|k| match k {
                KeyframeData::Final { filepositions, .. } => filepositions.len(),
                _ => 0,
            })
            .unwrap_or(0);

        let times_size = self
            .data
            .keyframes
            .as_ref()
            .map(|k| match k {
                KeyframeData::Final { times, .. } => times.len(),
                _ => 0,
            })
            .unwrap_or(0);

        let spacer_size = self.data.spacer_size.unwrap_or(0);

        debug!(
            "file_positions_size={}, times_size={}, spacer_size={}",
            file_positions_size, times_size, spacer_size
        );

        // if we are on low-latency mode and the spacer size is greater than the file positions and times size,
        // we can use the original payload size, and pad the remaining space with 0s
        // requirement: ScriptFiller operator must be used in the pipeline
        let keyframes_size = if low_latency_mode
            && spacer_size > 0
            && file_positions_size + times_size <= spacer_size
            && (original_payload_size as usize) >= metadata_size_without_keyframes
        {
            original_payload_size as usize - metadata_size_without_keyframes
        } else {
            self.data
                .keyframes
                .as_ref()
                .map(Self::compute_keyframes_section_size)
                .unwrap_or(0)
        };

        debug!("keyframes_size={}", keyframes_size);

        let final_size = metadata_size_without_keyframes + keyframes_size;
        let size_diff = final_size as i64 - original_payload_size as i64;

        debug!(
            "Size calculation: metadata_without_keyframes={}, keyframes_size={}, final_size={}, original_payload_size={}, size_diff={}",
            metadata_size_without_keyframes,
            keyframes_size,
            final_size,
            original_payload_size,
            size_diff
        );

        // encode the keyframes object with the correct offsets
        if let Some(keyframes) = self.data.keyframes.take() {
            self.write_keyframes_section(
                &mut buf,
                keyframes,
                file_position_offset.unwrap_or(size_diff),
                low_latency_mode,
            )?;
        }

        // finalize the main object
        Amf0Encoder::object_eof(&mut buf)?;

        let actual_size_diff = buf.len() as i64 - original_payload_size as i64;
        Ok((buf, actual_size_diff))
    }

    /// Returns the AMF0 value for a given key.
    /// If the key is not found, a default value is returned.
    /// Returns `None` if the key is not known.
    fn get_amf_value_for_key(&mut self, key: &str) -> Option<Amf0Value<'static>> {
        match key {
            "duration" => self
                .data
                .duration
                .map(Amf0Value::Number)
                .or(Some(Amf0Value::Number(0.0))),
            "width" => self
                .data
                .width
                .map(Amf0Value::Number)
                .or(Some(Amf0Value::Number(0.0))),
            "height" => self
                .data
                .height
                .map(Amf0Value::Number)
                .or(Some(Amf0Value::Number(0.0))),
            "framerate" => self
                .data
                .framerate
                .map(Amf0Value::Number)
                .or(Some(Amf0Value::Number(0.0))),
            "videocodecid" => self
                .data
                .videocodecid
                .map(|codec| Amf0Value::Number(codec.as_u32() as f64))
                .or(Some(Amf0Value::Number(0.0))),
            "videodatarate" => self
                .data
                .videodatarate
                .map(Amf0Value::Number)
                .or(Some(Amf0Value::Number(0.0))),
            "audiocodecid" => self
                .data
                .audiocodecid
                .map(|codec| Amf0Value::Number(codec.as_u32() as f64))
                .or(Some(Amf0Value::Number(0.0))),
            "audiodatarate" => self
                .data
                .audiodatarate
                .map(Amf0Value::Number)
                .or(Some(Amf0Value::Number(0.0))),
            "audiosamplerate" => self
                .data
                .audiosamplerate
                .map(Amf0Value::Number)
                .or(Some(Amf0Value::Number(0.0))),
            "audiosamplesize" => self
                .data
                .audiosamplesize
                .map(Amf0Value::Number)
                .or(Some(Amf0Value::Number(0.0))),
            "stereo" => self
                .data
                .stereo
                .map(Amf0Value::Boolean)
                .or(Some(Amf0Value::Boolean(false))),
            "filesize" => self
                .data
                .filesize
                .map(|v| Amf0Value::Number(v as f64))
                .or(Some(Amf0Value::Number(0.0))),
            "datasize" => self
                .data
                .datasize
                .map(|v| Amf0Value::Number(v as f64))
                .or(Some(Amf0Value::Number(0.0))),
            "videosize" => self
                .data
                .videosize
                .map(|v| Amf0Value::Number(v as f64))
                .or(Some(Amf0Value::Number(0.0))),
            "audiosize" => self
                .data
                .audiosize
                .map(|v| Amf0Value::Number(v as f64))
                .or(Some(Amf0Value::Number(0.0))),
            "lasttimestamp" => self
                .data
                .lasttimestamp
                .map(|v| Amf0Value::Number(v as f64))
                .or(Some(Amf0Value::Number(0.0))),
            "lastkeyframetimestamp" => self
                .data
                .lastkeyframetimestamp
                .map(|v| Amf0Value::Number(v as f64))
                .or(Some(Amf0Value::Number(0.0))),
            "lastkeyframelocation" => self
                .data
                .lastkeyframelocation
                .map(|v| Amf0Value::Number(v as f64))
                .or(Some(Amf0Value::Number(0.0))),
            "hasVideo" => self
                .data
                .has_video
                .map(Amf0Value::Boolean)
                .or(Some(Amf0Value::Boolean(false))),
            "hasAudio" => self
                .data
                .has_audio
                .map(Amf0Value::Boolean)
                .or(Some(Amf0Value::Boolean(false))),
            "hasMetadata" => self
                .data
                .has_metadata
                .map(Amf0Value::Boolean)
                .or(Some(Amf0Value::Boolean(false))),
            "hasKeyframes" => self
                .data
                .has_keyframes
                .map(Amf0Value::Boolean)
                .or(Some(Amf0Value::Boolean(false))),
            "canSeekToEnd" => self
                .data
                .can_seek_to_end
                .map(Amf0Value::Boolean)
                .or(Some(Amf0Value::Boolean(false))),
            "creationdate" => self
                .data
                .metadatadate
                .map(|v| {
                    Amf0Value::String(Cow::Owned(
                        v.format(&time::format_description::well_known::Rfc3339)
                            .unwrap(),
                    ))
                })
                .or(Some(Amf0Value::String(Cow::Owned(
                    time::OffsetDateTime::now_utc()
                        .format(&time::format_description::well_known::Rfc3339)
                        .unwrap(),
                )))),
            "metadatacreator" => self
                .data
                .metadatacreator
                .take()
                .map(|v| Amf0Value::String(Cow::Owned(v)))
                .or(Some(Amf0Value::String(Cow::Borrowed(METADATA_CREATOR)))),
            _ => None,
        }
    }

    /// Computes the size of the keyframes section.
    fn compute_keyframes_section_size(keyframes: &KeyframeData) -> usize {
        let mut size = 0;
        // "keyframes" property key + object marker
        size += "keyframes".len() + 2 + 1;

        match keyframes {
            KeyframeData::Final {
                times,
                filepositions: _,
            } => {
                let keyframes_length = times.len();
                // "times" property key + strict array marker + array length + (marker + f64) * count
                size += "times".len() + 2 + 1 + 4 + (keyframes_length * 9);
                // "filepositions" property key + strict array marker + array length + (marker + f64) * count
                size += "filepositions".len() + 2 + 1 + 4 + (keyframes_length * 9);
            }
            KeyframeData::Placeholder { spacer_size } => {
                // "times" property key + strict array marker + array length (0)
                size += "times".len() + 2 + 1 + 4;
                // "filepositions" property key + strict array marker + array length (0)
                size += "filepositions".len() + 2 + 1 + 4;
                if *spacer_size > 0 {
                    // "spacer" property key + strict array marker + array length + (marker + f64) * count
                    size += "spacer".len() + 2 + 1 + 4 + (*spacer_size * 9);
                }
            }
        }

        // Object EOF marker
        size += 3;
        size
    }

    /// Writes the keyframes section to the buffer.
    /// * `buf` - The buffer to write the keyframes section to.
    /// * `keyframes` - The keyframes data.
    /// * `size_diff` - The size difference between the original and modified keyframes section.
    /// * `low_latency_mode` - Whether to use low-latency mode for metadata modification.
    ///   This will reduce the latency of script data modification, but it will also increase the size of the output file.
    fn write_keyframes_section(
        self,
        buf: &mut Vec<u8>,
        keyframes: KeyframeData,
        size_diff: i64,
        low_latency_mode: bool,
    ) -> Result<(), Amf0WriteError> {
        let start_position = buf.len();
        Amf0Encoder::write_property_key(buf, "keyframes")?;
        buf.write_u8(Amf0Marker::Object as u8)?;

        match keyframes {
            KeyframeData::Final {
                times,
                filepositions,
            } => {
                // Write times array
                Amf0Encoder::write_property_key(buf, "times")?;
                buf.write_u8(Amf0Marker::StrictArray as u8)?;
                buf.write_u32::<BigEndian>(times.len() as u32)?;
                for time in &times {
                    Amf0Encoder::encode_number(buf, *time)?;
                }

                // Write filepositions array
                Amf0Encoder::write_property_key(buf, "filepositions")?;
                buf.write_u8(Amf0Marker::StrictArray as u8)?;
                buf.write_u32::<BigEndian>(filepositions.len() as u32)?;
                for pos in &filepositions {
                    let adjusted_pos = (*pos as i64 + size_diff) as f64;
                    Amf0Encoder::encode_number(buf, adjusted_pos)?;
                }

                let current_filepositions_size = filepositions.len();
                let current_times_size = times.len();

                let spacer_size = self.data.spacer_size.unwrap_or(0);
                debug!(
                    "current_filepositions_size={current_filepositions_size}, current_times_size={current_times_size}, spacer_size={spacer_size}"
                );

                if low_latency_mode
                    && spacer_size > 0
                    && current_filepositions_size + current_times_size <= spacer_size
                {
                    let remaining_spacer_size =
                        spacer_size - current_filepositions_size - current_times_size;
                    debug!("Remaining spacer size: {remaining_spacer_size}");
                    Amf0Encoder::write_property_key(buf, "spacer")?;
                    buf.write_u8(Amf0Marker::StrictArray as u8)?;
                    buf.write_u32::<BigEndian>(remaining_spacer_size as u32)?;
                    for _ in 0..remaining_spacer_size {
                        Amf0Encoder::encode_number(buf, 0.0)?;
                    }
                }
            }
            KeyframeData::Placeholder { spacer_size } => {
                // Write empty times array
                Amf0Encoder::write_property_key(buf, "times")?;
                buf.write_u8(Amf0Marker::StrictArray as u8)?;
                buf.write_u32::<BigEndian>(0)?;

                // Write empty filepositions array
                Amf0Encoder::write_property_key(buf, "filepositions")?;
                buf.write_u8(Amf0Marker::StrictArray as u8)?;
                buf.write_u32::<BigEndian>(0)?;

                if spacer_size > 0 {
                    Amf0Encoder::write_property_key(buf, "spacer")?;
                    buf.write_u8(Amf0Marker::StrictArray as u8)?;
                    buf.write_u32::<BigEndian>(spacer_size as u32)?;
                    for _ in 0..spacer_size {
                        Amf0Encoder::encode_number(buf, 0.0)?;
                    }
                }
            }
        }

        Amf0Encoder::object_eof(buf)?;
        let end_position = buf.len();
        debug!("keyframes section size: {}", end_position - start_position);
        Ok(())
    }
}

/// Setters for building metadata from scratch in tests; production code
/// starts from the source file's `onMetaData` and its stats.
#[cfg(test)]
impl OnMetaDataBuilder {
    /// Creates a new builder.
    pub fn new() -> Self {
        Self {
            data: AmfScriptData::default(),
        }
    }

    /// Sets the duration in seconds.
    pub fn with_duration(mut self, duration: f64) -> Self {
        self.data.duration = Some(duration);
        self
    }

    /// Sets the video width.
    pub fn with_width(mut self, width: f64) -> Self {
        self.data.width = Some(width);
        self
    }

    /// Sets the video height.
    pub fn with_height(mut self, height: f64) -> Self {
        self.data.height = Some(height);
        self
    }

    /// Sets the video framerate.
    pub fn with_framerate(mut self, framerate: f64) -> Self {
        self.data.framerate = Some(framerate);
        self
    }

    /// Sets the legacy or enhanced video codec identifier.
    pub fn with_video_codec(mut self, codec: impl Into<flv::video::VideoCodec>) -> Self {
        self.data.videocodecid = Some(codec.into());
        self
    }

    /// Sets the legacy or enhanced audio codec identifier.
    pub fn with_audio_codec(mut self, codec: impl Into<flv::audio::AudioCodec>) -> Self {
        self.data.audiocodecid = Some(codec.into());
        self
    }

    /// Sets a custom property.
    pub fn with_custom_property(
        mut self,
        key: impl Into<String>,
        value: Amf0Value<'static>,
    ) -> Self {
        self.data.custom_properties.insert(key.into(), value);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analyzer::VideoStats;
    use amf0::Amf0Decoder;
    use flv::audio::{AudioCodec, AudioFourCC};
    use flv::script::ScriptData;
    use flv::video::{VideoCodec, VideoCodecId, VideoFourCC};

    #[test]
    fn preserves_numeric_av1_fourcc_metadata() {
        let properties = [(
            Cow::Borrowed("videocodecid"),
            Amf0Value::Number(VideoFourCC::Av01.as_u32() as f64),
        )];
        let model = AmfScriptData::from_amf_object_ref(&properties).unwrap();

        assert_eq!(
            model.videocodecid,
            Some(VideoCodec::Enhanced(VideoFourCC::Av01))
        );

        let (bytes, _) = OnMetaDataBuilder::from_script_data(model)
            .build_bytes(0, false)
            .unwrap();
        let mut decoder = Amf0Decoder::new(&bytes);
        decoder.decode().unwrap();
        let metadata = decoder.decode().unwrap();
        let codec = metadata
            .as_object_properties()
            .unwrap()
            .iter()
            .find(|(key, _)| key == "videocodecid")
            .map(|(_, value)| value);

        assert_eq!(
            codec,
            Some(&Amf0Value::Number(VideoFourCC::Av01.as_u32() as f64))
        );
    }

    #[test]
    fn preserves_numeric_opus_fourcc_metadata() {
        let properties = [(
            Cow::Borrowed("audiocodecid"),
            Amf0Value::Number(AudioFourCC::Opus.as_u32() as f64),
        )];
        let model = AmfScriptData::from_amf_object_ref(&properties).unwrap();

        assert_eq!(
            model.audiocodecid,
            Some(AudioCodec::Enhanced(AudioFourCC::Opus))
        );

        let (bytes, _) = OnMetaDataBuilder::from_script_data(model)
            .build_bytes(0, false)
            .unwrap();
        let mut decoder = Amf0Decoder::new(&bytes);
        decoder.decode().unwrap();
        let metadata = decoder.decode().unwrap();
        let codec = metadata
            .as_object_properties()
            .unwrap()
            .iter()
            .find(|(key, _)| key == "audiocodecid")
            .map(|(_, value)| value);

        assert_eq!(
            codec,
            Some(&Amf0Value::Number(AudioFourCC::Opus.as_u32() as f64))
        );
    }

    #[test]
    fn with_stats_keeps_source_video_codec_when_analyzer_recorded_none() {
        let model = AmfScriptData {
            videocodecid: Some(VideoCodec::Legacy(VideoCodecId::SorensonH263)),
            ..AmfScriptData::default()
        };
        // VideoStats::default() leaves video_codec as None, matching a stream
        // whose codec never emits sequence headers.
        let stats = FlvStats {
            video_stats: Some(VideoStats::default()),
            ..FlvStats::default()
        };

        let (bytes, _) = OnMetaDataBuilder::from_script_data(model)
            .with_stats(&stats)
            .build_bytes(0, false)
            .unwrap();
        let mut decoder = Amf0Decoder::new(&bytes);
        decoder.decode().unwrap();
        let metadata = decoder.decode().unwrap();
        let codec = metadata
            .as_object_properties()
            .unwrap()
            .iter()
            .find(|(key, _)| key == "videocodecid")
            .map(|(_, value)| value);

        assert_eq!(codec, Some(&Amf0Value::Number(2.0)));
    }

    #[test]
    fn test_on_meta_data_builder_final_keyframes() {
        let builder = OnMetaDataBuilder::new()
            .with_duration(10.0)
            .with_width(1920.0)
            .with_height(1080.0)
            .with_final_keyframes(vec![0.0, 1.0, 2.0], vec![100, 200, 300]);

        let (bytes, size_diff) = builder.build_bytes(0, false).unwrap();

        assert_eq!(size_diff, bytes.len() as i64);

        let mut decoder = Amf0Decoder::new(&bytes);
        let name = decoder.decode().unwrap();
        let data = decoder.decode().unwrap();

        assert_eq!(name, Amf0Value::String(Cow::Borrowed("onMetaData")));
        if let Amf0Value::Object(props) = data {
            // The number of properties should be the number of keys in NATURAL_METADATA_KEY_ORDER
            // minus "metadatadate" (which is not implemented).
            let expected_len = NATURAL_METADATA_KEY_ORDER
                .iter()
                .filter(|&&key| key != "metadatadate")
                .count();
            assert_eq!(props.len(), expected_len);

            // Check that the first 3 properties are in order
            assert_eq!(props[0].0, "duration");
            assert_eq!(props[0].1, Amf0Value::Number(10.0));
            assert_eq!(props[1].0, "width");
            assert_eq!(props[1].1, Amf0Value::Number(1920.0));
            assert_eq!(props[2].0, "height");
            assert_eq!(props[2].1, Amf0Value::Number(1080.0));

            // Find the keyframes property
            let keyframes_prop = props.iter().find(|(k, _)| k == "keyframes").unwrap();
            assert_eq!(keyframes_prop.0, "keyframes");
            if let Amf0Value::Object(keyframes) = &keyframes_prop.1 {
                assert_eq!(keyframes.len(), 2);
                assert_eq!(keyframes[0].0, "times");
                if let Amf0Value::StrictArray(times) = &keyframes[0].1 {
                    assert_eq!(times.len(), 3);
                    assert_eq!(times[0], Amf0Value::Number(0.0));
                    assert_eq!(times[1], Amf0Value::Number(1.0));
                    assert_eq!(times[2], Amf0Value::Number(2.0));
                } else {
                    panic!("Expected strict array for times");
                }

                assert_eq!(keyframes[1].0, "filepositions");
                if let Amf0Value::StrictArray(filepositions) = &keyframes[1].1 {
                    assert_eq!(filepositions.len(), 3);
                    assert_eq!(
                        filepositions[0],
                        Amf0Value::Number(100.0 + size_diff as f64)
                    );
                    assert_eq!(
                        filepositions[1],
                        Amf0Value::Number(200.0 + size_diff as f64)
                    );
                    assert_eq!(
                        filepositions[2],
                        Amf0Value::Number(300.0 + size_diff as f64)
                    );
                } else {
                    panic!("Expected strict array for filepositions");
                }
            } else {
                panic!("Expected object for keyframes");
            }
        } else {
            panic!("Expected object for metadata");
        }
    }

    #[test]
    fn test_on_meta_data_builder_filepositions_offset() {
        let original_payload_size = 100;
        let keyframes_pos = vec![1000, 2000, 3000];

        let builder = OnMetaDataBuilder::new()
            .with_duration(10.0)
            .with_final_keyframes(vec![0.0, 1.0, 2.0], keyframes_pos.clone());

        let (bytes, size_diff) = builder.build_bytes(original_payload_size, false).unwrap();

        assert_eq!(size_diff, bytes.len() as i64 - original_payload_size as i64);

        let mut decoder = Amf0Decoder::new(&bytes);
        let _name = decoder.decode().unwrap();
        let data = decoder.decode().unwrap();

        if let Amf0Value::Object(props) = data {
            let keyframes_prop = props.iter().find(|(k, _)| k == "keyframes").unwrap();
            if let Amf0Value::Object(keyframes) = &keyframes_prop.1 {
                let filepositions_prop = keyframes
                    .iter()
                    .find(|(k, _)| k == "filepositions")
                    .unwrap();
                if let Amf0Value::StrictArray(filepositions) = &filepositions_prop.1 {
                    assert_eq!(filepositions.len(), 3);
                    assert_eq!(
                        filepositions[0],
                        Amf0Value::Number((keyframes_pos[0] as i64 + size_diff) as f64)
                    );
                    assert_eq!(
                        filepositions[1],
                        Amf0Value::Number((keyframes_pos[1] as i64 + size_diff) as f64)
                    );
                    assert_eq!(
                        filepositions[2],
                        Amf0Value::Number((keyframes_pos[2] as i64 + size_diff) as f64)
                    );
                } else {
                    panic!("Expected strict array for filepositions");
                }
            } else {
                panic!("Expected object for keyframes");
            }
        } else {
            panic!("Expected object for metadata");
        }
    }

    fn decode_metadata(bytes: Vec<u8>) -> AmfScriptData {
        let len = bytes.len();
        let mut cursor = std::io::Cursor::new(bytes::Bytes::from(bytes));
        let script = ScriptData::demux(&mut cursor).unwrap();
        assert_eq!(cursor.position(), len as u64);
        assert_eq!(script.name, "onMetaData");
        AmfScriptData::from_amf_object_ref(script.data[0].as_object_properties().unwrap()).unwrap()
    }

    #[test]
    fn reserved_metadata_preserves_fields_and_exact_keyframe_positions() {
        let template = AmfScriptData {
            metadatadate: Some(time::OffsetDateTime::UNIX_EPOCH),
            metadatacreator: Some("camera-\u{b5}".to_owned()),
            ..Default::default()
        };
        let (placeholder, _) = OnMetaDataBuilder::from_script_data(template)
            .with_duration(12.5)
            .with_custom_property("source", Amf0Value::String("fixture".into()))
            .with_placeholder_keyframes(6)
            .build_bytes(0, false)
            .unwrap();
        let target = placeholder.len();
        let model = decode_metadata(placeholder);
        // A full reservation must still cover the last complete pair, even
        // when an input array has unmatched entries or offsets exceed 4 GiB.
        for (time_count, position_count, indices) in [
            (0, 0, &[][..]),
            (1, 3, &[0]),
            (3, 3, &[0, 1, 2]),
            (5, 5, &[0, 2, 4]),
            (5, 2, &[0, 1]),
            (7, 6, &[0, 3, 5]),
        ] {
            let kept = indices.len();
            let times: Vec<_> = (0..time_count).map(|i| i as f64 * 1.9).collect();
            let positions: Vec<_> = (0..position_count)
                .map(|i| u64::from(u32::MAX) - 1000 + i * 500)
                .collect();
            let fixed = OnMetaDataBuilder::from_script_data(model.clone())
                .with_final_keyframes(times.clone(), positions.clone())
                .build_fixed_size(target)
                .unwrap();
            assert_eq!(fixed.bytes.len(), target);
            assert_eq!(fixed.keyframes_written, kept);
            assert_eq!(
                fixed.truncated,
                time_count.min(position_count as usize) > kept
            );
            let parsed = decode_metadata(fixed.bytes);
            let Some(KeyframeData::Final {
                times: actual_times,
                filepositions,
            }) = parsed.keyframes
            else {
                panic!("missing keyframe index");
            };
            assert_eq!(
                actual_times,
                indices.iter().map(|&i| times[i]).collect::<Vec<_>>()
            );
            assert_eq!(
                filepositions,
                indices.iter().map(|&i| positions[i]).collect::<Vec<_>>()
            );
            assert_eq!(parsed.spacer_size, Some(6 - kept * 2));
            assert_eq!(parsed.duration, Some(12.5));
            assert_eq!(parsed.metadatacreator.as_deref(), Some("camera-\u{b5}"));
            assert_eq!(parsed.metadatadate, Some(time::OffsetDateTime::UNIX_EPOCH));
            assert_eq!(
                parsed
                    .custom_properties
                    .get("source")
                    .and_then(Amf0Value::as_str),
                Some("fixture")
            );
        }
    }

    #[test]
    fn reserved_metadata_falls_back_for_padding_and_unfittable_targets() {
        let model = AmfScriptData {
            metadatadate: Some(time::OffsetDateTime::UNIX_EPOCH),
            ..Default::default()
        };
        let (placeholder, _) = OnMetaDataBuilder::from_script_data(model)
            .with_placeholder_keyframes(6)
            .build_bytes(0, false)
            .unwrap();
        let size = placeholder.len();
        let model = decode_metadata(placeholder);
        let builder = OnMetaDataBuilder::from_script_data(model)
            .with_final_keyframes(vec![0.0, 1.0], vec![100, 200]);
        let padded = builder.clone().build_fixed_size(size + 17).unwrap();
        assert_eq!(padded.bytes.len(), size + 17);
        let parsed = decode_metadata(padded.bytes);
        let Some(KeyframeData::Final {
            times,
            filepositions,
        }) = parsed.keyframes
        else {
            panic!("missing keyframe index");
        };
        assert_eq!(times, vec![0.0, 1.0]);
        assert_eq!(filepositions, vec![100, 200]);
        assert!(
            matches!(builder.build_fixed_size(size - 1), Err(FixedSizeMetadataError::TooLarge { target, minimum }) if target == size - 1 && minimum == size)
        );
    }

    #[test]
    fn index_without_spacer_keeps_endpoints_when_the_payload_allows() {
        let model = AmfScriptData {
            metadatadate: Some(time::OffsetDateTime::UNIX_EPOCH),
            ..Default::default()
        };
        let builder = OnMetaDataBuilder::from_script_data(model);
        let (empty, _) = builder
            .clone()
            .with_final_keyframes(vec![], vec![])
            .build_bytes(0, false)
            .unwrap();
        for (times, positions) in [
            (vec![], vec![]),
            (vec![0.0], vec![100]),
            (vec![0.0, 9.5], vec![100, 800]),
            (vec![0.0, 2.0, 3.5, 9.5], vec![100, 350, 400, 800]),
        ] {
            // Each pair occupies two AMF0 numbers including their markers.
            let target = empty.len() + 18 * times.len();
            let fixed = builder
                .clone()
                .with_final_keyframes(
                    vec![0.0, 1.0, 2.0, 3.5, 8.0, 9.5],
                    vec![100, 200, 350, 400, 700, 800],
                )
                .build_fixed_size(target)
                .unwrap();
            assert_eq!(fixed.bytes.len(), target);
            assert_eq!(fixed.keyframes_written, times.len());
            assert!(fixed.truncated);
            let Some(KeyframeData::Final {
                times: actual,
                filepositions,
            }) = decode_metadata(fixed.bytes).keyframes
            else {
                panic!("missing keyframe index");
            };
            assert_eq!(actual, times);
            assert_eq!(filepositions, positions);
        }
    }

    #[test]
    fn fixed_size_metadata_pads_payload_without_keyframe_spacer() {
        let builder = OnMetaDataBuilder::new().with_duration(12.0);
        let (unpadded, _) = builder.clone().build_bytes(0, false).unwrap();

        let fixed = builder.build_fixed_size(unpadded.len() + 17).unwrap();

        assert_eq!(fixed.bytes.len(), unpadded.len() + 17);
        let mut decoder = Amf0Decoder::new(&fixed.bytes);
        assert!(decoder.decode().is_ok());
        assert!(decoder.decode().is_ok());
    }

    #[test]
    fn fixed_size_metadata_rejects_payload_above_flv_limit() {
        let error = OnMetaDataBuilder::new()
            .build_fixed_size(MAX_FLV_TAG_PAYLOAD_SIZE + 1)
            .unwrap_err();

        assert!(matches!(error, FixedSizeMetadataError::TargetTooLarge(_)));
    }
}
