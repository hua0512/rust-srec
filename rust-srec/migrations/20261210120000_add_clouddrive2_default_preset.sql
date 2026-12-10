-- Add a built-in CloudDrive2 upload step for pipeline workflows.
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
    'preset-default-upload-clouddrive2',
    'clouddrive2_upload',
    'Upload files to a drive mounted in CloudDrive2. Connect CloudDrive2 and set the destination before use.',
    'upload',
    'clouddrive2',
    '{"destination_root":"/115/Recordings/{streamer}/%Y-%m","time_anchor":"job_created","max_retries":3,"remove_source_after_upload":false}',
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
);
