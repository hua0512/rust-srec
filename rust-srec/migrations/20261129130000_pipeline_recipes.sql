-- Pipeline recipes: outcome-named bundles linking up to three stage workflows
-- (segment, paired, session). Assigning a recipe writes a `workflow` step
-- referencing each defined stage workflow so edits propagate and each stage
-- remains independently overridable.

CREATE TABLE pipeline_recipes (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL UNIQUE,
    description TEXT,
    segment_workflow TEXT,
    paired_workflow TEXT,
    session_workflow TEXT,
    requires_danmu INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL DEFAULT (unixepoch('now') * 1000),
    updated_at INTEGER NOT NULL DEFAULT (unixepoch('now') * 1000),
    CHECK (
        segment_workflow IS NOT NULL
        OR paired_workflow IS NOT NULL
        OR session_workflow IS NOT NULL
    )
);

-- Seed focused single-stage workflows referenced by built-in recipes.
INSERT OR IGNORE INTO pipeline_presets (
    id,
    name,
    description,
    dag_definition,
    pipeline_type,
    created_at,
    updated_at
) VALUES (
    'pipeline-recipe-remux-mp4',
    'Remux to MP4',
    'Convert each recorded file to MP4 without re-encoding, keeping the original.',
    '{"name":"Remux to MP4","steps":[{"id":"remux","step":{"type":"preset","name":"remux"},"depends_on":[]}]}',
    'dag',
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
);

INSERT OR IGNORE INTO pipeline_presets (
    id,
    name,
    description,
    dag_definition,
    pipeline_type,
    created_at,
    updated_at
) VALUES (
    'pipeline-recipe-remux-clean',
    'Remux and Clean',
    'Convert each recorded file to MP4 without re-encoding and remove the original on success.',
    '{"name":"Remux and Clean","steps":[{"id":"remux","step":{"type":"preset","name":"remux_clean"},"depends_on":[]}]}',
    'dag',
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
);

INSERT OR IGNORE INTO pipeline_presets (
    id,
    name,
    description,
    dag_definition,
    pipeline_type,
    created_at,
    updated_at
) VALUES (
    'pipeline-recipe-burn-chat',
    'Burn Chat into Video',
    'Convert danmu XML to ASS subtitles and burn them into the paired video segment.',
    '{"name":"Burn Chat into Video","steps":[{"id":"danmu_to_ass","step":{"type":"preset","name":"danmu_to_ass"},"depends_on":[]},{"id":"ass_burnin","step":{"type":"preset","name":"ass_burnin"},"depends_on":["danmu_to_ass"]}]}',
    'dag',
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
);

INSERT OR IGNORE INTO pipeline_presets (
    id,
    name,
    description,
    dag_definition,
    pipeline_type,
    created_at,
    updated_at
) VALUES (
    'pipeline-recipe-merge-mp4',
    'Merge Parts',
    'Concatenate all recorded parts of a stream into one MP4 once the stream ends.',
    '{"name":"Merge Parts","steps":[{"id":"merge","step":{"type":"preset","name":"merge"},"depends_on":[]}]}',
    'dag',
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
);

INSERT OR IGNORE INTO pipeline_presets (
    id,
    name,
    description,
    dag_definition,
    pipeline_type,
    created_at,
    updated_at
) VALUES (
    'pipeline-recipe-cloud-cleanup',
    'Upload and Clean Up',
    'Upload finished stream files to cloud storage via rclone and remove local copies after upload.',
    '{"name":"Upload and Clean Up","steps":[{"id":"upload","step":{"type":"preset","name":"upload_and_delete"},"depends_on":[]}]}',
    'dag',
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
);

-- Seed built-in outcome-named recipes only when their referenced stage
-- workflows exist (guarding upgraded installs where users removed or renamed
-- earlier built-in workflows such as 'Standard' or 'Space Saver').
INSERT OR IGNORE INTO pipeline_recipes (
    id,
    name,
    description,
    segment_workflow,
    paired_workflow,
    session_workflow,
    requires_danmu,
    created_at,
    updated_at
)
SELECT
    'recipe-just-mp4',
    'Just MP4',
    'Convert each recorded part to MP4 without re-encoding and keep the original file.',
    'Remux to MP4',
    NULL,
    NULL,
    0,
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
WHERE EXISTS (SELECT 1 FROM pipeline_presets WHERE name = 'Remux to MP4');

