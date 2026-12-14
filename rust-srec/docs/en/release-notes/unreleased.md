# Release Notes

## `unreleased`

## Recording and recovery

- Prevented FLV recordings from accumulating unbounded memory when disk writes stall or when a malformed stream sends long runs of video with no frames a player can seek to.
