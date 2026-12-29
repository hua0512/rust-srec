-- The token issued in exchange for a consumed one, so that a client that never received it can
-- be given another. NULL for a token that was never exchanged and for one consumed before this
-- migration; neither can be recovered. Not a foreign key: maintenance deletes expired rows in
-- any order, and an id that is gone reads the same as one that was used.
ALTER TABLE refresh_tokens ADD COLUMN replaced_by TEXT;
