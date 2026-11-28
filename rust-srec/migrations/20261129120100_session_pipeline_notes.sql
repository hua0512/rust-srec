-- What a session's post-processing could not do, as JSON, such as the
-- segments its paired-segment pipeline never ran for because they had no
-- danmu: {"paired_skipped": {"segments": [...], "total": N, "reason": "..."}}.
-- Written once the session is ready to finalize; NULL when there is nothing
-- to note or the session ended before notes were recorded.
ALTER TABLE live_sessions ADD COLUMN pipeline_notes TEXT;
