-- Replace the legacy platform `fetch_delay_ms` and `download_delay_ms` columns
-- with per-platform and per-template `streamer_check_delay_ms` overrides,
-- carrying over any existing positive `fetch_delay_ms` clamped to the valid
-- `[1000, 2592000000]` ms range (<= 0 becomes NULL to inherit from global).
--
-- NULL means "inherit from parent layer" (template -> platform -> global),
-- matching `offline_check_delay_ms` and `offline_check_count`. Streamer-level
-- overrides live in the existing `streamer_specific_config` JSON blob.
--
-- ALTER TABLE ... DROP COLUMN applies in place: no index, constraint, trigger,
-- view or foreign key touches `fetch_delay_ms` or `download_delay_ms`.

ALTER TABLE platform_config ADD COLUMN streamer_check_delay_ms BIGINT;
ALTER TABLE template_config ADD COLUMN streamer_check_delay_ms BIGINT;

UPDATE platform_config
SET streamer_check_delay_ms = CASE
    WHEN fetch_delay_ms IS NULL OR fetch_delay_ms <= 0 THEN NULL
    WHEN fetch_delay_ms < 1000 THEN 1000
    WHEN fetch_delay_ms > 2592000000 THEN 2592000000
    ELSE fetch_delay_ms
END
WHERE fetch_delay_ms IS NOT NULL;

ALTER TABLE platform_config DROP COLUMN fetch_delay_ms;
ALTER TABLE platform_config DROP COLUMN download_delay_ms;
