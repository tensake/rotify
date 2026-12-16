"""Linux release measurements. Each run starts from a fresh database."""
from pathlib import Path
from statistics import median
import tempfile
from rich import png, receiver, upload
from smoke import BINARY, receive, server, websocket


def sample(pid):
    proc = Path("/proc") / str(pid)
    values = {}
    for name in ("smaps_rollup", "status"):
        for line in (proc / name).read_text().splitlines():
            key, _, value = line.partition(":")
            if key in ("Rss", "Pss", "Anonymous", "VmHWM"):
                values[key] = int(value.split()[0]) / 1024
    return values


def run(folder, hooks):
    with server(folder, ROTIFY_WEBHOOKS=hooks) as (host, call):
        # Repeated hashes can retain more memory than a single setup hash.
        for _ in range(2):
            call("POST","/auth/local/login",{"username":"admin","password":"smoke test password"})
            call.cookie = call.set_cookie.split(";")[0]
        data = {"idle": sample(call.pid)}
        for url in ("/", "/ui.js", "/ui.css", "/markdown.mjs", "/embeds.js",
                    "/current/user", "/api/channels", "/api/groups", "/api/history"):
            call("GET", url)
        with websocket(host, call.cookie, "/api/live"):
            data["inbox + 1 live WS"] = sample(call.pid)
        sockets = [websocket(host,call.cookie) for _ in range(10)]
        for i in range(1000):
            m = call("POST", "/message", {"appid": 1, "message": "x"*512})
            assert all(receive(s) == m for s in sockets)
            if i % 50 == 0:
                call("GET", "/api/history?appid=1&limit=50")
        data["1000 text + 10 WS"] = sample(call.pid)
        image = png(600)
        for _ in range(10):
            m = upload(call, [image])
            assert all(receive(s) == m for s in sockets)
            assert call("GET", m["extras"]["rotify::images"][0]) == image
            result = call("POST", f"/api/messages/{m['id']}/respond", {"value": "yes"})
            assert result["status"] == "delivered"
        call("GET", "/api/history?appid=1&limit=50")
        data["+ 10 images & hooks"] = sample(call.pid)
        for s in sockets:
            s.close()
        hook = call("POST", "/api/incoming-webhooks", {"name":"Monitor","appid":1})
        url = call("GET", f"/api/incoming-webhooks/{hook['id']}/url")["url"]
        call("GET", "/editor.js")
        body = {"embeds":[{"title":"Backup", "description":"x"*4000,
                           "fields":[{"name":"Status","value":"Complete","inline":True}]}]}
        for i in range(100):
            call("POST", url, body, status=204)
        call("GET", "/api/history?appid=1&limit=100")
        data["+ 100 Discord embeds, sockets closed"] = sample(call.pid)
    with server(folder, login=False, ROTIFY_WEBHOOKS=hooks) as (_, call):
        assert call("GET", "/health")["database"] == "green"
        data["restart + health check"] = sample(call.pid)
    return data


if __name__ == "__main__":
    print("Binary bytes:", BINARY.stat().st_size)
    runs = []
    with receiver() as (hooks, events):
        for _ in range(3):
            with tempfile.TemporaryDirectory() as wd:
                runs.append(run(wd, hooks))
        assert len(events) == 30
    for label, values in runs[0].items():
        print(label, {k: round(median(r[label][k] for r in runs), 2) for k in values}, "MiB")
