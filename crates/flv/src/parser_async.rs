use crate::data::FlvData;
use crate::error::FlvError;
use crate::framing;
use crate::header::{FlvHeader, MAX_DATA_OFFSET};
use crate::tag::FlvTag;
use byteorder::{BigEndian, ReadBytesExt};
use bytes::{Buf, BytesMut};
use futures::{Stream, StreamExt};
use std::{
    io::Cursor,
    pin::Pin,
    task::{Context, Poll},
};
use tokio::io::AsyncRead;
use tokio_util::codec::{Decoder, FramedRead};
use tracing::{debug, error, trace, warn};

// 8 KiB buffer size for reading
const BUFFER_SIZE: usize = 8 * 1024;
const FLV_HEADER_SIZE: usize = 9;
const PREV_TAG_SIZE_FIELD_SIZE: usize = framing::PREV_TAG_SIZE_FIELD_SIZE;
const TAG_HEADER_SIZE: usize = framing::TAG_HEADER_SIZE;
// Need at least a tag header and the *next* prev tag size
const MIN_REQUIRED_AFTER_RESYNC: usize = TAG_HEADER_SIZE + PREV_TAG_SIZE_FIELD_SIZE;

/// An FLV format decoder that implements Tokio's Decoder trait
#[derive(Default)]
pub struct FlvDecoder {
    header_parsed: bool,

    // Tracks if we are expecting the 4-byte PreviousTagSize field before the next tag header.
    // True initially (after header) and after successfully reading a PreviousTagSize.
    // False after successfully parsing a tag (meaning the *next* item should be PreviousTagSize).
    expecting_tag_header: bool,
    // Stores the size of the last successfully parsed tag, useful for potential validation
    last_tag_size: u32,
    // Tracks the current byte position in the stream
    position: u64,
    // Set after a resync lost framing. The byte scan cannot tell a real tag
    // start from a payload byte, and trusting a false candidate's garbage
    // DataSize would swallow up to 16 MiB of real tags into one bogus tag, so
    // the next candidate is only accepted once its trailing PreviousTagSize
    // confirms it.
    resyncing: bool,
    // Set when headerless mid-stream join detection skipped the FLV header and
    // has not yet confirmed a plausible FLV tag + matching PreviousTagSize.
    // Reaching EOF while unconfirmed means the stream was never valid FLV.
    mid_stream_unconfirmed: bool,
}

impl FlvDecoder {
    /// Get the current byte position in the stream
    pub fn position(&self) -> u64 {
        self.position
    }

    // Helper function to attempt resynchronization by finding the next potential tag start
    // Returns true if resync advanced the buffer, false otherwise.
    fn try_resync(&mut self, src: &mut BytesMut) -> bool {
        self.resyncing = true;
        if let Some(pos) = src.iter().position(|&b| framing::is_tag_start(b)) {
            // Discard bytes before the potential tag start
            src.advance(pos);
            self.position += pos as u64;
            debug!(
                "Resync: Found potential tag start after skipping {} bytes. Remaining buffer: {}",
                pos,
                src.len()
            );
            // After skipping, we are positioned at a potential tag type byte.
            // We implicitly skipped whatever was before it, including any PreviousTagSize field.
            // We now expect a tag header directly.
            self.expecting_tag_header = true;
            // We lost context, so reset last tag size knowledge
            self.last_tag_size = 0;
            true
        } else {
            // No potential tag start found in the current buffer, discard it all.
            let discarded_len = src.len();
            src.clear();
            self.position += discarded_len as u64;
            // Request more data by reserving a minimal amount
            src.reserve(BUFFER_SIZE);
            warn!(
                "Resync: No potential tag start found. Discarded {} bytes.",
                discarded_len
            );
            // Still expecting a tag header when new data arrives
            self.expecting_tag_header = true;
            // We lost context
            self.last_tag_size = 0;
            false
        }
    }
}

