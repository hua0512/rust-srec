//! Finds out whether the MPEG-TS that FFmpeg writes for a segment has video.

use std::io;

use bytes::BytesMut;
use futures::stream;
use futures::{StreamExt, TryStreamExt};

use super::process::ConvertedStream;

const PACKET_SIZE: usize = 188;
const SYNC_BYTE: u8 = 0x47;

/// The ID of the packets with the first stream FFmpeg maps, the video.
pub(super) const VIDEO_PID: u16 = 0x100;

/// Hold back the start of `stream` until video arrives in it. `None` when it
/// ends without any.
///
/// At most the audio of one segment comes before that.
pub(super) async fn with_video(mut stream: ConvertedStream) -> io::Result<Option<ConvertedStream>> {
    let mut start = BytesMut::new();
    let mut checked = 0;
    while let Some(chunk) = stream.try_next().await? {
        start.extend_from_slice(&chunk);
        let (packets, incomplete) = start[checked..].as_chunks::<PACKET_SIZE>();
        let incomplete = incomplete.len();
        if packets.iter().any(is_video) {
            let start = stream::iter([Ok(start.freeze())]);
            return Ok(Some(start.chain(stream).boxed()));
        }
        checked = start.len() - incomplete;
    }
    Ok(None)
}

fn is_video(packet: &[u8; PACKET_SIZE]) -> bool {
    matches!(packet, [SYNC_BYTE, high, low, ..]
        if u16::from_be_bytes([high & 0x1F, *low]) == VIDEO_PID)
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;

    use super::*;

    fn packets(ids: &[u16]) -> Vec<u8> {
        ids.iter()
            .flat_map(|id| {
                let [high, low] = id.to_be_bytes();
                // The payload start flag is set in the same byte.
                let mut packet = [0xFF; PACKET_SIZE];
                packet[..3].copy_from_slice(&[SYNC_BYTE, high | 0x40, low]);
                packet
            })
            .collect()
    }

    fn chunks(data: &[u8], size: usize) -> ConvertedStream {
        let chunks: Vec<_> = data
            .chunks(size)
            .map(|chunk| Ok(Bytes::copy_from_slice(chunk)))
            .collect();
        stream::iter(chunks).boxed()
    }

    #[tokio::test]
    async fn video_is_found_across_chunks_and_nothing_gets_lost() {
        let segment = packets(&[0, 0x1000, 0x101, 0x101, VIDEO_PID, 0x101]);
        for size in [100, 188, 500, 4096] {
            let stream = with_video(chunks(&segment, size)).await.unwrap().unwrap();
            let output: Vec<Bytes> = stream.try_collect().await.unwrap();
            assert_eq!(output.concat(), segment, "in chunks of {size}");
        }

        let sound_only = packets(&[0, 0x1000, 0x101, 0x101]);
        assert!(
            with_video(chunks(&sound_only, 100))
                .await
                .unwrap()
                .is_none()
        );
    }
}
