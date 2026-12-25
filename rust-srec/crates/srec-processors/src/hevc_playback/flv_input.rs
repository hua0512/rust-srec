//! Feeds a live FLV stream to FFmpeg.

use bytes::{BufMut, Bytes, BytesMut};
use flv::data::FlvData;
use flv::encode::{encode_header_bytes, encode_prev_tag_size_bytes, encode_tag_header_bytes};
use flv::error::FlvError;
use flv::header::FlvHeader;
use flv::parser_async::FlvDecoderStream;
use flv::tag::FlvTag;
use flv::video::{VideoCodec, VideoCodecId};
use futures::{Stream, StreamExt, TryStreamExt};
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio_util::io::StreamReader;
use tracing::debug;

const READ_CAPACITY: usize = 64 * 1024;

/// Write `upstream` to `stdin` until either ends, and close `stdin`.
///
/// Fails only for the input. When FFmpeg stops reading, its own output says
/// why.
pub(super) async fn feed<S, E>(
    upstream: S,
    mut stdin: impl AsyncWrite + Unpin,
) -> Result<(), FlvError>
where
    S: Stream<Item = Result<Bytes, E>> + Send,
    E: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    let reader = StreamReader::new(Box::pin(upstream.map_err(std::io::Error::other)));
    let mut items = FlvDecoderStream::with_capacity(reader, READ_CAPACITY);
    let mut header_sent = false;
    while let Some(item) = items.next().await {
        let mut bytes = BytesMut::new();
        match item? {
            FlvData::Header(header) if !header_sent => {
                bytes.put_slice(&encode_header_bytes(&header)?);
                header_sent = true;
            }
            FlvData::Tag(tag) => {
                // The decoder accepts a stream that starts between tags.
                if !header_sent {
                    bytes.put_slice(&encode_header_bytes(&FlvHeader::new(true, true))?);
                    header_sent = true;
                }
                put_tag(&mut bytes, &tag)?;
            }
            _ => continue,
        }
        if let Err(error) = stdin.write_all(&bytes).await {
            debug!(%error, "FFmpeg stopped reading the live stream");
            return Ok(());
        }
    }
    Ok(())
}

/// Append `tag` with its `PreviousTagSize`, writing HEVC under codec ID 12 as
/// enhanced FLV: FFmpeg reads the former only since 8.0, the latter since 6.1.
fn put_tag(bytes: &mut BytesMut, tag: &FlvTag) -> std::io::Result<()> {
    let enhanced = enhanced_hevc_header(tag);
    let (video_header, body): (&[u8], &[u8]) = match &enhanced {
        Some((header, consumed)) => (header, &tag.data()[*consumed..]),
        None => (&[], tag.data()),
    };
    let size = (video_header.len() + body.len()) as u32;
    let header = encode_tag_header_bytes(
        tag.tag_type(),
        tag.is_filtered(),
        size,
        tag.timestamp_ms,
        tag.stream_id,
    )?;
    let total = header.len() as u32 + size;
    bytes.reserve(total as usize + 4);
    bytes.put_slice(&header);
    bytes.put_slice(video_header);
    bytes.put_slice(body);
    bytes.put_slice(&encode_prev_tag_size_bytes(total));
    Ok(())
}

/// The enhanced video header that replaces the first bytes of a legacy HEVC
/// tag, and how many bytes it replaces. `None` for every other tag.
fn enhanced_hevc_header(tag: &FlvTag) -> Option<(Vec<u8>, usize)> {
    if tag.is_filtered()
        || tag.get_video_codec() != Some(VideoCodec::Legacy(VideoCodecId::LegacyHevc))
    {
        return None;
    }
    // Frame type and codec ID, packet type, 24-bit composition time.
    let [first, packet_type, time @ ..] = *tag.data().first_chunk::<5>()?;
    let frame_type = first >> 4;
    // Packets are a decoder configuration, coded frames or an end of sequence,
    // numbered alike in both forms. Frame type 5 marks a seek command.
    if packet_type > 2 || !(1..=4).contains(&frame_type) {
        return None;
    }
    let mut header = vec![0x80 | (frame_type << 4) | packet_type];
    header.extend_from_slice(b"hvc1");
    if packet_type == 1 {
        header.extend_from_slice(&time);
    }
    Some((header, 5))
}

#[cfg(test)]
mod tests {
    use flv::tag::FlvTagType;

    use super::*;

    fn rewritten(tag_type: FlvTagType, data: &'static [u8]) -> Vec<u8> {
        let mut bytes = BytesMut::new();
        let tag = FlvTag::new(0x0102_0304, 0, tag_type, false, Bytes::from_static(data));
        put_tag(&mut bytes, &tag).unwrap();
        let (header, rest) = bytes.split_at(11);
        let (body, trailer) = rest.split_at(rest.len() - 4);
        assert_eq!(header[1..4], (body.len() as u32).to_be_bytes()[1..]);
        assert_eq!(header[4..8], [0x02, 0x03, 0x04, 0x01], "timestamp");
        assert_eq!(trailer, (11 + body.len() as u32).to_be_bytes());
        body.to_vec()
    }

    #[test]
    fn legacy_hevc_tags_become_enhanced_ones_and_others_stay() {
        let video = FlvTagType::Video;
        assert_eq!(
            rewritten(video, &[0x1C, 0, 0, 0, 0, 1, 2]),
            [&[0x90][..], b"hvc1", &[1, 2]].concat(),
            "decoder configuration"
        );
        assert_eq!(
            rewritten(video, &[0x1C, 1, 0, 0, 40, 3, 4]),
            [&[0x91][..], b"hvc1", &[0, 0, 40, 3, 4]].concat(),
            "keyframe with its composition time"
        );
        assert_eq!(
            rewritten(video, &[0x2C, 1, 0xFF, 0xFF, 0xF0, 5]),
            [&[0xA1][..], b"hvc1", &[0xFF, 0xFF, 0xF0, 5]].concat(),
            "inter frame with a negative composition time"
        );

        for (tag_type, unchanged) in [
            (video, &[0x17, 1, 0, 0, 40, 3, 4][..]),
            (video, &[0x91, b'h', b'v', b'c', b'1', 0, 0, 40, 3]),
            (video, &[0x1C, 1]),
            (FlvTagType::Audio, &[0xAF, 1, 9, 9, 9, 9]),
        ] {
            assert_eq!(rewritten(tag_type, unchanged), unchanged);
        }
    }
}
