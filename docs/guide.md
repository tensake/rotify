# Rotify guide

[Overview](../README.md) · [Setup](#run) · [Deployment](#accounts-and-deployment) ·
[Messages](#rich-messages) · [Discord](#incoming-discord-webhooks) · [Callbacks](#decisions-and-webhooks) ·
[Listeners](#listen-to-one-channel) · [iPhone](#gotify-clients-and-iphone) ·
[API](#protocol-scope) · [Tests](#resources-and-checks)

An original Rust notification server for a shared workspace. Each Gotify application is a
channel. The combined inbox shows active messages; opening a channel shows its
history, including dismissed messages. Deleted messages go to Trash.

## Run

Use stable Rust (edition 2024), pkg-config and system SQLite 3.38+ with JSON
support (`libsqlite3-dev` on Raspberry Pi OS, `sqlite` on Arch).

```sh
cargo build --release --locked
./target/release/rotify
```

Open **http://127.0.0.1:8585**. The server creates `rotify.db` in the working
directory with one `general` channel on first launch. The web assets are compiled
into the executable. Rebuild after changing `web/`; no Node.js runtime is needed.

`ROTIFY_BIND` changes the listen address and `ROTIFY_DB` changes the database
file. Keep this file private: it contains messages and integration keys.

### Compact Linux build

Use the static musl executable for lower idle RSS. It includes SQLite and the
web UI. For the lowest idle RSS, build on Linux with stable Rust via rustup,
Bash, Zig 0.14.1 (`zig` on PATH), Python 3.10+ and QEMU user-mode emulation
(`qemu-user` on Debian/Ubuntu). The same commands work for cross-compiling:

```sh
arch=x86_64  # use aarch64 for 64-bit Raspberry Pi OS
rustup target add "$arch-unknown-linux-musl"
scripts/compact.sh "$arch" --profile
export ROTIFY_TEST_BIN="$PWD/target/$arch-unknown-linux-musl/release/rotify"
```

`--profile` runs a temporary copy under QEMU on loopback with a disposable
database. The linker groups functions in first-use order, so signing in,
opening the inbox and sending messages touch fewer pages. Both builds use
the same application code. Omit `--profile` to skip the extra link and the
Python and QEMU build dependencies. Neither is needed to run the binary.

Both compact builds omit unused SQLite extensions (including FTS and R-tree)
and reduce the per-connection lookaside pool to 16 KiB. Search uses ordinary
SQL and SQLite JSON. The database format, WAL, foreign keys and password
hashing parameters are unchanged.

Run `"$ROTIFY_TEST_BIN"` on a matching host, or copy the executable to the
target computer. All test scripts accept `ROTIFY_TEST_BIN`. Native builds can
also use `cargo build --release --locked --features bundled` for bundled SQLite
without switching libc.

The [experimental x86-64 desktop layout](compact-desktop-layout.md) is a
separate opt-in; it is not the Raspberry Pi build.

## Accounts and deployment

Open the local URL and enter the one-time setup code from the
`.rotify-setup-*` file named in the startup output, beside the database.
Use the file from the current server process. Restarting invalidates earlier
codes. Rotify removes the current file after setup. Choose a username and a
password of at least 12 characters. There are no default credentials. On an existing
0.2 database, the owner inherits the channels, messages and read positions.
Old unauthenticated client keys are revoked; application tokens keep working
for publishing only. Rotate any previously shared application keys. Existing
additional users need a password assigned by an administrator.

For unattended first startup, set `ROTIFY_ADMIN_PASSWORD` to initialize the
`admin` account. Remove this variable after setup. A non-loopback bind or a
configured `ROTIFY_PUBLIC_URL` requires an initialized owner at startup.

Before publishing, back up the SQLite database and finish owner setup.
Keep Rotify on loopback behind an HTTPS reverse proxy and set
`ROTIFY_PUBLIC_URL=https://your-host.example`. Accept only the expected public
hostname, preserve the Host and WebSocket upgrade headers, and restrict
direct access to Rotify's plain HTTP listener. Browser cookies always have
the Secure flag. Use HTTPS outside localhost and loopback. The first upgrade
to schema 4 signs out existing browser sessions to invalidate older cookies.
Gotify devices remain paired.

Send API credentials using `X-Gotify-Key` or `Authorization: Bearer …` over
HTTPS. Rotify disables Gotify URL credentials by default. For legacy clients that
require them, `ROTIFY_ALLOW_URL_TOKENS=1` re-enables query tokens and Assistant
token paths server-wide. Keep credentials, paths and query strings out of
proxy logs even when URL authentication is disabled. Proxies can log a
request before Rotify rejects it. Rotate any keys previously exposed in logs.

- **User settings** (gear beside your name) → **Profile** changes the display
  name independently of your login. Click the avatar to replace it. Photos
  are cropped to 256×256 in the browser. Enable desktop notifications in
  the sidebar or Profile. They work in supported browsers
  while a tab is open. A closed browser does not receive Web Push.
- **Devices** lists browser sessions, allows remote sign-out, and creates,
  copies and revokes Gotify client tokens. Tokens created in the UI do not
  expire automatically. API clients can set `expiresAfterInactivitySeconds`.
  Device, webhook and user management require Basic auth or a browser password check
  within the last 15 minutes. The browser prompts again after that window.
  Client tokens cannot manage devices, create applications, change passwords,
  retrieve integration keys or rotate them.
- **Webhooks** shows every [incoming webhook](#incoming-discord-webhooks),
  with its name, avatar and channel. Webhooks are shared across the workspace.
- **Security** changes your password and revokes other sessions and client
  tokens. The browser that changed the password stays signed in. Open
  connections using the previous password disconnect, including Basic auth.
- Sessions use random HttpOnly, SameSite=Strict cookies with a 180-day
  lifetime, renewed on activity at most once a day. Only a digest of each
  session key is stored in SQLite. Use the same browser profile and hostname;
  deleting site data or using a private window may discard the cookie.
- Passwords use Argon2id. One password hash runs at a time off the event
  loop. After 12 failed password attempts for one username in a minute,
  the server throttles checks for that username. A busy password worker
  may return HTTP 429. Existing sessions and token traffic continue to work.
- Accounts have separate profiles, read cursors, devices and browser sessions.
  The workspace is shared: all members can see and manage channels, application
  tokens, messages, dismissals and decisions. This is not tenant isolation.
  Only administrators can manage users. **Deleting an account rotates
  every application token, listener token and incoming webhook URL** because
  all members could copy them. Existing listeners disconnect. Update senders
  and listeners with replacement keys from Channel settings and URLs from
  User settings → Webhooks.
- The page connects on sign-in or load, verifies the socket on resume, and
  reconnects with backoff after outages. On reconnect, it fetches persisted
  history after subscribing. Losing connectivity does not clear the cookie.

## Use

Click the Rotify logo to return to All messages. Use **+** next to Channels
to create an application, or the folder button to create a group. Drag a
channel onto a group header or between channels. On touchscreens drag the
channel icon. Alt + ↑/↓ reorders within a group. The workspace shares the
layout. Deleting a group ungroups its channels without deleting messages.

Click the gear on a channel or beside search. **Overview** edits the name,
description, group, priority and icon. **Integration** provides the send token
and a curl command. **Reset token** immediately invalidates the old key;
replace it in every sender. Esc or Back returns to the inbox.

Enter sends; Shift+Enter adds a line break.
Use the paperclip, paste, or drop images into a channel. The sliders beside
Send open the title, priority, fields and response button editor. Click any
attachment to view it at full size. Drafts are kept per channel until reload.

Hover over a message or focus its controls with Tab. On touchscreens the
controls are always visible. The **checkmark** dismisses a message from the
inbox but keeps it in its channel. The **red trash can** moves it out of
both views and removes it from unread counts.

Open **Trash** in the sidebar to search deleted messages, restore one, or
**Restore all**. Messages stay there without automatic expiry. Restoring
keeps each message's original channel, date, attachments, decisions and
dismissal state. Restoring does not resend notifications or callbacks.
Deleting an entire channel permanently removes its messages, including
those in Trash.

```sh
# Use your login name in place of USERNAME. curl prompts for the password.
curl http://127.0.0.1:8585/message \
  -u USERNAME \
  -H 'Content-Type: application/json' \
  -d '{"appid":1,"title":"Backups","message":"**Backup** finished.","priority":5,"extras":{"client::display":{"contentType":"text/markdown"}}}'

# Create a channel; use its returned token in place of APPLICATION_TOKEN.
curl http://127.0.0.1:8585/application \
  -u USERNAME \
  -H 'Content-Type: application/json' -d '{"name":"builds","defaultPriority":3}'
curl http://127.0.0.1:8585/message \
  -H 'X-Gotify-Key: APPLICATION_TOKEN' -F 'message=Build 42 passed'
```

## Rich messages

`POST /message` accepts a JSON object or multipart form. The UI renders
Markdown for messages with `markdown: true` or Gotify's `client::display`
content type `text/markdown`. Other messages are literal text. Headings,
lists, fenced code, quotes, tables, strikethrough, HTTP(S) links and inline
images work. Raw HTML is disabled. The browser uses the embedded MIT-licensed
`markdown-it` 15.1.0 distribution (`web/vendor/`).

```sh
curl http://127.0.0.1:8585/message \
  -H 'X-Gotify-Key: APPLICATION_TOKEN' \
  -F 'appid=1' -F 'markdown=true' -F 'message=**Front door** at 15:42' \
  -F 'image=@door.jpg' -F 'image=@porch.png' \
  -F 'fields=[{"name":"Camera","value":"Porch"},{"name":"Motion","value":"12s"}]'
```

Repeat `image` for up to four PNG, JPEG, GIF or WebP files, 8 MiB combined.
Multipart `fields`, `actions` and `extras` are JSON strings. The database
stores the files; history and WebSocket events carry only the paths under
`extras["rotify::images"]`. Set `ROTIFY_PUBLIC_URL` to a base URL reachable
from your clients to also populate Gotify's `client::notification.bigImageUrl`
for the first image. Fetching that URL still requires credentials; some native
clients cannot send them. Dismissing a message retains its images. Deleting its
channel removes them. Uploads use temporary disk space and incremental SQLite
blob I/O, so a large attachment need not fit in the process heap.

### Incoming Discord webhooks

Open **User settings → Webhooks → New webhook**, enter a name, choose a channel
and optionally add an HTTP(S) avatar URL. Save and click **Copy URL**. Paste it
into a sender that accepts a custom Discord webhook URL. Each channel can have
multiple webhooks. The URL contains a secret; exclude it from proxy access logs.
The webhook path authenticates only this integration and does not require
`ROTIFY_ALLOW_URL_TOKENS`. Gotify query tokens remain disabled by default.
**Reset URL** revokes it immediately. Deleting the webhook keeps its messages.

```sh
read -rsp 'Webhook URL: ' HOOK
curl -fsS "$HOOK?wait=true" -H 'Content-Type: application/json' -d '{
  "username":"Backup robot",
  "content":"Daily snapshot ready.",
  "embeds":[{
    "title":"Nightly backup", "url":"https://example.org/report",
    "description":"**All volumes** saved.", "color":5763719,
    "fields":[{"name":"Size","value":"1.8 GB","inline":true},
              {"name":"Duration","value":"43 s","inline":true}],
    "footer":{"text":"storage-01"}, "timestamp":"2026-12-16T03:00:00Z"
  }]
}'

# A local image inside the card
curl -fsS "$HOOK" -F 'files[0]=@chart.png' \
  -F 'payload_json={"embeds":[{"image":{"url":"attachment://chart.png"}}]}'

# The same embed format via Gotify, with automatic notification preview text
curl -fsS http://127.0.0.1:8585/message -H 'X-Gotify-Key: APPLICATION_TOKEN' \
  -H 'Content-Type: application/json' \
  -d '{"extras":{"rotify::embeds":[{"title":"Nightly backup","color":5763719}]}}'
```

In a channel, click the **Embed editor** button next to the message box.
The editor previews cards with the same renderer as the inbox. Expand **Author**,
**Fields**, **Images** or **Footer and time** for more options. Use the arrows to
reorder cards and fields. For local images, select a file and enter the displayed
`attachment://filename` in an image or icon input. **Apply** returns the draft to
the composer, **Send** publishes to the open channel and **Copy JSON** exports the
Discord payload. Send any files separately as `files[0]`, `files[1]`, etc.

- `GET /api/webhooks/{id}/{token}` returns the webhook details. `POST` to that
  URL returns `204`, or a message object with `?wait=true`. `/api/v9/webhooks`
  and `/api/v10/webhooks` prefixes also work. `username` and `avatar_url`
  override the sender for one post. The configured channel determines priority.
- Append `/messages/{message_id}` for `GET`, `PATCH` or `DELETE`. Each URL can
  access only its own messages in its current channel. Omitted fields on PATCH
  are preserved. Send `embeds: []` to clear cards. If you supply `attachments`,
  include retained file IDs and the indexes of all new uploads. Delete moves
  the message to Trash. Edits and restorations do not issue new notifications.
- Use up to 2,000 characters of webhook content, 10 cards, 25 fields per card
  and 6,000 characters of combined embed text. Use PNG, JPEG, GIF or WebP
  (10 webhook files, four via Gotify or the editor, 8 MiB total). Stored file
  URLs are relative and require normal Rotify read credentials.
- Linked titles, author names and icons, fields, thumbnails, large images,
  footer icons, colors and timestamps are supported. Webhook content and
  embed descriptions support Markdown, `__underline__`, `||spoilers||` and
  timestamps like `<t:1700000000:R>`. Remote images load in the browser.
  Embed-only sends include a text preview for clients that ignore cards.
- Manage hooks using a browser session or Basic auth: `GET` or `POST`
  `/api/incoming-webhooks`, `PUT` or `DELETE` `/api/incoming-webhooks/{id}`,
  `GET …/{id}/url` and `POST …/{id}/rotate`. Create and update bodies use
  `{"name":"Monitor","appid":1,"avatar_url":""}`.

This is a subset of Discord's incoming webhook API. Guilds, threads, polls,
roles and bot interactions are outside its scope. No Discord account is needed.

### Decisions and webhooks

The following works with no webhook configuration. Choose a button in the
browser, or post `{"value":"approve"}` to `/api/messages/{id}/respond`.

```sh
curl http://127.0.0.1:8585/message -H 'X-Gotify-Key: APPLICATION_TOKEN' \
  -H 'Content-Type: application/json' -d '{
  "appid": 1, "message": "Deploy **build 42**?", "markdown": true,
  "fields": [{"name":"Environment","value":"staging"}],
  "actions": {
    "context":{"build":42},
    "buttons":[{"label":"Approve","value":"approve"},{"label":"Skip","value":"skip"}]
  }
}'
```

For server-side delivery, start Rotify with a JSON map of named destinations:

```sh
ROTIFY_WEBHOOKS='{"deploy":"http://127.0.0.1:9000/decisions"}' ./target/release/rotify
```

Add `"webhook":"deploy"` inside `actions` above, or select **deploy** under
**Send response to**. Only the names are exposed at `GET /api/webhooks`.
Any authenticated workspace member can trigger configured hooks.
Rotify POSTs JSON to the selected HTTP(S) URL without following redirects:

```json
{"eventId":"…","messageId":12,"appid":1,"label":"Approve","value":"approve","at":"2026-12-15T15:42:00.000Z","context":{"build":42}}
```

The first selection is saved transactionally. A second choice returns `409`.
`extras["rotify::response"]` records the choice and delivery status:
`recorded` (local only), `sending`, `delivered` (2xx), or `failed`. On failure
or interrupted delivery, click **Retry** or send the same value with
`"retry":true`. The receiver should deduplicate on the `Idempotency-Key`
header, which equals `eventId` and stays the same across retries. Two webhook
workers can send concurrently, with a 10-second network timeout.
Use up to eight buttons with distinct string values and 24 name/value fields.
Send `extras["rotify::actions"]` and `extras["rotify::fields"]` instead of
the top-level shortcuts when using a Gotify client library.

## Listen to one channel

Open **Channel settings → Integration → Create listener token**. Give this
`L…` token to an app that should receive messages from just this channel.
It can subscribe to `/stream`, read active messages via `GET /message` or
`GET /application/{id}/message`, and fetch this channel's attachments.
It cannot publish, dismiss, respond, change settings or list other channels.

```sh
# Read the latest ten messages, then try a live connection with websocat.
curl -H "X-Gotify-Key: $LISTENER_TOKEN" 'http://127.0.0.1:8585/message?limit=10'
websocat -H="X-Gotify-Key: $LISTENER_TOKEN" ws://127.0.0.1:8585/stream
```

Each new message arrives as one JSON frame. For reliable catch-up, subscribe
first, buffer live frames while fetching history, and deduplicate by message ID.
**Copy WebSocket URL** copies only the endpoint. Send the listener token
in a header when opening the connection. Use `wss://` over HTTPS.

Each channel supports one shared listener token. **Reset** replaces it;
**Revoke** removes it. Both disconnect existing listeners and leave the send
token intact. The equivalent management calls are `PUT` and `DELETE` on
`/api/channels/{id}/listener`. A regular Gotify client can also filter
`/stream?appid=1` and `/message?appid=1`, but still has workspace access.

## Gotify clients and iPhone

**User settings → Devices** creates or copies a **client** token.
Receivers can use `GET /current/user` and `/stream` with the client token in a header.
Use an **application** token to publish.

Rotify includes the iGotify mobile Assistant protocol. No additional container,
port or per-device socket is needed. For [iGotify](https://github.com/androidseb25/iGotify-Notification-Assistent/wiki):

1. Configure an HTTPS address reachable by the phone, e.g.
   `ROTIFY_PUBLIC_URL=https://notify.example.org`. Forward all routes to Rotify.
   A phone's `127.0.0.1` refers to the phone itself.
2. Choose **External Instance**. Enter `https://notify.example.org` for Gotify
   and `https://notify.example.org/igotify` for the Assistant. Sign in with
   your Rotify account. **Devices** also shows the Assistant URL.
3. If using **Local Instance**, sign in on the phone, then open **Devices →
   Pair a Local Instance manually** in Rotify. Choose the corresponding client
   and paste the SecNtfy token from iGotify. Revoking the client removes its
   pairing and queued notifications.

Rotify supports Assistant version discovery, automatic registration, logout,
custom-header acknowledgement and test pushes, including the `/api` path
prefix. Proxy credentials are unnecessary for in-process delivery and are not
stored. The separate Assistant's management UI is replaced by Rotify Devices.
Some iGotify versions require the [legacy URL option](#accounts-and-deployment)
for test pushes, custom headers or logout. With the default settings, send
the device key for `GET /Device/Test` or the active client key for
`POST /Device/CustomHeaders` and `DELETE /Device` in the `X-Gotify-Key` header.
Registration continues to use the JSON request body.

Push still relies on SecNtfy and Apple's APNs. For each paired client Rotify
fetches the device public key from `https://api.secntfy.app` and encrypts
the title, preview and icon descriptor (server, app ID, client token) using
the [SecNtfy protocol](https://github.com/SecNtfy/SecNtfy-PHP). The relay sees
the routing token, priority and sound metadata. A single worker drains a
SQLite outbox, retrying failures after 5 and 30 seconds; a lost acknowledgement
can cause a duplicate. `SECNTFY_SERVER_URL` overrides the trusted key and
delivery service. HTTP is accepted only on loopback for testing.
Local relay tests cover registration and encrypted payloads; delivery through
APNs to a physical iPhone remains unverified. Rich response buttons are a
Rotify web feature.

## Protocol scope

All 43 method/path pairs in the [Gotify 3.2.0 API specification](https://github.com/gotify/server/blob/v3.2.0/docs/spec.json)
are registered. This is route coverage, **not full compatibility**.

- Applications, icon upload/removal, token rotation, clients, user metadata,
  server info, health, messages, application-specific pages and `/stream` work.
  `/version` and `/gotifyinfo` report the protocol target, not a Gotify build.
- JSON, URL-encoded and multipart sends support `appid` or application token via
  `X-Gotify-Key` or `Authorization: Bearer …`. An application
  token permits only `POST /message` and overrides `appid`. For other endpoints
  use a client token, browser session or Basic auth.
- `POST /auth/local/login` accepts Basic auth and a form `name`, or a JSON
  `username` and `password`, and sets a browser cookie. Cookie-authenticated
  writes need a matching `Origin` or `X-Rotify: web`. `POST /auth/logout`
  revokes the session. `POST /current/user/password` takes `pass` and, unless
  using Basic auth, `current`. `POST /auth/reauth` with a JSON `password`
  confirms the current browser for another 15 minutes.
  `POST /client/{id}/elevate` only targets Gotify clients. Elevation never
  grants a client token device or user management access. OIDC routes return `501`. No plugin runtime:
  `/plugin` returns `[]` and plugin-specific operations return `404`.
- `GET /message` and `/application/{id}/message` return the newest entries
  first. `limit` is 1–200 (default 100). Follow `paging.next` for older entries;
  `since` is an exclusive upper ID bound. Large pages can end early.
- `DELETE /message/{id}`, `DELETE /application/{id}/message` and
  `DELETE /message` move one message, a channel's messages or all messages to Trash.
  `GET /api/trash` supports `appid`, `q`, `limit` and `since` and includes
  `trashedAt` on each message. `POST /api/trash/{id}/restore` restores one;
  `POST /api/trash/restore` restores the entire workspace's Trash.
- `POST /api/messages/{id}/dismiss` hides a message from the inbox.
  `POST /api/messages/{id}/restore` undoes a dismissal. Existing dismissals
  from earlier releases stay in channel history.
- Legacy `client::action.buttons` HTTP actions run in the browser on confirmation
  and are subject to CORS. Use `rotify::actions` for server-mediated decisions.
- Rotify extensions: `GET /api/channels`, `GET /api/history?appid=1&q=backup`,
  `POST /api/channels/1/read` with `{"id":42}`,
  and `/api/live` for the browser. External consumers should use `/stream` for
  message-only WebSocket events.
- `GET` or `POST /api/groups` lists or creates groups. Rename or delete them at
  `/api/groups/{id}` with `PUT` or `DELETE`. Use `{"name":"Servers"}` to create
  or rename. `PUT /api/channels/{id}/move` accepts `{"groupId":1,"before":2}`.
  Omit `before` to append, or use group `0` to ungroup a channel.

## Resources and checks

One Tokio event loop and a dedicated SQLite worker with a 128 KiB page cache
target. WAL, bounded job and broadcast queues, indexed pagination and 1 KiB
initial WebSocket read buffers keep history off the heap. Text requests are capped at 64 KiB
(1 MiB including multipart overhead for channel icons). Slow subscribers should
reconnect and fetch recent history. Back up a live database using SQLite's
backup facility rather than copying the main file without the WAL.

Run these commands from the repository root. The API tests use Python 3.10+
and disposable databases. The optional browser check needs Node.js 22.13+.

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo build --release --locked
python3 tests/smoke.py
python3 tests/auth.py
python3 tests/security.py
python3 tests/listeners.py
python3 tests/rich.py
python3 tests/discord.py
python3 tests/igotify.py # local mock relay, requires Python cryptography
python3 tests/memory.py  # Linux /proc, three fresh databases
```

For the browser check, install Playwright in a temporary directory:

```sh
tools=$(mktemp -d)
npm install --prefix "$tools" --no-save playwright@1.61.1
"$tools/node_modules/.bin/playwright" install chromium --only-shell
NODE_PATH="$tools/node_modules" node tests/browser.cjs
```

The smoke test uses a temporary database and loopback port, exercises the
published routes, checks actual WebSocket payloads and restarts the server
to check history persistence. `rich.py` tests image transfer and deletion,
decision persistence, event isolation and failed callback retries with a local
HTTP receiver. `discord.py` checks sender isolation, editing, attachment
replacement, shared history, revocation and embed limits. `memory.py` measures
only the server process, not the browser, receiver, system disk cache, or test driver.

### Measured footprint

Run `python3 -B tests/memory.py` with `ROTIFY_TEST_BIN` set to the
[profiled executable](#compact-linux-build) on the target host. The numbers
below are median process RSS in MiB from three fresh databases, measured
natively on a Raspberry Pi 5 (64-bit Linux, 16 KiB pages) and an x86-64
Linux laptop (4 KiB pages). The baseline is the compact v0.7.0 build on the
same machines. The profiled build is newer than the v0.7.0 release assets.

| Workload | Pi 5 baseline | Pi 5 profiled | x86-64 baseline | x86-64 profiled |
| --- | ---: | ---: | ---: | ---: |
| Idle after setup and two logins | 3.78 | 2.39 | 4.26 | 2.32 |
| Fetch inbox assets, account, channels, groups and history, open one live socket | 3.94 | 2.67 | 4.43 | 2.61 |
| 1,000 messages, 10 open sockets, periodic history reads | 4.00 | 2.88 | 4.51 | 2.87 |
| Add 10 PNG uploads, downloads and HTTP callbacks | 4.05 | 3.11 | 4.54 | 3.29 |
| Close sockets, load editor, send 100 large embeds and fetch history | 3.95 | 3.09 | 4.47 | 3.34 |
| Restart on the populated database and check health | 3.67 | 2.52 | 4.14 | 2.39 |

The first five samples are cumulative. RSS comes from `/proc/PID/smaps_rollup`;
the separate high-water mark (`VmHWM`) during sign-in reached 20.58 MiB on
the Pi and 21.29 MiB on x86-64. Idle RSS is not a container memory limit.
Compiler versions, page size, filesystem and which routes have been used can
all affect page residency.

The compact build statically links musl and SQLite. On Linux, Rotify asks
the kernel to disable transparent huge pages for this process so a mostly
unused worker stack doesn't occupy an entire 2 MiB page. The password
hash still uses Argon2id's 19 MiB workspace. RSS counts all resident code
pages, even pages shared with other programs. Compare PSS too on machines
already using glibc and SQLite.

#### Earlier x86-64 measurements

Historical results below use the earlier workload without the separate
connected-inbox or restart samples. Versions 0.3 onward include setup and
two subsequent sign-ins before the first idle sample.

| 0.7.0 workload | Compact RSS | Compact PSS | Anonymous |
| --- | ---: | ---: | ---: |
| Idle after setup and two logins | 4.13 | 4.12 | 0.82 |
| Load UI, 1,000 messages, 10 open WebSockets | 4.37 | 4.36 | 0.93 |
| Add 10 PNG uploads, downloads and outbound callbacks | 4.41 | 4.40 | 0.97 |
| Close sockets, load editor, send 100 large embeds and fetch history | 4.33 | 4.32 | 0.89 |

The static x86-64 executable was 4.91 MiB on disk. Peak RSS during password
hashing was 22.94 MiB. On the same machine, the standard 0.7.0 system build
measured 6.90 MiB RSS and 3.43 MiB PSS at idle; the unchanged 0.6.0 build
measured 6.56 MiB RSS and 2.88 MiB PSS. Historical runs follow.

| Cumulative workload | 0.1 RSS | 0.2 RSS | 0.3 RSS | 0.4 RSS | 0.5 RSS | 0.6 RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Fresh database, idle | 5.57 | 6.36 | 6.67 | 6.57 | 6.68 | 6.67 |
| Load UI, 1,000 × 512-byte messages, 10 WebSockets, periodic history reads | 6.19 | 7.07 | 7.31 | 7.16 | 7.19 | 7.19 |
| Add 10 PNG uploads and downloads (~1.03 MiB each), fields and 10 local HTTP callbacks | — | 7.73 | 7.61 | 7.32 | 7.36 | 7.40 |

RSS is sampled after each stage and includes shared code pages. Peak RSS was
25.32 MiB during password hashing in 0.6. Browser sessions and tokens avoid
repeated hashing. The benchmark uses loopback HTTP callbacks and no active iOS
devices. It does not measure outbound TLS or push delivery.
