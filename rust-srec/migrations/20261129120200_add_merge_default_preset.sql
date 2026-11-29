-- Add a built-in video merge step for session-complete pipeline workflows.
INSERT OR IGNORE INTO job_presets (
    id,
    name,
    description,
    category,
    processor,
    config,
    created_at,
    updated_at
) VALUES (
    'preset-default-merge',
    'merge',
    'Concatenate multiple same-codec recording parts into a single video without re-encoding.',
    'remux',
    'merge',
    '{"faststart":true,"overwrite":true,"remove_input_on_success":false,"passthrough_non_video":true,"extra_args":[]}',
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
);
