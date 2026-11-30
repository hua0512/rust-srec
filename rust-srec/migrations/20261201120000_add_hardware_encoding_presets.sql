-- Add built-in hardware-accelerated encoding presets for Intel QSV, Linux VA-API,
-- Apple VideoToolbox, and AMD AMF alongside the existing NVIDIA NVENC presets.

-- Intel Quick Sync Video (QSV)
INSERT OR IGNORE INTO job_presets (id, name, description, category, processor, config, created_at, updated_at) VALUES (
    'preset-qsv-h264-fast',
    'qsv_h264_fast',
    'Fast GPU-accelerated H.264 encoding using Intel Quick Sync Video (preset: fast, ICQ 23).',
    'compression',
    'remux',
    '{"video_codec":"h264_qsv","audio_codec":"aac","audio_bitrate":"128k","preset":"fast","crf":23,"hwaccel":"qsv","format":"mp4","faststart":true,"overwrite":true}',
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
);

INSERT OR IGNORE INTO job_presets (id, name, description, category, processor, config, created_at, updated_at) VALUES (
    'preset-qsv-hevc-hq',
    'qsv_hevc_hq',
    'High quality GPU-accelerated HEVC/H.265 encoding using Intel Quick Sync Video (preset: slow, ICQ 22).',
    'compression',
    'remux',
    '{"video_codec":"hevc_qsv","audio_codec":"aac","audio_bitrate":"192k","preset":"slow","crf":22,"hwaccel":"qsv","format":"mp4","faststart":true,"overwrite":true}',
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
);

-- Linux VA-API (Intel / AMD)
INSERT OR IGNORE INTO job_presets (id, name, description, category, processor, config, created_at, updated_at) VALUES (
    'preset-vaapi-h264',
    'vaapi_h264',
    'GPU-accelerated H.264 encoding using Linux VA-API (QP 23). Works on Intel and AMD GPUs.',
    'compression',
    'remux',
    '{"video_codec":"h264_vaapi","audio_codec":"aac","audio_bitrate":"128k","crf":23,"hwaccel":"vaapi","format":"mp4","faststart":true,"overwrite":true}',
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
);

INSERT OR IGNORE INTO job_presets (id, name, description, category, processor, config, created_at, updated_at) VALUES (
    'preset-vaapi-hevc',
    'vaapi_hevc',
    'GPU-accelerated HEVC/H.265 encoding using Linux VA-API (QP 24). Works on Intel and AMD GPUs.',
    'compression',
    'remux',
    '{"video_codec":"hevc_vaapi","audio_codec":"aac","audio_bitrate":"192k","crf":24,"hwaccel":"vaapi","format":"mp4","faststart":true,"overwrite":true}',
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
);

-- Apple VideoToolbox (macOS)
INSERT OR IGNORE INTO job_presets (id, name, description, category, processor, config, created_at, updated_at) VALUES (
    'preset-vt-h264',
    'videotoolbox_h264',
    'Hardware-accelerated H.264 encoding using Apple VideoToolbox (quality 65). On Intel Macs, set a target video bitrate instead.',
    'compression',
    'remux',
    '{"video_codec":"h264_videotoolbox","audio_codec":"aac","audio_bitrate":"128k","crf":65,"hwaccel":"videotoolbox","format":"mp4","faststart":true,"overwrite":true}',
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
);

INSERT OR IGNORE INTO job_presets (id, name, description, category, processor, config, created_at, updated_at) VALUES (
    'preset-vt-hevc',
    'videotoolbox_hevc',
    'Hardware-accelerated HEVC/H.265 encoding using Apple VideoToolbox (quality 65). On Intel Macs, set a target video bitrate instead.',
    'compression',
    'remux',
    '{"video_codec":"hevc_videotoolbox","audio_codec":"aac","audio_bitrate":"192k","crf":65,"hwaccel":"videotoolbox","format":"mp4","faststart":true,"overwrite":true}',
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
);

-- AMD AMF (Windows)
INSERT OR IGNORE INTO job_presets (id, name, description, category, processor, config, created_at, updated_at) VALUES (
    'preset-amf-h264',
    'amf_h264',
    'GPU-accelerated H.264 encoding using AMD AMF (balanced, QP 23).',
    'compression',
    'remux',
    '{"video_codec":"h264_amf","audio_codec":"aac","audio_bitrate":"128k","preset":"balanced","crf":23,"hwaccel":"d3d11va","format":"mp4","faststart":true,"overwrite":true}',
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
);

INSERT OR IGNORE INTO job_presets (id, name, description, category, processor, config, created_at, updated_at) VALUES (
    'preset-amf-hevc',
    'amf_hevc',
    'GPU-accelerated HEVC/H.265 encoding using AMD AMF (quality, QP 24).',
    'compression',
    'remux',
    '{"video_codec":"hevc_amf","audio_codec":"aac","audio_bitrate":"192k","preset":"quality","crf":24,"hwaccel":"d3d11va","format":"mp4","faststart":true,"overwrite":true}',
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
);