impl FlvDecoder {
    /// Skip the rejected candidate's first byte and scan on from there, so
    /// real tags inside its claimed data are found again.
    fn reject_resync_candidate(&mut self, src: &mut BytesMut) -> Option<FlvData> {
        trace!(position = self.position, "Resync candidate rejected");
        src.advance(1);
        self.position += 1;
        self.try_resync(src);
        None
    }
}

impl Decoder for FlvDecoder {
    type Item = FlvData;
    // Use our custom FlvError type instead of std::io::Error
    type Error = FlvError;

    fn decode(&mut self, src: &mut BytesMut) -> Result<Option<Self::Item>, Self::Error> {
        trace!(
            "Decode called with {} bytes in buffer. State: header_parsed={}, expecting_tag_header={}",
            src.len(),
            self.header_parsed,
            self.expecting_tag_header
        );

        // --- 1. Parse Header (if needed) ---
        if !self.header_parsed {
            // Check if we have at least 1 byte to determine content type
            if src.is_empty() {
                trace!("Awaiting data to determine content type");
                src.reserve(1);
                return Ok(None);
            }

            // Peek at the first byte to determine if this is a header or a tag
            let first_byte = src[0];

            // Check if stream starts with a valid FLV tag start byte instead of an FLV header.
            // Require reserved high bits to be 0 (`framing::is_tag_start`) so ASCII text
            // responses ('H', 'I', 'R', etc.) are rejected as invalid headers, and enter
            // `resyncing` so any candidate (e.g. '2' = 0x32 or '\t' = 0x09) must pass
            // StreamID == 0 and trailing PreviousTagSize confirmation before emitting tags.
            if framing::is_tag_start(first_byte) {
                debug!(
                    "Detected candidate mid-stream join: first byte 0x{:02X} is tag type {}. Entering resync confirmation.",
                    first_byte,
                    first_byte & 0x1F
                );
                self.header_parsed = true;
                self.expecting_tag_header = true;
                self.last_tag_size = 0;
                self.resyncing = true;
                self.mid_stream_unconfirmed = true;
            } else {
                // Expect a standard FLV header
                if src.len() < FLV_HEADER_SIZE {
                    trace!("Awaiting FLV header ({} bytes needed)", FLV_HEADER_SIZE);
                    src.reserve(FLV_HEADER_SIZE - src.len());
                    return Ok(None);
                }

                // Peek at the 9-byte fixed header to learn DataOffset.
                let mut header_peek = Cursor::new(&src[..FLV_HEADER_SIZE]);

                let signature = header_peek
                    .read_u24::<BigEndian>()
                    .map_err(|_| FlvError::InvalidHeader)?;
                if signature != 0x464C56 {
                    return Err(FlvError::InvalidHeader);
                }

                let version = header_peek.read_u8().map_err(|_| FlvError::InvalidHeader)?;
                let flags = header_peek.read_u8().map_err(|_| FlvError::InvalidHeader)?;
                let data_offset = header_peek
                    .read_u32::<BigEndian>()
                    .map_err(|_| FlvError::InvalidHeader)?
                    as usize;

                if version != 0x01 {
                    return Err(FlvError::InvalidHeader);
                }

                if (flags & 0b1111_1010) != 0 {
                    return Err(FlvError::InvalidHeader);
                }

                if !(FLV_HEADER_SIZE..=MAX_DATA_OFFSET as usize).contains(&data_offset) {
                    return Err(FlvError::InvalidHeader);
                }

                // Need header bytes + extended header bytes + PrevTagSize0.
                let expected_size = data_offset + PREV_TAG_SIZE_FIELD_SIZE;
                if src.len() < expected_size {
                    trace!("Awaiting full FLV header ({} bytes needed)", expected_size);
                    src.reserve(expected_size - src.len());
                    return Ok(None);
                }

                let header_bytes = src.split_to(data_offset);
                self.position += header_bytes.len() as u64;

                let mut cursor = Cursor::new(&header_bytes[..]);

                match FlvHeader::parse(&mut cursor) {
                    Ok(header) => {
                        debug!("Successfully parsed FLV header: {:?}", header);
                        // Skip PrevTagSize field (4 bytes) after header
                        src.advance(PREV_TAG_SIZE_FIELD_SIZE);
                        self.position += PREV_TAG_SIZE_FIELD_SIZE as u64;
                        self.header_parsed = true;
                        self.expecting_tag_header = true; // After header, expect first tag
                        self.last_tag_size = 0; // Header is preceded by 0 size
                        return Ok(Some(FlvData::Header(header)));
                    }
                    Err(e) => {
                        error!(
                            "Failed to parse FLV header: {:?}. First bytes: {:02X?}",
                            e,
                            &header_bytes[..header_bytes.len().min(16)]
                        );
                        // Header is fundamental, failure here is critical.
                        return Err(FlvError::InvalidHeader);
                    }
                }
            }
        }

        // --- Loop to handle multiple tags/skips within the available buffer ---

        trace!(
            "Decode loop iteration. Buffer size: {}. State: expecting_tag_header={}",
            src.len(),
            self.expecting_tag_header
        );

        // --- 2. Handle Previous Tag Size (if needed) ---
        if !self.expecting_tag_header {
            if src.len() < PREV_TAG_SIZE_FIELD_SIZE {
                trace!(
                    "Awaiting PreviousTagSize field ({} bytes needed)",
                    PREV_TAG_SIZE_FIELD_SIZE
                );
                src.reserve(PREV_TAG_SIZE_FIELD_SIZE - src.len());
                return Ok(None); // Need more data for the prev tag size
            }

            // Read and potentially validate PreviousTagSize
            // We create a slice without consuming yet, in case validation fails later
            let prev_tag_size_bytes = &src[..PREV_TAG_SIZE_FIELD_SIZE];
            let prev_tag_size = u32::from_be_bytes([
                prev_tag_size_bytes[0],
                prev_tag_size_bytes[1],
                prev_tag_size_bytes[2],
                prev_tag_size_bytes[3],
            ]);

            // Optional validation: Check if it matches the size of the *last* parsed tag.
            // FLV muxers *should* set this correctly. Discrepancies indicate potential issues.
            if self.last_tag_size > 0 && prev_tag_size != self.last_tag_size {
                warn!(
                    "PreviousTagSize mismatch: Expected {}, found {}. Stream might be corrupted.",
                    self.last_tag_size, prev_tag_size
                );
                // Decide whether to bail out or try to continue. Let's try to continue for now.
                // If we wanted strict checking, we could return Err here or trigger resync.
                // Investigation shows the some streams have this mismatch (script tags with incorrect size).
            } else {
                trace!("Read PreviousTagSize: {}", prev_tag_size);
            }

            // Consume the PreviousTagSize field
            src.advance(PREV_TAG_SIZE_FIELD_SIZE);
            self.position += PREV_TAG_SIZE_FIELD_SIZE as u64;
            self.expecting_tag_header = true; // Now we expect the tag header
        }

        // --- 3. Parse Tag Header ---
        if src.len() < TAG_HEADER_SIZE {
            trace!("Awaiting Tag Header ({} bytes needed)", TAG_HEADER_SIZE);
            // Try to reserve enough for header and potentially a small tag + next prev size
            src.reserve(MIN_REQUIRED_AFTER_RESYNC.saturating_sub(src.len()));
            return Ok(None); // Need more data for the tag header
        }

        // Peek at the tag header without consuming yet
        let header = {
            let mut header_bytes = [0u8; framing::TAG_HEADER_SIZE];
            header_bytes.copy_from_slice(&src[..framing::TAG_HEADER_SIZE]);
            framing::parse_tag_header_bytes(header_bytes).map_err(FlvError::Io)?
        };
        let data_size = header.data_size;

        // --- 4. Validate Tag Header ---
        let tag_type = u8::from(header.tag_type);
        if tag_type != 8 && tag_type != 9 && tag_type != 18 {
            warn!(
                "Invalid tag type encountered: {}. Attempting resync.",
                src[0]
            );
            // try_resync either advances the buffer to the next candidate tag start or
            // clears it and reserves space for more data; both outcomes yield here so the
            // next decode call re-parses from the updated position.
            self.try_resync(src);
            return Ok(None);
        }

        // --- 5. Check for Full Tag Data ---
        let total_tag_size = TAG_HEADER_SIZE + data_size as usize;

        if self.resyncing {
            // Confirm the candidate before trusting its DataSize: StreamID is
            // always 0, and the PreviousTagSize after the data must match.
            let mut header_bytes = [0u8; TAG_HEADER_SIZE];
            header_bytes.copy_from_slice(&src[..TAG_HEADER_SIZE]);
            if !framing::is_plausible_tag_header(&header_bytes) {
                return Ok(self.reject_resync_candidate(src));
            }
            let confirmed_len = total_tag_size + PREV_TAG_SIZE_FIELD_SIZE;
            if src.len() < confirmed_len {
                src.reserve(confirmed_len - src.len());
                return Ok(None);
            }
            let trailing = &src[total_tag_size..confirmed_len];
            let prev_tag_size =
                u32::from_be_bytes([trailing[0], trailing[1], trailing[2], trailing[3]]);
            if prev_tag_size as usize != total_tag_size {
                return Ok(self.reject_resync_candidate(src));
            }
            debug!(position = self.position, "Resync confirmed at tag boundary");
            self.resyncing = false;
            self.mid_stream_unconfirmed = false;
        }

        if src.len() < total_tag_size {
            trace!(
                "Awaiting full tag data ({} bytes needed, have {})",
                total_tag_size,
                src.len()
            );
            src.reserve(total_tag_size - src.len());
            return Ok(None); // Need more data for the tag body
        }

        // --- 6. Construct Tag ---
        let tag_bytes = src.split_to(total_tag_size).freeze();
        self.position += total_tag_size as u64;
        let tag = FlvTag::new(
            header.timestamp_ms,
            header.stream_id,
            header.tag_type,
            header.is_filtered,
            tag_bytes.slice(TAG_HEADER_SIZE..),
        );
        trace!(
            "Successfully parsed FLV tag: Type={}, Timestamp={}, Size={}",
            tag.tag_type(),
            tag.timestamp_ms,
            data_size
        );
        self.last_tag_size = total_tag_size as u32;
        self.expecting_tag_header = false;
        Ok(Some(FlvData::Tag(tag)))
    }

