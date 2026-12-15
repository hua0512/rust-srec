# TS regression fixtures

FFmpeg generated these black frames using libx264 and libx265. Each stream has
codec parameter sets, separate PAT/PMT and video PIDs, valid PSI CRCs and a
random-access indicator. The tests read the fixtures without running FFmpeg.

Run both commands for 640x352 and 1280x720, changing the size and filename together.

```sh
ffmpeg -f lavfi -i color=c=black:size=640x352:rate=25 -frames:v 1 -c:v libx264 -preset ultrafast -g 1 -f mpegts avc-640x352.ts
ffmpeg -f lavfi -i color=c=black:size=640x352:rate=25 -frames:v 1 -c:v libx265 -preset ultrafast -x265-params pools=2:log-level=error:info=0 -g 1 -f mpegts hevc-640x352.ts
```

Verify each file with `ffprobe -v error -f mpegts -count_frames -show_streams hevc-640x352.ts`.
Each fixture contains one H.264 or H.265 frame at the dimensions in its filename.
The HLS splitter tests also use these fixtures.
