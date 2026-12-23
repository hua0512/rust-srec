-- When the streamer went live according to the platform, in Unix epoch
-- milliseconds (UTC). `start_time` is when the recorder opened the session, so
-- the difference is what the recording missed. NULL when the platform does not
-- tell, and for sessions recorded before this column existed.
ALTER TABLE live_sessions ADD COLUMN stream_start_time INTEGER;
