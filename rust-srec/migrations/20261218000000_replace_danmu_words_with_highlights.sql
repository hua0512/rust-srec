-- Replace word frequency statistics with normalized catchphrases (`top_phrases`)
-- and streaming peak highlights (`highlights`).
--
-- `word_frequency` is a plain nullable TEXT column with no index, trigger,
-- check constraint, or foreign key, so ALTER TABLE ... DROP COLUMN applies
-- in place. Existing rows read NULL for the new columns, which the API
-- deserializes as empty arrays without recomputing from XML.
ALTER TABLE danmu_statistics DROP COLUMN word_frequency;
ALTER TABLE danmu_statistics ADD COLUMN top_phrases TEXT;
ALTER TABLE danmu_statistics ADD COLUMN highlights TEXT;

-- Strip removed word-frequency keys from persisted `danmu_statistics` JSON
-- overrides across all four configuration layers. Rows whose JSON is NULL or
-- malformed are left untouched.
UPDATE global_config
SET danmu_statistics = json_remove(
    danmu_statistics,
    '$.top_words',
    '$.word_capacity',
    '$.extra_stop_words'
)
WHERE danmu_statistics IS NOT NULL
  AND json_valid(danmu_statistics)
  AND json_type(danmu_statistics) = 'object';

UPDATE platform_config
SET danmu_statistics = json_remove(
    danmu_statistics,
    '$.top_words',
    '$.word_capacity',
    '$.extra_stop_words'
)
WHERE danmu_statistics IS NOT NULL
  AND json_valid(danmu_statistics)
  AND json_type(danmu_statistics) = 'object';

UPDATE template_config
SET danmu_statistics = json_remove(
    danmu_statistics,
    '$.top_words',
    '$.word_capacity',
    '$.extra_stop_words'
)
WHERE danmu_statistics IS NOT NULL
  AND json_valid(danmu_statistics)
  AND json_type(danmu_statistics) = 'object';

UPDATE streamers
SET streamer_specific_config = json_remove(
    streamer_specific_config,
    '$.danmu_statistics.top_words',
    '$.danmu_statistics.word_capacity',
    '$.danmu_statistics.extra_stop_words'
)
WHERE streamer_specific_config IS NOT NULL
  AND json_valid(streamer_specific_config)
  AND json_type(streamer_specific_config, '$.danmu_statistics') = 'object';
