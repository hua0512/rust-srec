# Release Notes

## `unreleased`

## Recording and recovery

- Fixed gaps in high-bitrate HLS and DASH recordings when individual segments were too large to download or decrypt. The default limit is now 128 MiB per segment. Large DASH video segments now wait for matching audio to arrive.
