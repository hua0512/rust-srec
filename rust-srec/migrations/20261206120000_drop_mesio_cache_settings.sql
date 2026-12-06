-- The Mesio engine's segment and playlist cache was never enabled, so the
-- TTLs stored under `hls.cache_config` and `hls.processor_config` never had
-- an effect, and those settings no longer exist. One of them,
-- `hls.cache_config.decryption_key_ttl_ms`, duplicated
-- `hls.decryption_config.key_cache_ttl_ms`: its value moves there when that
-- setting is unset, so a key TTL someone chose is kept and one already in
-- effect is never replaced.
--
-- The `custom` HLS variant selection policy recorded the first listed
-- variant whatever its value said; it becomes `highest_bitrate`.
--
-- Template overrides are left as they are: the backend reads a stored
-- `custom` policy as `highest_bitrate` and ignores the removed keys.

UPDATE engine_configuration
SET config = CASE
    WHEN json_type(config, '$.hls.decryption_config') = 'object'
        THEN json_set(
            config,
            '$.hls.decryption_config.key_cache_ttl_ms',
            json_extract(config, '$.hls.cache_config.decryption_key_ttl_ms')
        )
    ELSE json_set(
        config,
        '$.hls.decryption_config',
        json_object(
            'key_cache_ttl_ms',
            json_extract(config, '$.hls.cache_config.decryption_key_ttl_ms')
        )
    )
END
WHERE engine_type = 'MESIO'
  AND json_valid(config)
  AND json_type(config, '$.hls.cache_config.decryption_key_ttl_ms') = 'integer'
  AND ifnull(json_type(config, '$.hls.decryption_config.key_cache_ttl_ms'), 'null') = 'null';

UPDATE engine_configuration
SET config = json_remove(config, '$.hls.cache_config', '$.hls.processor_config')
WHERE engine_type = 'MESIO'
  AND json_valid(config)
  AND (
      json_type(config, '$.hls.cache_config') IS NOT NULL
      OR json_type(config, '$.hls.processor_config') IS NOT NULL
  );

UPDATE engine_configuration
SET config = json_set(
    config,
    '$.hls.playlist_config.variant_selection_policy',
    json_object('type', 'highest_bitrate')
)
WHERE engine_type = 'MESIO'
  AND json_valid(config)
  AND json_extract(config, '$.hls.playlist_config.variant_selection_policy.type') = 'custom';
