-- Repairs built-in presets and workflows that could not do what they are
-- described to do. Only rows that still hold the shipped values change. Any
-- update of a preset or workflow cancels its deferred deletion
-- (trg_job_preset_retirement_update, trg_pipeline_preset_retirement_update), so
-- one being removed is skipped.

-- The rclone step reads its destination from `destination_root`; `remote` and
-- `remote_path` are no settings of it, so every upload failed for lack of one.
UPDATE job_presets
SET config = '{"destination_root":"remote:/uploads/{streamer}/%Y-%m-%d","operation":"copy"}',
    updated_at = unixepoch('now') * 1000
WHERE id = 'preset-default-upload'
  AND processor = 'rclone'
  AND config = '{"operation":"copy","remote":"remote:","remote_path":"/uploads/{streamer}/{date}","delete_after":false,"bandwidth_limit":null}'
  AND NOT EXISTS (SELECT 1 FROM retirement_config_deletions r
                  WHERE r.kind = 'job_preset' AND r.config_id = job_presets.id);

UPDATE job_presets
SET config = '{"destination_root":"remote:/uploads/{streamer}/%Y-%m-%d","operation":"move"}',
    updated_at = unixepoch('now') * 1000
WHERE id = 'preset-default-upload-delete'
  AND processor = 'rclone'
  AND config = '{"operation":"move","remote":"remote:","remote_path":"/uploads/{streamer}/{date}","delete_after":true,"bandwidth_limit":null}'
  AND NOT EXISTS (SELECT 1 FROM retirement_config_deletions r
                  WHERE r.kind = 'job_preset' AND r.config_id = job_presets.id);

-- `{date}` is not a placeholder, so the file's date tag would read "{date}".
UPDATE job_presets
SET config = '{"title":"{title}","artist":"{streamer}","date":"%Y-%m-%d","comment":"Recorded by rust-srec"}',
    updated_at = unixepoch('now') * 1000
WHERE id = 'preset-default-metadata'
  AND processor = 'metadata'
  AND config = '{"title":"{title}","artist":"{streamer}","date":"{date}","comment":"Recorded by rust-srec"}'
  AND NOT EXISTS (SELECT 1 FROM retirement_config_deletions r
                  WHERE r.kind = 'job_preset' AND r.config_id = job_presets.id);

-- "Archive to Cloud" compresses, uploads and "deletes the local file", but its
-- `delete_source` step deletes what the step before it hands on, the compressed
-- copy, and the recording stayed. As in "Space Saver", the compressing step
-- removes the recording itself once it has succeeded. The step holds the
-- `compress_fast` settings, so a workflow using an edited one stays as it is.
UPDATE pipeline_presets
SET dag_definition = '{"name":"Archive to Cloud","steps":[{"id":"compress","step":{"type":"inline","processor":"remux","config":{"video_codec":"h264","audio_codec":"aac","audio_bitrate":"128k","preset":"veryfast","crf":23,"format":"mp4","faststart":true,"overwrite":true,"remove_input_on_success":true}},"depends_on":[]},{"id":"upload","step":{"type":"preset","name":"upload"},"depends_on":["compress"]},{"id":"delete","step":{"type":"preset","name":"delete_source"},"depends_on":["upload"]}]}',
    updated_at = unixepoch('now') * 1000
WHERE id = 'pipeline-archive'
  AND CASE WHEN json_valid(dag_definition) THEN json(dag_definition) END
      = '{"name":"Archive to Cloud","steps":[{"id":"compress","step":{"type":"preset","name":"compress_fast"},"depends_on":[]},{"id":"upload","step":{"type":"preset","name":"upload"},"depends_on":["compress"]},{"id":"delete","step":{"type":"preset","name":"delete_source"},"depends_on":["upload"]}]}'
  AND EXISTS (SELECT 1 FROM job_presets
              WHERE name = 'compress_fast' AND processor = 'remux'
                AND config = '{"video_codec":"h264","audio_codec":"aac","audio_bitrate":"128k","preset":"veryfast","crf":23,"format":"mp4","faststart":true,"overwrite":true}')
  AND NOT EXISTS (SELECT 1 FROM retirement_config_deletions r
                  WHERE r.kind = 'pipeline_preset' AND r.config_id = pipeline_presets.id);

-- The four thumbnails of "Preview Gallery" had one file name, so only the one
-- finished last was left.
UPDATE pipeline_presets
SET dag_definition = '{"name":"Preview Gallery","steps":[{"id":"thumb_10s","step":{"type":"inline","processor":"thumbnail","config":{"timestamp_secs":10,"width":640,"quality":2,"filename_suffix":"_10s"}},"depends_on":[]},{"id":"thumb_30s","step":{"type":"inline","processor":"thumbnail","config":{"timestamp_secs":30,"width":640,"quality":2,"filename_suffix":"_30s"}},"depends_on":[]},{"id":"thumb_60s","step":{"type":"inline","processor":"thumbnail","config":{"timestamp_secs":60,"width":640,"quality":2,"filename_suffix":"_60s"}},"depends_on":[]},{"id":"thumb_120s","step":{"type":"inline","processor":"thumbnail","config":{"timestamp_secs":120,"width":640,"quality":2,"filename_suffix":"_120s"}},"depends_on":[]}]}',
    updated_at = unixepoch('now') * 1000
WHERE id = 'pipeline-preview-gallery'
  AND CASE WHEN json_valid(dag_definition) THEN json(dag_definition) END
      = '{"name":"Preview Gallery","steps":[{"id":"thumb_10s","step":{"type":"inline","processor":"thumbnail","config":{"timestamp_secs":10,"width":640,"quality":2}},"depends_on":[]},{"id":"thumb_30s","step":{"type":"inline","processor":"thumbnail","config":{"timestamp_secs":30,"width":640,"quality":2}},"depends_on":[]},{"id":"thumb_60s","step":{"type":"inline","processor":"thumbnail","config":{"timestamp_secs":60,"width":640,"quality":2}},"depends_on":[]},{"id":"thumb_120s","step":{"type":"inline","processor":"thumbnail","config":{"timestamp_secs":120,"width":640,"quality":2}},"depends_on":[]}]}'
  AND NOT EXISTS (SELECT 1 FROM retirement_config_deletions r
                  WHERE r.kind = 'pipeline_preset' AND r.config_id = pipeline_presets.id);
