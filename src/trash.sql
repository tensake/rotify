BEGIN IMMEDIATE;
-- Preserve dismissal separately: restoring a deleted, dismissed message
-- puts it back in channel history without putting it back in the inbox.
ALTER TABLE messages ADD COLUMN trashed_at TEXT;
CREATE INDEX trash ON messages(id) WHERE trashed_at IS NOT NULL;
DROP INDEX IF EXISTS inbox;
CREATE INDEX inbox ON messages(appid,id) WHERE dismissed=0 AND trashed_at IS NULL;
CREATE INDEX ios_by_message ON ios_outbox(message);
CREATE TRIGGER cancel_trashed_push AFTER UPDATE OF trashed_at ON messages
WHEN NEW.trashed_at IS NOT NULL
BEGIN
    DELETE FROM ios_outbox WHERE message=NEW.id;
END;
PRAGMA user_version=3;
COMMIT;
