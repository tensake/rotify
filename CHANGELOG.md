# Changelog

## Unreleased

- Reduce idle RAM in compact Linux builds. Group frequently used functions
  together at link time and trim unused SQLite extensions and preallocation.
- Measure memory with a connected inbox and after restarting on populated
  databases, in addition to the existing sign-in and message workloads.

## 0.7.0

- Configure incoming Discord-compatible webhooks in **User settings → Webhooks**.
  Each has its own URL, name, avatar and destination. Reset one URL or remove
  the webhook without losing history. Deleting a user resets all webhook URLs.
- Send rich embeds via webhook or Gotify `extras`. Use the full-page **Embed
  editor** to preview a message, copy Discord JSON or send it to a channel.
- Search embed text, show attached images inside cards, and update webhook
  messages in place without a second notification.
- Add compact static Linux builds for x86-64 and ARM64 using musl and bundled
  SQLite. Reduce idle memory on Linux hosts with transparent huge pages.

The server creates the new webhook tables on startup. See the 0.6.1 upgrade
notes below if upgrading from 0.6.0 or earlier.

## 0.6.2

- Keep the sign-in card hidden during a signed-in reload and reveal the inbox
  after its messages load.
- Keep the sidebar and inbox at full height when a browser extension inserts
  a prompt, including Bitwarden's save-login prompt.

## 0.6.1

- Require a private one-time code for local owner setup. Public configurations
  require an initialized owner or `ROTIFY_ADMIN_PASSWORD`.
- Always set Secure on browser cookies. Schema 4 signs out browsers once on
  upgrade. Back up your database first.
- Limit failed password checks by username, close streams after password resets
  and require recent password confirmation for device and user management.
- Restrict client tokens and reject expired iGotify unregistration credentials.
  Deleting a user rotates all shared application and listener keys.
- Disable URL credentials by default. See the [upgrade and compatibility
  notes](docs/guide.md#accounts-and-deployment) before updating older clients.

## 0.6.0 · Private prototype

First packaged snapshot. The HTTP API targets Gotify 3.2.0; Rotify's own
version is reported separately in the `commit` field of `/version`.

### New in 0.6

- Move messages to a searchable Trash from the web inbox or a Gotify client.
  Restore one or all with their original attachments, decisions and dismissal state.
- Keep the checkmark for dismissing messages without removing them from channel history.
- Exclude trashed messages from unread counts, listener access and queued iOS pushes.

### Included from earlier prototypes

- Grouped application channels, searchable history, per-user read positions,
  device management and automatic WebSocket reconnection.
- Markdown, native image uploads, structured fields and response buttons
  with saved decisions and retryable webhook delivery.
- Channel-scoped listener tokens and an integrated iGotify Assistant endpoint.

### Upgrade notes

Back up the database before starting 0.6. The first launch migrates the
SQLite schema to version 3. Previous dismissals remain in channel history.
Gotify message `DELETE` calls now move messages to Trash. Deleting a whole
application still permanently removes its messages.

See [protocol scope](docs/guide.md#protocol-scope) for current limitations.
