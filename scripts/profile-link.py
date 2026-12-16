#!/usr/bin/env python3
"""Link the same objects twice, placing commonly used functions together."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tests"))
from rich import png, receiver, upload
from smoke import receive, server, websocket


def exercise(binary, trace, folder, stderr):
    # QEMU logs each translated block with its containing function name.
    # No instrumentation, emulator or profile is needed at runtime.
    command = [os.environ["ROTIFY_QEMU"], "-d", "in_asm", "-D", trace, binary]
    with receiver() as (hooks, _), server(
        folder, command=command, stderr=stderr, ROTIFY_WEBHOOKS=hooks
    ) as (host, call):
        call("POST", "/auth/local/login", {"username": "admin", "password": "smoke test password"})
        call.cookie = call.set_cookie.split(";")[0]
        for path in ("/health", "/", "/ui.js", "/ui.css", "/markdown.mjs", "/embeds.js",
                     "/current/user", "/api/channels", "/api/groups", "/api/history"):
            call("GET", path)
        with websocket(host, call.cookie, "/api/live") as ws, websocket(host, call.cookie) as stream:
            for _ in range(3):
                call("POST", "/message", {"appid": 1, "message": "Hello"})
                receive(ws)
                receive(stream)
            call("GET", "/api/history?appid=1&limit=50")
        hook = call("POST", "/api/incoming-webhooks", {"name": "Monitor", "appid": 1})
        url = call("GET", f"/api/incoming-webhooks/{hook['id']}/url")["url"]
        embed = {"title": "Done", "fields": [{"name": "Time", "value": "3s"}]}
        call("POST", url, {"embeds": [embed]}, status=204)
        call("GET", "/editor.js")
        message = upload(call, [png(16)])
        call("GET", message["extras"]["rotify::images"][0])
        call("POST", f"/api/messages/{message['id']}/respond", {"value": "yes"})


def link(args):
    # rustc supplies the host toolchain's rust-lld on PATH, including for
    # cross builds. Keep the training executable private until the final link.
    with tempfile.TemporaryDirectory() as folder:
        binary = Path(folder) / "training"
        trace = Path(folder) / "trace"
        order = Path(folder) / "order"
        training = args.copy()
        training[training.index("-o") + 1] = binary
        training.remove("--strip-all")
        subprocess.run(["rust-lld", *training], check=True)
        # A normal setup notice on linker stderr would become a rustc warning.
        with tempfile.TemporaryFile(mode="w+") as stderr:
            try:
                exercise(binary, trace, folder, stderr)
            except Exception:
                stderr.seek(0)
                print(stderr.read(), file=sys.stderr)
                raise
        with trace.open() as log:
            names = dict.fromkeys(line[4:].strip() for line in log if line.startswith("IN: "))
        if "sqlite3_step" not in names or not any("rotify" in name for name in names):
            raise RuntimeError("QEMU did not record the application and SQLite symbols")
        order.write_text("".join(name + "\n" for name in names if name))
        subprocess.run(["rust-lld", *args, f"--symbol-ordering-file={order}",
                        "--no-warn-symbol-ordering"], check=True)


if __name__ == "__main__":
    link(sys.argv[1:])
