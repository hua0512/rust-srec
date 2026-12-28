-- Repairs built-in presets and workflows that hold a value they were shipped
-- with that could not do what it is described to do. The configuration import
-- runs this file too, because a backup brings back the values of the version it
-- was made with.
--
-- Values are compared by content: restoring a backup writes the settings with
-- their keys in another order. Anything edited stays as it is, and rows waiting
-- for their deferred deletion are skipped, because any update cancels it
-- (trg_job_preset_retirement_update, trg_pipeline_preset_retirement_update).

WITH shipped(id, processor, config, repaired) AS (VALUES
    -- `remote` and `remote_path` are no settings of the rclone step, so every
    -- upload failed for lack of a destination.
    ('preset-default-upload', 'rclone',
     '{"operation":"copy","remote":"remote:","remote_path":"/uploads/{streamer}/{date}","delete_after":false,"bandwidth_limit":null}',
     '{"destination_root":"remote:/uploads/{streamer}/%Y-%m-%d","operation":"copy"}'),
    ('preset-default-upload-delete', 'rclone',
     '{"operation":"move","remote":"remote:","remote_path":"/uploads/{streamer}/{date}","delete_after":true,"bandwidth_limit":null}',
     '{"destination_root":"remote:/uploads/{streamer}/%Y-%m-%d","operation":"move"}'),
    -- `{date}` is not a placeholder.
    ('preset-default-metadata', 'metadata',
     '{"title":"{title}","artist":"{streamer}","date":"{date}","comment":"Recorded by rust-srec"}',
     '{"title":"{title}","artist":"{streamer}","date":"%Y-%m-%d","comment":"Recorded by rust-srec"}'),
    -- Workflow steps have no output path, so FFmpeg had no file to write to.
    ('preset-default-custom-ffmpeg', 'execute',
     '{"command":"ffmpeg -i \"{input}\" -c copy \"{output}\""}',
     '{"program":"ffmpeg","args":["-nostdin","-y","-i","{input}","-c","copy","{input}.mkv"],"input_kinds":["video"]}'),
    -- The value of the first versions; `command` never took separate arguments.
    ('preset-default-custom-ffmpeg', 'execute',
     '{"command":"ffmpeg","args":["-i","{input}","-c","copy","{output}"],"working_dir":null,"timeout_secs":3600}',
     '{"program":"ffmpeg","args":["-nostdin","-y","-i","{input}","-c","copy","{input}.mkv"],"input_kinds":["video"]}'),
    -- On Windows a command with placeholders cannot use `echo`.
    ('preset-default-execute', 'execute',
     '{"command":"echo {input}"}',
     '{"command":"echo Replace this with your own command"}')
),
unedited AS (
    SELECT shipped.id, shipped.repaired
    FROM shipped
    JOIN job_presets stored ON stored.id = shipped.id AND stored.processor = shipped.processor
    WHERE NOT EXISTS (
        SELECT fullkey, type, atom
        FROM json_tree(CASE WHEN json_valid(stored.config) THEN stored.config ELSE 'null' END)
        EXCEPT SELECT fullkey, type, atom FROM json_tree(shipped.config))
      AND NOT EXISTS (
        SELECT fullkey, type, atom FROM json_tree(shipped.config)
        EXCEPT SELECT fullkey, type, atom
        FROM json_tree(CASE WHEN json_valid(stored.config) THEN stored.config ELSE 'null' END))
)
UPDATE job_presets
SET config = unedited.repaired,
    updated_at = unixepoch('now') * 1000
FROM unedited
WHERE job_presets.id = unedited.id
  AND NOT EXISTS (SELECT 1 FROM retirement_config_deletions r
                  WHERE r.kind = 'job_preset' AND r.config_id = job_presets.id);

