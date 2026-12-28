-- Repairs the built-in presets of the "Run command" action, whose commands could
-- not run. Only rows that still hold the shipped values change, and presets
-- waiting for their deferred deletion are skipped, because any update cancels it
-- (trg_job_preset_retirement_update).

-- Workflow steps have no output path, so `{output}` was empty and FFmpeg refused
-- to write to it. FFmpeg cannot read the chat files that arrive with the videos
-- either, so the command runs on videos only.
UPDATE job_presets
SET config = '{"program":"ffmpeg","args":["-nostdin","-y","-i","{input}","-c","copy","{input}.mkv"],"input_kinds":["video"]}',
    updated_at = unixepoch('now') * 1000
WHERE id = 'preset-default-custom-ffmpeg'
  AND processor = 'execute'
  AND config = '{"command":"ffmpeg -i \"{input}\" -c copy \"{output}\""}'
  AND NOT EXISTS (SELECT 1 FROM retirement_config_deletions r
                  WHERE r.kind = 'job_preset' AND r.config_id = job_presets.id);

-- On Windows a command with placeholders can only start programs, and `echo` is
-- part of the shell.
UPDATE job_presets
SET config = '{"command":"echo Replace this with your own command"}',
    updated_at = unixepoch('now') * 1000
WHERE id = 'preset-default-execute'
  AND processor = 'execute'
  AND config = '{"command":"echo {input}"}'
  AND NOT EXISTS (SELECT 1 FROM retirement_config_deletions r
                  WHERE r.kind = 'job_preset' AND r.config_id = job_presets.id);
