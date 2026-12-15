"""Exercise the rich notification flow with a local HTTP callback receiver."""
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
import struct
import tempfile
import threading
import zlib

from smoke import server, websocket, receive


def png(side):
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))

    image = b"".join(b"\x00" + os.urandom(side * 3) for _ in range(side))
    header = struct.pack(">IIBBBBB", side, side, 8, 2, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
            + chunk(b"IDAT", zlib.compress(image)) + chunk(b"IEND", b""))


@contextmanager
def receiver():
    events = []

    class Hook(BaseHTTPRequestHandler):
        def do_POST(self):
            data = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            assert self.headers["Idempotency-Key"] == data["eventId"]
            events.append(data)
            self.send_response(503 if self.path == "/retry" and len(events) == 1 else 204)
            self.end_headers()

        def log_message(self, *args):
            pass

    with HTTPServer(("127.0.0.1", 0), Hook) as http:
        thread = threading.Thread(target=http.serve_forever, daemon=True)
        thread.start()
        try:
            url = f"http://127.0.0.1:{http.server_port}"
            yield json.dumps({"deploy": url + "/ok", "flaky": url + "/retry"}), events
        finally:
            http.shutdown()
            thread.join()


BUTTONS = [{"label": "Ship", "value": "yes"}, {"label": "Cancel", "value": "no"}]


def upload(call, images, hook="deploy", appid=1, status=200):
    fields = {"appid": str(appid), "message": "## Release\n\n**Ready**?",
              "fields": json.dumps([{"name": "Build", "value": "42"}]), "markdown": "true",
              "actions": json.dumps({"webhook": hook, "context": {"job": 42}, "buttons": BUTTONS})}
    form = bytearray()
    for name, value in fields.items():
        form.extend(f'--img\r\nContent-Disposition: form-data; name="{name}"\r\n\r\n{value}\r\n'.encode())
    for image in images:
        form.extend(b'--img\r\nContent-Disposition: form-data; name="image"; filename="job.png"\r\n\r\n')
        form.extend(image)
        form.extend(b"\r\n")
    form.extend(b"--img--\r\n")
    return call("POST", "/message", form, status, **{"Content-Type": "multipart/form-data; boundary=img"})


def test(folder):
    with receiver() as (hooks, events):
        config = dict(ROTIFY_WEBHOOKS=hooks, ROTIFY_PUBLIC_URL="https://example.test")
        with server(folder, **config) as (host, call):
            assert call("GET", "/api/webhooks") == ["deploy", "flaky"]
            app = call("POST", "/application", {"name": "images"})
            aid = app["id"]
            images = [png(256), png(64)]
            upload(call, [b"<svg/>"], status=400)
            upload(call, images * 3, status=400)
            upload(call, images, "unknown", status=400)
            call("POST", "/message", {"appid": 1, "message": "x"*65537}, status=400)
            assert call("GET", "/message")["messages"] == []
            with websocket(host,call.cookie) as ws:
                m = upload(call, images, "flaky", aid)
                assert receive(ws) == m
            extras = m["extras"]
            paths = extras["rotify::images"]
            assert extras["client::notification"]["bigImageUrl"] == "https://example.test" + paths[0]
            assert extras["rotify::fields"][0]["value"] == "42"
            assert extras["client::display"]["contentType"] == "text/markdown"
            assert [call("GET", url) for url in paths] == images
            path = f"/api/messages/{m['id']}/respond"
            call("POST", path, {"value": "bogus"}, status=400)
            with websocket(host, call.cookie, "/api/live") as live, websocket(host,call.cookie) as legacy:
                r = call("POST", path, {"value": "yes"})
                assert receive(live)["response"]["status"] == "sending"
                assert receive(live) == {"type": "response", "id": m["id"], "response": r}
                ordinary = call("POST", "/message", {"appid": 1, "message": "ordinary"})
                assert receive(legacy) == ordinary
            assert r["status"] == "failed" and r["httpStatus"] == 503
            call("POST", path, {"value": "yes"}, status=409)
            call("POST", path, {"value": "no", "retry": True}, status=409)
            assert len(events) == 1
        with server(folder, **config) as (_, call):
            r = call("POST", path, {"value": "yes", "retry": True})
            assert r["status"] == "delivered" and r["httpStatus"] == 204
            call("POST", path, {"value": "yes", "retry": True}, status=409)
            assert events[0] == events[1] and events[0]["context"] == {"job": 42}
            call("DELETE", f"/message/{m['id']}")
            assert not call("GET", f"/api/history?appid={aid}")["messages"]
            assert call("GET", f"/api/trash?appid={aid}")["messages"][0]["extras"]["rotify::response"] == r
            call("POST", path, {"value":"yes"}, status=404)
            assert [call("GET", url) for url in paths] == images
            call("POST", f"/api/trash/{m['id']}/restore")
            assert call("GET", f"/api/history?appid={aid}")["messages"][0]["extras"]["rotify::response"] == r
            assert call("GET", paths[0]) == images[0]
            call("DELETE", f"/application/{aid}")
            call("GET", paths[0], status=404)
            local = call("POST", "/message", {"appid": 1, "message": "OK?", "actions": {"buttons": BUTTONS}})
            path = f"/api/messages/{local['id']}/respond"
            assert call("POST", path, {"value": "no"})["status"] == "recorded"
            call("POST", path, {"value": "yes"}, status=409)
            assert len(events) == 2


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder:
        test(folder)
    print("Images, structured extras, callbacks, retry and persistence checks passed.")