-- A repaired workflow holds the settings of the preset that it named before, so
-- it is left alone when that preset (`preset`, `processor`, `config`) is edited.
WITH shipped(id, definition, repaired, preset, processor, config) AS (VALUES
    -- The `merge` preset keeps the format of the parts, so FLV recordings were
    -- not joined into an MP4.
    ('pipeline-recipe-merge-mp4',
     '{"name":"Merge Parts","steps":[{"id":"merge","step":{"type":"preset","name":"merge"},"depends_on":[]}]}',
     '{"name":"Merge Parts","steps":[{"id":"merge","step":{"type":"inline","processor":"merge","config":{"format":"mp4","faststart":true,"overwrite":true,"remove_input_on_success":false,"passthrough_non_video":true,"extra_args":[]}},"depends_on":[]}]}',
     'merge', 'merge',
     '{"faststart":true,"overwrite":true,"remove_input_on_success":false,"passthrough_non_video":true,"extra_args":[]}'),
    -- `delete_source` deletes what the step before it hands on, the compressed
    -- copy, and the recording stayed.
    ('pipeline-archive',
     '{"name":"Archive to Cloud","steps":[{"id":"compress","step":{"type":"preset","name":"compress_fast"},"depends_on":[]},{"id":"upload","step":{"type":"preset","name":"upload"},"depends_on":["compress"]},{"id":"delete","step":{"type":"preset","name":"delete_source"},"depends_on":["upload"]}]}',
     '{"name":"Archive to Cloud","steps":[{"id":"compress","step":{"type":"inline","processor":"remux","config":{"video_codec":"h264","audio_codec":"aac","audio_bitrate":"128k","preset":"veryfast","crf":23,"format":"mp4","faststart":true,"overwrite":true,"remove_input_on_success":true}},"depends_on":[]},{"id":"upload","step":{"type":"preset","name":"upload"},"depends_on":["compress"]},{"id":"delete","step":{"type":"preset","name":"delete_source"},"depends_on":["upload"]}]}',
     'compress_fast', 'remux',
     '{"video_codec":"h264","audio_codec":"aac","audio_bitrate":"128k","preset":"veryfast","crf":23,"format":"mp4","faststart":true,"overwrite":true}'),
    -- The four thumbnails had one file name, so only one was left.
    ('pipeline-preview-gallery',
     '{"name":"Preview Gallery","steps":[{"id":"thumb_10s","step":{"type":"inline","processor":"thumbnail","config":{"timestamp_secs":10,"width":640,"quality":2}},"depends_on":[]},{"id":"thumb_30s","step":{"type":"inline","processor":"thumbnail","config":{"timestamp_secs":30,"width":640,"quality":2}},"depends_on":[]},{"id":"thumb_60s","step":{"type":"inline","processor":"thumbnail","config":{"timestamp_secs":60,"width":640,"quality":2}},"depends_on":[]},{"id":"thumb_120s","step":{"type":"inline","processor":"thumbnail","config":{"timestamp_secs":120,"width":640,"quality":2}},"depends_on":[]}]}',
     '{"name":"Preview Gallery","steps":[{"id":"thumb_10s","step":{"type":"inline","processor":"thumbnail","config":{"timestamp_secs":10,"width":640,"quality":2,"filename_suffix":"_10s"}},"depends_on":[]},{"id":"thumb_30s","step":{"type":"inline","processor":"thumbnail","config":{"timestamp_secs":30,"width":640,"quality":2,"filename_suffix":"_30s"}},"depends_on":[]},{"id":"thumb_60s","step":{"type":"inline","processor":"thumbnail","config":{"timestamp_secs":60,"width":640,"quality":2,"filename_suffix":"_60s"}},"depends_on":[]},{"id":"thumb_120s","step":{"type":"inline","processor":"thumbnail","config":{"timestamp_secs":120,"width":640,"quality":2,"filename_suffix":"_120s"}},"depends_on":[]}]}',
     NULL, NULL, NULL)
),
unedited AS (
    SELECT shipped.id, shipped.repaired
    FROM shipped
    JOIN pipeline_presets stored ON stored.id = shipped.id
    LEFT JOIN job_presets named
        ON named.name = shipped.preset AND named.processor = shipped.processor
    WHERE NOT EXISTS (
        SELECT fullkey, type, atom
        FROM json_tree(CASE WHEN json_valid(stored.dag_definition) THEN stored.dag_definition ELSE 'null' END)
        EXCEPT SELECT fullkey, type, atom FROM json_tree(shipped.definition))
      AND NOT EXISTS (
        SELECT fullkey, type, atom FROM json_tree(shipped.definition)
        EXCEPT SELECT fullkey, type, atom
        FROM json_tree(CASE WHEN json_valid(stored.dag_definition) THEN stored.dag_definition ELSE 'null' END))
      AND (shipped.preset IS NULL OR (
        named.id IS NOT NULL
        AND NOT EXISTS (
            SELECT fullkey, type, atom
            FROM json_tree(CASE WHEN json_valid(named.config) THEN named.config ELSE 'null' END)
            EXCEPT SELECT fullkey, type, atom FROM json_tree(shipped.config))
        AND NOT EXISTS (
            SELECT fullkey, type, atom FROM json_tree(shipped.config)
            EXCEPT SELECT fullkey, type, atom
            FROM json_tree(CASE WHEN json_valid(named.config) THEN named.config ELSE 'null' END))))
)
UPDATE pipeline_presets
SET dag_definition = unedited.repaired,
    updated_at = unixepoch('now') * 1000
FROM unedited
WHERE pipeline_presets.id = unedited.id
  AND NOT EXISTS (SELECT 1 FROM retirement_config_deletions r
                  WHERE r.kind = 'pipeline_preset' AND r.config_id = pipeline_presets.id);
