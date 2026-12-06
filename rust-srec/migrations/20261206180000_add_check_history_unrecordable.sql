-- Persist non-fatal unrecordable room diagnostics alongside offline check-history rows.
-- `unrecordable_reason` holds a snake_case discriminator (banned, hidden,
-- password_protected, drm_protected, forbidden, permission_restricted);
-- `unrecordable_until` holds an optional UTC epoch millisecond timestamp when
-- the restriction is scheduled to lift.
ALTER TABLE streamer_check_history ADD COLUMN unrecordable_reason TEXT;
ALTER TABLE streamer_check_history ADD COLUMN unrecordable_until INTEGER;
