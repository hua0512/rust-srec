//! Media the fake platform serves, made by ffmpeg (see
//! `tests/fixtures/media/README.md`). The default mesio engine repairs FLV as
//! it records, so recordings need real media rather than placeholder bytes.

use bytes::{BufMut, Bytes, BytesMut};

/// Two seconds of 32x32, 1 fps H.264 with AAC audio, every video frame a
/// keyframe.
const TINY_FLV: &[u8] = include_bytes!("../../fixtures/media/tiny.flv");
/// [`TINY_FLV`] at 64x64, so its video sequence header differs.
const TINY_64_FLV: &[u8] = include_bytes!("../../fixtures/media/tiny64.flv");

/// FLV file header (9 bytes) plus the first PreviousTagSize (4 bytes).
const FLV_PREAMBLE_LEN: usize = 13;
const TAG_HEADER_LEN: usize = 11;
const PREVIOUS_TAG_SIZE_LEN: usize = 4;
const AUDIO_TAG: u8 = 8;
const VIDEO_TAG: u8 = 9;
const SCRIPT_TAG: u8 = 18;
/// Duration of one AAC frame in the fixture (1024 samples at 16 kHz), the gap
/// left between the last tag of one repetition and the first of the next.
const FRAME_GAP_MS: u32 = 64;

struct Tag {
    timestamp_ms: u32,
    /// The whole tag: header, body and the PreviousTagSize after it.
    bytes: Bytes,
}

/// An endless FLV stream made by repeating a fixture's media tags, each
/// repetition shifted by the fixture's length so timestamps keep rising.
///
/// Each [`Self::stream`] starts with the file header, the script tag and the
/// codec sequence headers, as a new connection does; every repetition, from
/// any method, continues the timestamps where the previous one stopped.
pub struct FlvLoop {
    preamble: Bytes,
    /// The script tag and the codec sequence headers.
    header_tags: Vec<Tag>,
    media: Vec<Tag>,
    period_ms: u32,
    /// Timestamp offset of the next repetition.
    offset_ms: u32,
}

impl FlvLoop {
    pub fn tiny() -> Self {
        Self::parse(TINY_FLV)
    }

    /// [`Self::tiny`] at another resolution.
    pub fn tiny_64() -> Self {
        Self::parse(TINY_64_FLV)
    }

    fn parse(file: &[u8]) -> Self {
        assert_eq!(&file[..3], b"FLV", "not an FLV file");
        let mut header_tags = Vec::new();
        let mut media = Vec::new();
        let mut offset = FLV_PREAMBLE_LEN;
        while offset < file.len() {
            let tag_header = &file[offset..offset + TAG_HEADER_LEN];
            let kind = tag_header[0] & 0x1f;
            let size = u32::from_be_bytes([0, tag_header[1], tag_header[2], tag_header[3]]);
            let timestamp_ms =
                u32::from_be_bytes([tag_header[7], tag_header[4], tag_header[5], tag_header[6]]);
            let end = offset + TAG_HEADER_LEN + size as usize + PREVIOUS_TAG_SIZE_LEN;
            let tag = Tag {
                timestamp_ms,
                bytes: Bytes::copy_from_slice(&file[offset..end]),
            };
            // Byte 1 of an AVC or AAC body is its packet type: 0 is the
            // sequence header, 2 (AVC only) the end of the sequence.
            match (kind, tag.bytes[TAG_HEADER_LEN + 1]) {
                (SCRIPT_TAG, _) | (VIDEO_TAG | AUDIO_TAG, 0) => header_tags.push(tag),
                (VIDEO_TAG, 2) => {}
                (VIDEO_TAG | AUDIO_TAG, _) => media.push(tag),
                (other, _) => panic!("unexpected FLV tag type {other}"),
            }
            offset = end;
        }
        let last = media.iter().map(|tag| tag.timestamp_ms).max().unwrap_or(0);
        Self {
            preamble: Bytes::copy_from_slice(&file[..FLV_PREAMBLE_LEN]),
            header_tags,
            media,
            period_ms: last + FRAME_GAP_MS,
            offset_ms: 0,
        }
    }

    /// The next repetition of the media tags, to continue a connection that
    /// [`Self::stream`] started.
    pub fn next_loop(&mut self) -> Bytes {
        let mut out = BytesMut::new();
        put_shifted(&mut out, &self.media, self.offset_ms);
        self.offset_ms += self.period_ms;
        out.freeze()
    }

    /// The header followed by the next `loops` repetitions.
    pub fn stream(&mut self, loops: u32) -> Bytes {
        let mut out = BytesMut::from(&self.preamble[..]);
        put_shifted(&mut out, &self.header_tags, 0);
        for _ in 0..loops {
            out.extend_from_slice(&self.next_loop());
        }
        out.freeze()
    }

    /// `loops` repetitions without the audio before `audio_from_ms`. The file
    /// header announces no audio, as when a streamer turns it on later.
    pub fn stream_with_late_audio(&mut self, loops: u32, audio_from_ms: u32) -> Bytes {
        const AUDIO_FLAG: u8 = 0b100;
        let (audio_headers, headers): (Vec<Tag>, Vec<Tag>) = std::mem::take(&mut self.header_tags)
            .into_iter()
            .partition(|tag| tag.bytes[0] & 0x1f == AUDIO_TAG);
        let mut out = BytesMut::from(&self.preamble[..]);
        out[4] &= !AUDIO_FLAG;
        put_shifted(&mut out, &headers, 0);
        let mut audio_headers = Some(audio_headers);
        for _ in 0..loops {
            if self.offset_ms >= audio_from_ms {
                if let Some(audio_headers) = audio_headers.take() {
                    put_shifted(&mut out, &audio_headers, self.offset_ms);
                }
                out.extend_from_slice(&self.next_loop());
            } else {
                let video = self
                    .media
                    .iter()
                    .filter(|tag| tag.bytes[0] & 0x1f == VIDEO_TAG);
                put_shifted(&mut out, video, self.offset_ms);
                self.offset_ms += self.period_ms;
            }
        }
        out.freeze()
    }

    /// The script tag alone, as repeated `at_ms` into a recording.
    pub fn script_tag(&self, at_ms: u32) -> Bytes {
        let mut out = BytesMut::new();
        let script = self
            .header_tags
            .iter()
            .filter(|tag| tag.bytes[0] & 0x1f == SCRIPT_TAG);
        put_shifted(&mut out, script, at_ms);
        out.freeze()
    }

    /// Continue the open connection with `next`'s script tag and sequence
    /// headers, then `loops` repetitions of its media, as a source does when
    /// it switches quality mid-stream. Later repetitions repeat `next`.
    pub fn switch_to(&mut self, next: Self, loops: u32) -> Bytes {
        *self = Self {
            offset_ms: self.offset_ms,
            ..next
        };
        let mut out = BytesMut::new();
        put_shifted(&mut out, &self.header_tags, self.offset_ms);
        for _ in 0..loops {
            out.extend_from_slice(&self.next_loop());
        }
        out.freeze()
    }
}

/// Append `tags` with `offset_ms` added to their timestamps.
fn put_shifted<'a>(out: &mut BytesMut, tags: impl IntoIterator<Item = &'a Tag>, offset_ms: u32) {
    for tag in tags {
        let timestamp = (tag.timestamp_ms + offset_ms).to_be_bytes();
        out.put_slice(&tag.bytes[..4]);
        // FLV stores 24 timestamp bits, then the upper 8 bits.
        out.put_slice(&[timestamp[1], timestamp[2], timestamp[3], timestamp[0]]);
        out.put_slice(&tag.bytes[8..]);
    }
}
