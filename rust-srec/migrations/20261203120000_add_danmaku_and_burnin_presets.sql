-- Add built-in danmaku style presets (danmaku_factory) and hardware-accelerated
-- ASS subtitle burn-in presets (ass_burnin) for NVENC, QSV, VA-API, VideoToolbox, and AMF.

-- ============================================
-- DANMAKU STYLE PRESETS (danmaku_factory)
-- ============================================

-- Bilibili Web Style: bold outlined danmaku with repeat deduplication and 75% screen area
INSERT OR IGNORE INTO job_presets (id, name, description, category, processor, config, created_at, updated_at) VALUES (
    'preset-danmu-bilibili-web',
    'danmu_bilibili_web',
    'Bold outlined danmaku matching Bilibili''s web player (SimHei 38px, 80% opacity, 75% screen, no overlap, deduplicate repeats).',
    'danmu',
    'danmaku_factory',
    '{"font_name":"SimHei","font_size":38,"bold":true,"opacity":204,"outline":1.0,"shadow":0.0,"display_area":0.75,"density":-1,"block_modes":["REPEAT"],"overwrite":true,"verify_output_exists":true,"prefer_manifest":true,"passthrough_inputs":true,"delete_source_xml_on_success":false}',
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
);

-- Half-Screen Subtitle Safe: top 50% display area + block bottom fixed danmaku
INSERT OR IGNORE INTO job_presets (id, name, description, category, processor, config, created_at, updated_at) VALUES (
    'preset-danmu-half-screen',
    'danmu_half_screen',
    'Keep danmaku in the top 50% of the screen and block bottom subtitles so lower-third captions stay clear.',
    'danmu',
    'danmaku_factory',
    '{"font_size":36,"bold":true,"opacity":190,"outline":1.2,"shadow":0.5,"display_area":0.5,"density":-1,"block_modes":["REPEAT","BOTTOM"],"show_msgbox":false,"overwrite":true,"verify_output_exists":true,"prefer_manifest":true,"passthrough_inputs":true,"delete_source_xml_on_success":false}',
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
);

-- Live Stream Full Archive: full-screen danmaku + SuperChat, gift, and membership cards
INSERT OR IGNORE INTO job_presets (id, name, description, category, processor, config, created_at, updated_at) VALUES (
    'preset-danmu-live-archive',
    'danmu_live_archive',
    'Full-screen danmaku with SuperChat, gift, and membership cards rendered in the message box.',
    'danmu',
    'danmaku_factory',
    '{"font_size":36,"bold":false,"opacity":180,"outline":0.8,"shadow":0.8,"display_area":1.0,"density":-1,"show_msgbox":true,"save_blocked":true,"overwrite":true,"verify_output_exists":true,"prefer_manifest":true,"passthrough_inputs":true,"delete_source_xml_on_success":false}',
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
);

-- ============================================
-- GPU-ACCELERATED SUBTITLE BURN-IN PRESETS (ass_burnin)
-- ============================================

-- NVIDIA NVENC H.264
INSERT OR IGNORE INTO job_presets (id, name, description, category, processor, config, created_at, updated_at) VALUES (
    'preset-burnin-nvenc-h264',
    'ass_burnin_nvenc_h264',
    'GPU-accelerated ASS subtitle burn-in using NVIDIA NVENC H.264 (preset: p4, CQ 23).',
    'subtitle',
    'ass_burnin',
    '{"match_strategy":"manifest","require_ass":true,"passthrough_inputs":true,"exclude_ass_from_passthrough":true,"output_extension":"mp4","video_codec":"h264_nvenc","audio_codec":"copy","crf":23,"preset":"p4","hwaccel":"cuda","overwrite":true,"delete_source_videos_on_success":false,"delete_source_ass_on_success":false}',
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
);

-- Intel Quick Sync Video (QSV) H.264
INSERT OR IGNORE INTO job_presets (id, name, description, category, processor, config, created_at, updated_at) VALUES (
    'preset-burnin-qsv-h264',
    'ass_burnin_qsv_h264',
    'GPU-accelerated ASS subtitle burn-in using Intel Quick Sync Video H.264 (preset: fast, ICQ 23).',
    'subtitle',
    'ass_burnin',
    '{"match_strategy":"manifest","require_ass":true,"passthrough_inputs":true,"exclude_ass_from_passthrough":true,"output_extension":"mp4","video_codec":"h264_qsv","audio_codec":"copy","crf":23,"preset":"fast","hwaccel":"qsv","overwrite":true,"delete_source_videos_on_success":false,"delete_source_ass_on_success":false}',
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
);

-- Linux VA-API H.264 (Intel / AMD)
INSERT OR IGNORE INTO job_presets (id, name, description, category, processor, config, created_at, updated_at) VALUES (
    'preset-burnin-vaapi-h264',
    'ass_burnin_vaapi_h264',
    'GPU-accelerated ASS subtitle burn-in using Linux VA-API H.264 (QP 23). Works on Intel and AMD GPUs.',
    'subtitle',
    'ass_burnin',
    '{"match_strategy":"manifest","require_ass":true,"passthrough_inputs":true,"exclude_ass_from_passthrough":true,"output_extension":"mp4","video_codec":"h264_vaapi","audio_codec":"copy","crf":23,"hwaccel":"vaapi","overwrite":true,"delete_source_videos_on_success":false,"delete_source_ass_on_success":false}',
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
);

-- Apple VideoToolbox H.264 (macOS)
INSERT OR IGNORE INTO job_presets (id, name, description, category, processor, config, created_at, updated_at) VALUES (
    'preset-burnin-vt-h264',
    'ass_burnin_vt_h264',
    'Hardware-accelerated ASS subtitle burn-in using Apple VideoToolbox H.264 (quality 65). On Intel Macs, set a target video bitrate instead.',
    'subtitle',
    'ass_burnin',
    '{"match_strategy":"manifest","require_ass":true,"passthrough_inputs":true,"exclude_ass_from_passthrough":true,"output_extension":"mp4","video_codec":"h264_videotoolbox","audio_codec":"copy","crf":65,"hwaccel":"videotoolbox","overwrite":true,"delete_source_videos_on_success":false,"delete_source_ass_on_success":false}',
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
);

-- AMD AMF H.264 (Windows)
INSERT OR IGNORE INTO job_presets (id, name, description, category, processor, config, created_at, updated_at) VALUES (
    'preset-burnin-amf-h264',
    'ass_burnin_amf_h264',
    'GPU-accelerated ASS subtitle burn-in using AMD AMF H.264 (balanced, QP 23).',
    'subtitle',
    'ass_burnin',
    '{"match_strategy":"manifest","require_ass":true,"passthrough_inputs":true,"exclude_ass_from_passthrough":true,"output_extension":"mp4","video_codec":"h264_amf","audio_codec":"copy","crf":23,"preset":"balanced","hwaccel":"d3d11va","overwrite":true,"delete_source_videos_on_success":false,"delete_source_ass_on_success":false}',
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
);
