PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;
PRAGMA cache_size = -128;
PRAGMA mmap_size = 0;
PRAGMA wal_autocheckpoint = 256;
PRAGMA busy_timeout = 3000;

BEGIN;
CREATE TABLE IF NOT EXISTS users (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE,
    admin INTEGER NOT NULL,
    created TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE TABLE IF NOT EXISTS clients (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    token TEXT NOT NULL UNIQUE DEFAULT ('C'||lower(hex(randomblob(16)))),
    ttl INTEGER NOT NULL DEFAULT 0,
    created TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE TABLE IF NOT EXISTS applications (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    priority INTEGER NOT NULL DEFAULT 0,
    sort_key TEXT NOT NULL DEFAULT '',
    token TEXT NOT NULL UNIQUE DEFAULT ('A'||lower(hex(randomblob(16)))),
    created TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    last_used TEXT,
    last_read INTEGER NOT NULL DEFAULT 0,
    image TEXT NOT NULL DEFAULT ''
);
-- A new id on rotation prevents a previously authorized stream from
-- following the replacement token, even if both refer to the same app.
CREATE TABLE IF NOT EXISTS listeners (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    appid INTEGER NOT NULL UNIQUE REFERENCES applications(id) ON DELETE CASCADE,
    token TEXT NOT NULL UNIQUE DEFAULT ('L'||lower(hex(randomblob(24))))
);
CREATE TABLE IF NOT EXISTS messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    appid INTEGER NOT NULL REFERENCES applications(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    message TEXT NOT NULL,
    priority INTEGER NOT NULL,
    extras TEXT,
    date TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    dismissed INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS timeline ON messages(appid,id);
CREATE INDEX IF NOT EXISTS inbox ON messages(appid,id) WHERE dismissed=0;
CREATE TABLE IF NOT EXISTS incoming_hooks (
    id INTEGER PRIMARY KEY,
    appid INTEGER NOT NULL REFERENCES applications(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    avatar TEXT NOT NULL,
    token TEXT NOT NULL DEFAULT (lower(hex(randomblob(34))))
);
-- Ownership must never be inferred from client-supplied Gotify extras.
CREATE TABLE IF NOT EXISTS hook_messages (
    message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    hook INTEGER NOT NULL REFERENCES incoming_hooks(id) ON DELETE CASCADE,
    edited TEXT
);
CREATE INDEX IF NOT EXISTS hook_owner ON hook_messages(hook);
CREATE TABLE IF NOT EXISTS attachments (
    key TEXT PRIMARY KEY,
    message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    mime TEXT NOT NULL,
    data BLOB NOT NULL
);
CREATE INDEX IF NOT EXISTS attachments_message ON attachments(message_id);
CREATE TABLE IF NOT EXISTS pending_callbacks (
    message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE
);
-- A restart may interrupt delivery after the remote service received it.
-- Leave those decisions available for explicit retry, never resend blindly.
UPDATE messages SET extras=json_set(extras,'$.rotify::response.status','failed')
    WHERE id IN (SELECT message_id FROM pending_callbacks);
DELETE FROM pending_callbacks;
CREATE TABLE IF NOT EXISTS images (
    key TEXT PRIMARY KEY,
    appid INTEGER NOT NULL REFERENCES applications(id) ON DELETE CASCADE,
    mime TEXT NOT NULL,
    data BLOB NOT NULL
);
INSERT INTO applications(name,description,sort_key)
    SELECT 'general','General notifications','a0' WHERE NOT EXISTS (SELECT 1 FROM users);
INSERT OR IGNORE INTO users(id,name,admin) VALUES(1,'admin',1);
COMMIT;
