-- A layer can override usage while inheriting its accounts. Keep foreign keys
-- enabled and save the ordered members across the cascading drop, in the same
-- transaction as the rebuild.
CREATE TEMP TABLE saved_credential_members AS
SELECT selection_id, platform_config_id, position, profile_id FROM credential_selection_members;

CREATE TABLE credential_selections_new (
    id INTEGER PRIMARY KEY,
    platform_config_id TEXT NOT NULL REFERENCES platform_config(id) ON DELETE CASCADE,
    template_config_id TEXT REFERENCES template_config(id) ON DELETE CASCADE,
    streamer_id TEXT REFERENCES streamers(id) ON DELETE CASCADE,
    mode TEXT NOT NULL CHECK (mode IN ('inherit', 'none', 'fixed', 'pool')),
    strategy TEXT CHECK (strategy IN ('priority', 'round_robin')),
    failover INTEGER CHECK (failover IN (0, 1)),
    max_attempts INTEGER CHECK (max_attempts BETWEEN 1 AND 10),
    anonymous_fallback INTEGER NOT NULL DEFAULT 0 CHECK (anonymous_fallback IN (0, 1)),
    usage TEXT CHECK (usage IS NULL OR json_valid(usage)),
    CHECK (mode != 'inherit' OR usage IS NOT NULL),
    CHECK (mode != 'none' OR usage IS NULL),
    CHECK (template_config_id IS NULL OR streamer_id IS NULL),
    CHECK (
        (mode = 'pool' AND strategy IS NOT NULL AND failover IS NOT NULL AND max_attempts IS NOT NULL)
        OR (mode != 'pool' AND strategy IS NULL AND failover IS NULL AND max_attempts IS NULL)
    ),
    UNIQUE (id, platform_config_id)
);
INSERT INTO credential_selections_new
    (id, platform_config_id, template_config_id, streamer_id, mode, strategy, failover, max_attempts, anonymous_fallback)
SELECT id, platform_config_id, template_config_id, streamer_id, mode, strategy, failover, max_attempts, anonymous_fallback
FROM credential_selections;

DROP TRIGGER credential_selections_streamer_retired;
DROP TRIGGER credential_selections_streamer_moved;
DROP TABLE credential_selections;
ALTER TABLE credential_selections_new RENAME TO credential_selections;
CREATE UNIQUE INDEX idx_credential_selections_platform ON credential_selections(platform_config_id)
    WHERE template_config_id IS NULL AND streamer_id IS NULL;
CREATE UNIQUE INDEX idx_credential_selections_template ON credential_selections(template_config_id, platform_config_id)
    WHERE template_config_id IS NOT NULL;
CREATE UNIQUE INDEX idx_credential_selections_streamer ON credential_selections(streamer_id)
    WHERE streamer_id IS NOT NULL;

INSERT INTO credential_selection_members(selection_id, platform_config_id, position, profile_id)
SELECT selection_id, platform_config_id, position, profile_id FROM saved_credential_members;
DROP TABLE saved_credential_members;

CREATE TRIGGER credential_selections_streamer_retired
AFTER UPDATE OF deleted_at ON streamers
WHEN NEW.deleted_at IS NOT NULL
BEGIN
    DELETE FROM credential_selections WHERE streamer_id = NEW.id;
END;
CREATE TRIGGER credential_selections_streamer_moved
AFTER UPDATE OF platform_config_id ON streamers
WHEN NEW.platform_config_id IS NOT OLD.platform_config_id
BEGIN
    DELETE FROM credential_selections WHERE streamer_id = NEW.id;
END;
