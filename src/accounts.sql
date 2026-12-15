BEGIN IMMEDIATE;
ALTER TABLE users ADD COLUMN password_hash TEXT;
ALTER TABLE users ADD COLUMN display_name TEXT NOT NULL DEFAULT '';
CREATE TABLE avatars (
    user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    mime TEXT NOT NULL,
    data BLOB NOT NULL,
    version TEXT NOT NULL
);
-- Before authentication, all client keys were publicly readable. Do not
-- grant those keys access to accounts. Application keys remain send-only.
DELETE FROM clients;
ALTER TABLE clients ADD COLUMN owner INTEGER NOT NULL DEFAULT 1 REFERENCES users(id) ON DELETE CASCADE;
ALTER TABLE clients ADD COLUMN seen INTEGER NOT NULL DEFAULT 0;
ALTER TABLE clients ADD COLUMN elevated INTEGER NOT NULL DEFAULT 0;
CREATE INDEX devices ON clients(owner);
CREATE TABLE reads (
    owner INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    appid INTEGER NOT NULL REFERENCES applications(id) ON DELETE CASCADE,
    last_read INTEGER NOT NULL,
    PRIMARY KEY(owner,appid)
) WITHOUT ROWID;
INSERT INTO reads SELECT 1,id,last_read FROM applications;
PRAGMA user_version=1;
COMMIT;
