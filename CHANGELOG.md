# Changelog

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
