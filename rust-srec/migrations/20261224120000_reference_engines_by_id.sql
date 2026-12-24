-- Settings name a download engine by its id, or by an engine type for the
-- built-in engine. Convert references that hold an engine's name. A value that
-- is an engine's id or a type name keeps its meaning, and a value that matches
-- no engine is left for the user to correct.
UPDATE global_config
SET default_download_engine =
    (SELECT id FROM engine_configuration e WHERE e.name = global_config.default_download_engine)
WHERE UPPER(default_download_engine) NOT IN ('FFMPEG', 'STREAMLINK', 'MESIO')
  AND NOT EXISTS (SELECT 1 FROM engine_configuration e WHERE e.id = global_config.default_download_engine)
  AND EXISTS (SELECT 1 FROM engine_configuration e WHERE e.name = global_config.default_download_engine);

UPDATE platform_config
SET download_engine =
    (SELECT id FROM engine_configuration e WHERE e.name = platform_config.download_engine)
WHERE UPPER(download_engine) NOT IN ('FFMPEG', 'STREAMLINK', 'MESIO')
  AND NOT EXISTS (SELECT 1 FROM engine_configuration e WHERE e.id = platform_config.download_engine)
  AND EXISTS (SELECT 1 FROM engine_configuration e WHERE e.name = platform_config.download_engine);

-- Any update of a template cancels its deferred deletion
-- (trg_template_retirement_update), so templates being removed are skipped.
UPDATE template_config
SET download_engine =
    (SELECT id FROM engine_configuration e WHERE e.name = template_config.download_engine)
WHERE UPPER(download_engine) NOT IN ('FFMPEG', 'STREAMLINK', 'MESIO')
  AND NOT EXISTS (SELECT 1 FROM engine_configuration e WHERE e.id = template_config.download_engine)
  AND EXISTS (SELECT 1 FROM engine_configuration e WHERE e.name = template_config.download_engine)
  AND NOT EXISTS (SELECT 1 FROM retirement_config_deletions r
                  WHERE r.kind = 'template' AND r.config_id = template_config.id);

WITH named AS (
    SELECT s.id AS streamer_id, e.id AS engine_id
    FROM streamers s
    JOIN engine_configuration e
      ON e.name = CASE WHEN json_valid(s.streamer_specific_config)
                       THEN s.streamer_specific_config ->> '$.download_engine' END
    WHERE UPPER(e.name) NOT IN ('FFMPEG', 'STREAMLINK', 'MESIO')
      AND NOT EXISTS (SELECT 1 FROM engine_configuration other WHERE other.id = e.name)
)
UPDATE streamers
SET streamer_specific_config =
    json_set(streamer_specific_config, '$.download_engine', named.engine_id)
FROM named
WHERE streamers.id = named.streamer_id;
