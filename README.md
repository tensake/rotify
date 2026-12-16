<p align="center">
  <img src="docs/rotify.svg" width="72" alt="">
</p>
<h1 align="center">Rotify</h1>
<p align="center">
  <strong>A self-hosted inbox for your servers, scripts and automations.</strong><br>
  Rust · SQLite · Gotify API · Discord webhooks · Private prototype
</p>
<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="docs/guide.md">Guide</a> ·
  <a href="docs/guide.md#protocol-scope">API compatibility</a> ·
  <a href="CHANGELOG.md">Changelog</a>
</p>

Send a backup report, watch a deployment or approve a release from one
inbox. Each application gets its own channel, so you can follow everything
live and still find last Tuesday's alert. The [profiled Linux build](#footprint)
used **under 3 MB of idle RAM** on a Raspberry Pi 5.

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/inbox.png">
  <img src="docs/preview.gif" alt="Rotify's inbox switches to the deploys channel, showing build results and a release approval with Deploy now and Hold release buttons.">
</picture>

## What you can do

- **Organize alerts.** Group channels, drag them into order and keep a separate
  read position for each person. Dismiss a message to keep it in history,
  or move it to searchable Trash and restore it later.
- **Receive Discord webhooks.** Create a [private URL](docs/guide.md#incoming-discord-webhooks)
  for each sender. Compose rich cards in the full-page embed editor, preview
  them as you type and copy the JSON for your automation.
- **Act on a message.** Include Markdown, images and structured fields.
  Buttons can save a decision locally or [send a webhook](docs/guide.md#decisions-and-webhooks)
  with a stable event ID for retries.
- **Connect another app.** Publish with a send-only token or give a
  [read-only listener](docs/guide.md#listen-to-one-channel) access to one channel
  over HTTP and WebSockets.
- **Take alerts with you.** Use a Gotify client or connect
  [iGotify](docs/guide.md#gotify-clients-and-iphone) to the built-in Assistant
  endpoint. No sidecar is required.

## Quick start

Install [stable Rust](https://rustup.rs/), a C toolchain, `pkg-config` and
SQLite 3.38+ with development headers. On Debian or Raspberry Pi OS, the
system packages are `build-essential pkg-config libsqlite3-dev`.

```sh
git clone https://github.com/tensake/rotify.git
cd rotify
cargo build --release --locked
./target/release/rotify
```

Open **[127.0.0.1:8585](http://127.0.0.1:8585)** and create the owner account.
Enter the one-time code from the private file named in the startup output.
For unattended startup, set `ROTIFY_ADMIN_PASSWORD` before the first launch.
The web UI is bundled in the executable. Rotify stores messages, images and
credentials in `rotify.db` in the working directory.

### Send your first notification

Open **general → Channel settings → Integration** and copy the application
token. In Bash, run:

```sh
read -rsp 'Application token: ' ROTIFY_TOKEN
curl -fsS http://127.0.0.1:8585/message \
  -H "X-Gotify-Key: $ROTIFY_TOKEN" \
  -F 'title=Nightly backup' \
  -F 'message=Snapshot saved. 1.8 GB transferred in 43 seconds.'
```

The message appears immediately in **general** and **All messages**.
For remote access, see [HTTPS and account setup](docs/guide.md#accounts-and-deployment).

## Footprint

One process serves the API, WebSockets and web UI. No separate database
server or JavaScript runtime is required. For small computers, use the
[compact Linux build](docs/guide.md#compact-linux-build) for x86-64 or ARM64.

| Profiled build · process RSS | Raspberry Pi 5 | Linux x86-64 |
| --- | ---: | ---: |
| Idle after sign-in | **2.39 MiB** | **2.32 MiB** |
| Inbox loaded, one live WebSocket | 2.67 MiB | 2.61 MiB |
| 1,000 messages and 10 open WebSockets | 2.88 MiB | 2.87 MiB |
| Plus image transfers and webhook deliveries | 3.11 MiB | 3.29 MiB |
| Plus 100 Discord embeds, sockets closed | 3.09 MiB | 3.34 MiB |

These are medians from three runs of the `--profile` build on `main`.
On the Pi, 2.39 MiB is about 2.51 MB. Allow extra RAM for traffic and
password hashing, which briefly peaked at 20.58 MiB on the Pi.
[Benchmark method and previous versions →](docs/guide.md#measured-footprint)

## Prototype status

Rotify is an independent implementation targeting the Gotify 3.2.0 API.
It's designed for **one shared workspace**. OIDC and plugin execution are
unsupported. Browser notifications require an open tab. iGotify's encrypted
relay flow has local test coverage; delivery to a physical iPhone via APNs
still needs verification.

See the [guide](docs/guide.md) for deployment, client setup, API differences
and [running the test suites](docs/guide.md#resources-and-checks).