INSERT OR IGNORE INTO pipeline_recipes (
    id,
    name,
    description,
    segment_workflow,
    paired_workflow,
    session_workflow,
    requires_danmu,
    created_at,
    updated_at
)
SELECT
    'recipe-standard-mp4',
    'MP4 + Thumbnail',
    'Convert each recorded part to MP4 and generate a preview thumbnail.',
    'Standard',
    NULL,
    NULL,
    0,
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
WHERE EXISTS (SELECT 1 FROM pipeline_presets WHERE name = 'Standard');

INSERT OR IGNORE INTO pipeline_recipes (
    id,
    name,
    description,
    segment_workflow,
    paired_workflow,
    session_workflow,
    requires_danmu,
    created_at,
    updated_at
)
SELECT
    'recipe-burn-chat',
    'Burn Chat into Video',
    'Turn recorded chat into subtitles and burn them directly onto each part.',
    NULL,
    'Burn Chat into Video',
    NULL,
    1,
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
WHERE EXISTS (SELECT 1 FROM pipeline_presets WHERE name = 'Burn Chat into Video');

INSERT OR IGNORE INTO pipeline_recipes (
    id,
    name,
    description,
    segment_workflow,
    paired_workflow,
    session_workflow,
    requires_danmu,
    created_at,
    updated_at
)
SELECT
    'recipe-merge-stream',
    'Merge into One MP4',
    'Join all recorded parts into a single MP4 once the stream finishes.',
    NULL,
    NULL,
    'Merge Parts',
    0,
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
WHERE EXISTS (SELECT 1 FROM pipeline_presets WHERE name = 'Merge Parts');

INSERT OR IGNORE INTO pipeline_recipes (
    id,
    name,
    description,
    segment_workflow,
    paired_workflow,
    session_workflow,
    requires_danmu,
    created_at,
    updated_at
)
SELECT
    'recipe-cloud-backup',
    'Back Up to Cloud & Clean Up',
    'Convert each part to MP4, then upload finished files to cloud storage and free local disk after the stream ends.',
    'Remux and Clean',
    NULL,
    'Upload and Clean Up',
    0,
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
WHERE EXISTS (SELECT 1 FROM pipeline_presets WHERE name = 'Remux and Clean')
  AND EXISTS (SELECT 1 FROM pipeline_presets WHERE name = 'Upload and Clean Up');

INSERT OR IGNORE INTO pipeline_recipes (
    id,
    name,
    description,
    segment_workflow,
    paired_workflow,
    session_workflow,
    requires_danmu,
    created_at,
    updated_at
)
SELECT
    'recipe-save-space',
    'Save Space (H.265)',
    'Re-encode each part to compact H.265 MP4 and remove the original file to save disk space.',
    'Space Saver',
    NULL,
    NULL,
    0,
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
WHERE EXISTS (SELECT 1 FROM pipeline_presets WHERE name = 'Space Saver');

INSERT OR IGNORE INTO pipeline_recipes (
    id,
    name,
    description,
    segment_workflow,
    paired_workflow,
    session_workflow,
    requires_danmu,
    created_at,
    updated_at
)
SELECT
    'recipe-burn-and-cloud',
    'Burn Chat & Back Up to Cloud',
    'Burn chat onto each part as it finishes, then upload to cloud storage and remove local copies when the stream ends.',
    NULL,
    'Burn Chat into Video',
    'Upload and Clean Up',
    1,
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
WHERE EXISTS (SELECT 1 FROM pipeline_presets WHERE name = 'Burn Chat into Video')
  AND EXISTS (SELECT 1 FROM pipeline_presets WHERE name = 'Upload and Clean Up');
