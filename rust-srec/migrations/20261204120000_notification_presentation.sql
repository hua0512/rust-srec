-- Notification presentation upgrades:
-- 1. Optional global public Web UI origin (`public_url`) shared by external
--    notification channels (Telegram action buttons, Discord embed links, Email
--    CTAs) when generating deep links back to sessions, jobs, and settings.
-- 2. Persistent per-channel session card tracker (`telegram_session_cards`) so
--    Telegram channels running in live-card mode can edit the same message in
--    place across stream online, download, segment, pipeline, and offline
--    transitions even across process restarts.

ALTER TABLE global_config
    ADD COLUMN public_url TEXT;

CREATE TABLE telegram_session_cards (
    channel_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    chat_id TEXT NOT NULL,
    message_id INTEGER NOT NULL,
    message_thread_id INTEGER,
    has_photo BOOLEAN NOT NULL DEFAULT FALSE,
    state_json TEXT NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (channel_id, session_id),
    FOREIGN KEY (channel_id) REFERENCES notification_channel(id) ON DELETE CASCADE
);

CREATE INDEX idx_telegram_session_cards_updated_at
    ON telegram_session_cards (updated_at);
