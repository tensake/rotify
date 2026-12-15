BEGIN IMMEDIATE;
CREATE TABLE channel_groups (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE
);
ALTER TABLE applications ADD COLUMN group_id INTEGER REFERENCES channel_groups(id) ON DELETE SET NULL;

CREATE TABLE ios_devices (
    client INTEGER PRIMARY KEY REFERENCES clients(id) ON DELETE CASCADE,
    device TEXT NOT NULL,
    origin TEXT NOT NULL
);
-- Keep just references in the outbox. Revoking a client also drops queued pushes.
CREATE TABLE ios_outbox (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    client INTEGER NOT NULL REFERENCES ios_devices(client) ON DELETE CASCADE,
    message INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    attempts INTEGER NOT NULL DEFAULT 0,
    due INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE INDEX ios_due ON ios_outbox(due);
PRAGMA user_version=2;
COMMIT;
