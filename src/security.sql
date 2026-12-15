BEGIN IMMEDIATE;
ALTER TABLE users ADD COLUMN auth_version INTEGER NOT NULL DEFAULT 0;
-- Previously issued browser cookies may have been sent over plain HTTP.
-- Keep Gotify devices and their push registrations.
DELETE FROM clients WHERE token LIKE 'S%';
UPDATE clients SET elevated=0;
PRAGMA user_version=4;
COMMIT;