    fn decode_eof(&mut self, src: &mut BytesMut) -> Result<Option<Self::Item>, Self::Error> {
        // FramedRead keeps calling decode_eof until it returns Ok(None) with an
        // empty buffer, so we must return each buffered frame one at a time —
        // returning only the first of several would drop the stream's tail tags.
        loop {
            let initial_len = src.len();
            if initial_len == 0 {
                if self.mid_stream_unconfirmed {
                    return Err(FlvError::InvalidHeader);
                }
                return Ok(None);
            }

            match self.decode(src)? {
                Some(frame) => return Ok(Some(frame)),
                None => {
                    if src.len() == initial_len {
                        // If EOF arrived before a valid FLV header or confirmed mid-stream
                        // tag boundary was ever established, reject the input as an invalid header.
                        if !self.header_parsed || self.mid_stream_unconfirmed {
                            return Err(FlvError::InvalidHeader);
                        }
                        // decode() made no progress after valid framing: the remainder is a
                        // partial tail tag that can never complete at EOF. Discard it so the
                        // next call terminates the stream.
                        warn!(
                            "{} bytes remaining in buffer at EOF, discarding final partial tag.",
                            src.len()
                        );
                        src.clear();
                        return Ok(None);
                    }
                    // decode() consumed bytes without producing a frame
                    // (resync / skipped garbage); try again on the remainder.
                }
            }
        }
    }
}

