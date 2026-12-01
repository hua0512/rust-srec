-- Direct one-shot FLV / HLS (M3U8) download tasks.
--
-- Unlike monitored streamers, direct stream URLs (live CDN links or VOD
-- playlists/files) are downloaded once on demand without continuous polling.
-- Completed rows keep their output paths so users can play, save, or delete
-- the resulting files from the UI and API.

CREATE TABLE direct_downloads (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    url TEXT NOT NULL,
    -- User-requested format: 'auto', 'flv', or 'hls'.
    requested_format TEXT NOT NULL DEFAULT 'auto'
        CHECK (requested_format IN ('auto', 'flv', 'hls')),
    -- Concrete format resolved before download starts: 'flv' or 'hls'.
    detected_format TEXT
        CHECK (detected_format IS NULL OR detected_format IN ('flv', 'hls')),
    -- NULL = unknown, 0 = VOD, 1 = live stream.
    is_live INTEGER CHECK (is_live IS NULL OR is_live IN (0, 1)),
    status TEXT NOT NULL DEFAULT 'PENDING'
        CHECK (status IN ('PENDING', 'DOWNLOADING', 'COMPLETED', 'FAILED', 'CANCELLED')),
    -- Optional JSON object of custom HTTP request headers (e.g. Referer, User-Agent, Cookie).
    headers_json TEXT,
    -- Outbound proxy routing: 'inherit' uses the global proxy route.
    proxy_route TEXT NOT NULL DEFAULT 'inherit'
        CHECK (proxy_route IN ('inherit', 'direct', 'system', 'proxy')),
    -- Saved proxy ID when proxy_route = 'proxy' (not FK-restricted so deleting a
    -- proxy does not fail because of historical download rows).
    proxy_id TEXT,
    -- Optional configured engine ID (e.g. 'default-mesio', 'default-ffmpeg').
    engine_id TEXT,
    -- Resolved engine type that executed the task ('mesio' or 'ffmpeg').
    engine_type TEXT,
    output_dir TEXT NOT NULL,
    -- Sanitized output filename template / stem passed to the engine.
    output_filename TEXT NOT NULL,
    -- Optional container extension override (used by FFmpeg; e.g. 'mp4', 'flv', 'ts').
    output_format TEXT,
    max_segment_duration_secs INTEGER NOT NULL DEFAULT 0 CHECK (max_segment_duration_secs >= 0),
    max_segment_size_bytes INTEGER NOT NULL DEFAULT 0 CHECK (max_segment_size_bytes >= 0),
    -- Optional saved pipeline preset ID to run on completed output files.
    pipeline_preset_id TEXT,
    -- DAG execution ID created when post-processing was enqueued.
    pipeline_dag_id TEXT,
    -- JSON array of finalized output file paths on disk.
    output_paths_json TEXT NOT NULL DEFAULT '[]',
    bytes_downloaded INTEGER NOT NULL DEFAULT 0 CHECK (bytes_downloaded >= 0),
    duration_secs REAL NOT NULL DEFAULT 0.0 CHECK (duration_secs >= 0.0),
    segments_completed INTEGER NOT NULL DEFAULT 0 CHECK (segments_completed >= 0),
    error_message TEXT,
    created_at INTEGER NOT NULL,
    started_at INTEGER,
    completed_at INTEGER,
    updated_at INTEGER NOT NULL
);

CREATE INDEX idx_direct_downloads_status_created
    ON direct_downloads(status, created_at DESC);
CREATE INDEX idx_direct_downloads_created_at
    ON direct_downloads(created_at DESC);
