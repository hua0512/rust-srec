# Release Notes

## `unreleased`

## Recording and recovery

- Reduced CPU time spent reading local FLV files during repairs with the Mesio CLI.
- Reduced the memory used by HLS and DASH recordings when disk writes fall behind. Large segments are still written in full.
- Prevented FLV recordings from accumulating unbounded memory when disk writes stall or when a malformed stream sends long runs of video with no frames a player can seek to.
- Fixed FLV recordings that opened with sound but no picture after a file split or a stream configuration change. Files can exceed the target size or duration while the recorder waits for a frame that can start a new file.
- Fixed gaps in high-bitrate HLS and DASH recordings when individual segments were too large to download or decrypt. The default limit is now 128 MiB per segment. Large DASH video segments now wait for matching audio to arrive.
- Fixed missed file splits when HLS recordings receive video dimensions late and duplicate splits after a codec switch. H.264 and H.265 transport streams also take less CPU time to analyse.
- Fixed seeking near the end of long FLV recordings when the reserved index space fills up.

## Workflows and file processing

- The Docker image now includes [rship v0.1.3](https://github.com/hua0512/rship/releases/tag/v0.1.3). When moving a recording, rship checks again that the source file has not changed before deleting it.