pub struct FlvDecoderStream<R> {
    framed: FramedRead<R, FlvDecoder>,
}

impl<R: AsyncRead + Unpin> FlvDecoderStream<R> {
    pub fn new(reader: R) -> Self {
        Self {
            framed: FramedRead::with_capacity(reader, FlvDecoder::default(), BUFFER_SIZE),
        }
    }

    pub fn with_capacity(reader: R, capacity: usize) -> Self {
        Self {
            framed: FramedRead::with_capacity(reader, FlvDecoder::default(), capacity),
        }
    }

    pub fn position(&self) -> u64 {
        self.framed.decoder().position()
    }
}

impl<R: AsyncRead + Unpin> Stream for FlvDecoderStream<R> {
    type Item = Result<FlvData, FlvError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.framed.poll_next_unpin(cx)
    }
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::tag::FlvTagType;
    use bytes::BytesMut;
    use std::io::Cursor;

    // Helper to initialize tracing for tests
    fn init_tracing() {
        let _ = tracing_subscriber::fmt::try_init();
    }

    #[test]
    fn oversized_header_is_rejected_before_reserving_extension_bytes() {
        for data_offset in [MAX_DATA_OFFSET + 1, u32::MAX] {
            let mut buffer = BytesMut::from(&b"FLV\x01\x05"[..]);
            buffer.extend_from_slice(&data_offset.to_be_bytes());
            let capacity = buffer.capacity();
            assert!(FlvHeader::parse(&mut Cursor::new(&buffer[..])).is_err());
            assert!(matches!(
                FlvDecoder::default().decode(&mut buffer),
                Err(FlvError::InvalidHeader)
            ));
            assert_eq!(buffer.capacity(), capacity);
        }
    }

    #[test]
    fn extended_headers_up_to_the_limit_are_consumed_exactly() {
        for data_offset in [9_u32, 13, 65_536] {
            let mut buffer = BytesMut::from(&b"FLV\x01\x05"[..]);
            buffer.extend_from_slice(&data_offset.to_be_bytes());
            buffer.resize(data_offset as usize, 0);
            buffer.extend_from_slice(&[0; 4]); // PreviousTagSize0
            let expected = FlvHeader {
                data_offset,
                ..FlvHeader::new(true, true)
            };
            assert_eq!(
                FlvHeader::parse(&mut Cursor::new(&buffer[..])).unwrap(),
                expected
            );
            let mut decoder = FlvDecoder::default();
            assert_eq!(
                decoder.decode(&mut buffer).unwrap(),
                Some(FlvData::Header(expected))
            );
            assert!(buffer.is_empty());
            assert_eq!(decoder.position(), u64::from(data_offset) + 4);
        }
    }

    #[test]
    fn test_decode_eof_returns_all_buffered_tags() {
        init_tracing();
        let mut decoder = FlvDecoder::default();

        // FLV header + first PreviousTagSize, consumed by a normal decode call.
        let mut buffer = BytesMut::from(
            &[
                0x46, 0x4C, 0x56, 0x01, 0x05, 0x00, 0x00, 0x00, 0x09, // header
                0x00, 0x00, 0x00, 0x00, // PreviousTagSize0
            ][..],
        );
        assert!(matches!(
            decoder.decode(&mut buffer).unwrap(),
            Some(FlvData::Header(_))
        ));
        assert!(buffer.is_empty());

        // Two complete 2-byte video tags separated by a PreviousTagSize field.
        let tag = |ts: u8| {
            [
                0x09, // video
                0x00, 0x00, 0x02, // data size 2
                0x00, 0x00, ts, 0x00, // timestamp
                0x00, 0x00, 0x00, // stream id
                0x17, 0x01, // payload
            ]
        };
        buffer.extend_from_slice(&tag(1));
        buffer.extend_from_slice(&[0x00, 0x00, 0x00, 0x0D]); // PreviousTagSize = 11 + 2
        buffer.extend_from_slice(&tag(2));

        // FramedRead calls decode_eof repeatedly; every buffered tag must be
        // yielded across calls, not just the first.
        match decoder.decode_eof(&mut buffer).unwrap() {
            Some(FlvData::Tag(t)) => assert_eq!(t.timestamp_ms, 1),
            other => panic!("expected first tag, got {other:?}"),
        }
        match decoder.decode_eof(&mut buffer).unwrap() {
            Some(FlvData::Tag(t)) => assert_eq!(t.timestamp_ms, 2),
            other => panic!("expected second tag, got {other:?}"),
        }
        assert!(decoder.decode_eof(&mut buffer).unwrap().is_none());
        assert!(buffer.is_empty());
    }

    #[test]
    fn test_decode_eof_discards_partial_tag() {
        init_tracing();
        let mut decoder = FlvDecoder::default();
        let mut buffer = BytesMut::from(
            &[
                0x46, 0x4C, 0x56, 0x01, 0x05, 0x00, 0x00, 0x00, 0x09, // header
                0x00, 0x00, 0x00, 0x00, // PreviousTagSize0
            ][..],
        );
        assert!(matches!(
            decoder.decode(&mut buffer).unwrap(),
            Some(FlvData::Header(_))
        ));

        // A tag header claiming 100 bytes of data with only 2 present.
        buffer.extend_from_slice(&[
            0x09, 0x00, 0x00, 0x64, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x17, 0x01,
        ]);
        assert!(decoder.decode_eof(&mut buffer).unwrap().is_none());
        assert!(buffer.is_empty());
    }

    #[tokio::test]
    async fn test_flv_decoder_stream() {
        use std::time::Duration;

        use bytes::Bytes;
        use futures::{TryStreamExt, stream};
        use tokio_util::io::StreamReader;

        // Complete FLV containing two PCM stereo packets, with all back-pointers.
        let data = [
            b'F', b'L', b'V', 1, 4, 0, 0, 0, 9, 0, 0, 0, 0, 8, 0, 0, 5, 0, 0, 0, 0, 0, 0, 0, 0x3f,
            1, 0, 2, 0, 0, 0, 0, 16, 8, 0, 0, 5, 0, 1, 1, 0, 0, 0, 0, 0x3f, 3, 0, 4, 0, 0, 0, 0,
            16,
        ];
        let expected = vec![
            FlvData::Header(FlvHeader::new(true, false)),
            FlvData::Tag(FlvTag::new(
                0,
                0,
                FlvTagType::Audio,
                false,
                Bytes::from_static(b"\x3f\x01\0\x02\0"),
            )),
            FlvData::Tag(FlvTag::new(
                257,
                0,
                FlvTagType::Audio,
                false,
                Bytes::from_static(b"\x3f\x03\0\x04\0"),
            )),
        ];
        for chunk_size in [1, 7, data.len()] {
            let chunks = stream::iter(
                data.chunks(chunk_size)
                    .map(|chunk| Ok::<_, std::io::Error>(Bytes::copy_from_slice(chunk))),
            );
            let decoded = tokio::time::timeout(
                Duration::from_secs(2),
                FlvDecoderStream::new(StreamReader::new(chunks)).try_collect::<Vec<_>>(),
            )
            .await
            .unwrap()
            .unwrap();
            assert_eq!(decoded, expected, "chunk size {chunk_size}");
        }
    }

    /// A tag with `data_len` bytes of `fill`, followed by its PreviousTagSize.
    fn tag_with_trailer(tag_type: u8, timestamp: u8, fill: u8, data_len: usize) -> Vec<u8> {
        let size = (data_len as u32).to_be_bytes();
        let mut bytes = vec![
            tag_type, size[1], size[2], size[3], 0, 0, timestamp, 0, 0, 0, 0,
        ];
        bytes.extend(std::iter::repeat_n(fill, data_len));
        bytes.extend_from_slice(&((11 + data_len) as u32).to_be_bytes());
        bytes
    }

    /// Decode everything, as FramedRead does at EOF, returning the tags.
    fn decode_all_tags(decoder: &mut FlvDecoder, buffer: &mut BytesMut) -> Vec<FlvTag> {
        let mut tags = Vec::new();
        while let Some(item) = decoder.decode_eof(buffer).unwrap() {
            if let FlvData::Tag(tag) = item {
                tags.push(tag);
            }
        }
        tags
    }

    #[test]
    fn resync_rejects_a_false_tag_start_instead_of_swallowing_real_tags() {
        init_tracing();
        let mut decoder = FlvDecoder {
            header_parsed: true,
            expecting_tag_header: true,
            ..Default::default()
        };

        // Corruption forces a resync. The first candidate after it is a byte
        // that merely looks like an audio tag, with StreamID 0 and a DataSize
        // (0x001000) spanning the real tags that follow.
        let mut buffer = BytesMut::from(&[0x07_u8][..]);
        buffer.extend_from_slice(&[
            0x08, 0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ]);
        buffer.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);
        buffer.extend(tag_with_trailer(9, 10, 0x17, 5));
        buffer.extend(tag_with_trailer(8, 20, 0xAF, 3));
        // Pad past the false candidate's claimed end so its bogus trailer can
        // be checked; the padding holds no tag start.
        buffer.extend(std::iter::repeat_n(0xFF, 4200));
        buffer.extend(tag_with_trailer(9, 30, 0x27, 4));

        let tags = decode_all_tags(&mut decoder, &mut buffer);

        let timestamps: Vec<u32> = tags.iter().map(|tag| tag.timestamp_ms).collect();
        assert_eq!(timestamps, [10, 20, 30]);
        assert_eq!(tags[0].data().len(), 5);
    }

    #[test]
    fn resync_skips_candidates_with_reserved_bits_or_nonzero_stream_id() {
        init_tracing();
        let mut decoder = FlvDecoder {
            header_parsed: true,
            expecting_tag_header: true,
            ..Default::default()
        };

        // 'I' (0x49) has tag type 9 in its low bits but a reserved bit set, as
        // in a text error body.
        let mut buffer = BytesMut::from(&b"\x07Invalid"[..]);
        // A video-type byte whose StreamID bytes are nonzero.
        buffer.extend_from_slice(&[
            0x09, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x01, 0x02, 0x03,
        ]);
        buffer.extend(tag_with_trailer(9, 40, 0x17, 5));

        let tags = decode_all_tags(&mut decoder, &mut buffer);

        let timestamps: Vec<u32> = tags.iter().map(|tag| tag.timestamp_ms).collect();
        assert_eq!(timestamps, [40]);
    }

    #[tokio::test]
    async fn rejects_plain_text_and_http_responses_as_invalid_header() {
        let non_flv_payloads: &[&[u8]] = &[
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n",
            b"Internal Server Error",
            b"Region blocked",
            b"200 OK",
            b"\t<html><body>error</body></html>",
            b"ERR",
        ];

        for &payload in non_flv_payloads {
            let mut stream = FlvDecoderStream::new(Cursor::new(payload));
            let first = stream.next().await;
            assert!(
                matches!(first, Some(Err(FlvError::InvalidHeader))),
                "payload {:?} should fail with InvalidHeader, got {first:?}",
                String::from_utf8_lossy(payload)
            );
            assert!(stream.next().await.is_none());
        }
    }

    #[tokio::test]
    async fn accepts_confirmed_mid_stream_flv_join() {
        let mut join_bytes = Vec::new();
        join_bytes.extend(tag_with_trailer(9, 100, 0x17, 4));
        join_bytes.extend(tag_with_trailer(8, 120, 0xAF, 3));

        let mut stream = FlvDecoderStream::new(Cursor::new(join_bytes));
        match stream.next().await {
            Some(Ok(FlvData::Tag(tag))) => {
                assert_eq!(tag.tag_type(), FlvTagType::Video);
                assert_eq!(tag.timestamp_ms, 100);
                assert_eq!(tag.data().len(), 4);
            }
            other => panic!("expected confirmed video tag, got {other:?}"),
        }
        match stream.next().await {
            Some(Ok(FlvData::Tag(tag))) => {
                assert_eq!(tag.tag_type(), FlvTagType::Audio);
                assert_eq!(tag.timestamp_ms, 120);
                assert_eq!(tag.data().len(), 3);
            }
            other => panic!("expected audio tag, got {other:?}"),
        }
        assert!(stream.next().await.is_none());
    }
}
