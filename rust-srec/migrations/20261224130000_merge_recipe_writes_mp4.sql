-- "Merge Parts", which the "Merge into One MP4" recipe uses, ran the `merge`
-- preset. That preset keeps the format of the parts, so FLV recordings were
-- joined into an FLV file. The step now names the format itself. An edited
-- workflow stays as it is, and so does one that uses an edited `merge` preset.
-- Any update of a workflow cancels its deferred deletion
-- (trg_pipeline_preset_retirement_update), so one being removed is skipped.
UPDATE pipeline_presets
SET dag_definition = '{"name":"Merge Parts","steps":[{"id":"merge","step":{"type":"inline","processor":"merge","config":{"format":"mp4","faststart":true,"overwrite":true,"remove_input_on_success":false,"passthrough_non_video":true,"extra_args":[]}},"depends_on":[]}]}',
    updated_at = unixepoch('now') * 1000
WHERE id = 'pipeline-recipe-merge-mp4'
  AND dag_definition = '{"name":"Merge Parts","steps":[{"id":"merge","step":{"type":"preset","name":"merge"},"depends_on":[]}]}'
  AND EXISTS (SELECT 1 FROM job_presets
              WHERE name = 'merge' AND processor = 'merge'
                AND config = '{"faststart":true,"overwrite":true,"remove_input_on_success":false,"passthrough_non_video":true,"extra_args":[]}')
  AND NOT EXISTS (SELECT 1 FROM retirement_config_deletions r
                  WHERE r.kind = 'pipeline_preset' AND r.config_id = pipeline_presets.id);
