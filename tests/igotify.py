"""Exercise the Assistant against a disposable local SecNtfy relay."""
import base64
import json
import queue
import sqlite3
from pathlib import Path
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, HTTPServer

from cryptography.hazmat.primitives import serialization as ser
from cryptography.hazmat.primitives.asymmetric import padding, rsa
from smoke import server

key = rsa.generate_private_key(public_exponent=65537, key_size=2048)
device = "NTFY-DEVICE-" + "d" * 64
messages = queue.Queue()


class Relay(BaseHTTPRequestHandler):
    fail = False
    fmt = ser.PublicFormat.PKCS1

    def response(self, **data):
        assert self.headers["X-NTFYME-DEVICE-KEY"] == device
        self.send_response(200)
        self.end_headers()
        self.wfile.write(json.dumps({"Status": 200, **data}).encode())

    def do_GET(self):
        assert self.path == "/Message/Device"
        der = key.public_key().public_bytes(ser.Encoding.DER, self.fmt)
        self.response(Token=base64.b64encode(der).decode())

    def do_POST(self):
        assert self.path == "/Message"
        body = json.loads(self.rfile.read(int(self.headers["content-length"])))
        for field in ("title", "body", "image"):
            body[field] = key.decrypt(base64.b64decode(body[field]), padding.PKCS1v15()).decode()
        self.response(Status=503 if self.fail else 201)
        messages.put(body)


with HTTPServer(("127.0.0.1", 0), Relay) as relay, tempfile.TemporaryDirectory() as folder:
    threading.Thread(target=relay.serve_forever, daemon=True).start()
    config = dict(SECNTFY_SERVER_URL=f"http://127.0.0.1:{relay.server_port}", ROTIFY_PUBLIC_URL="https://rotify.example")
    with server(folder, **config) as (_, call):
        client = call("POST", "/client", {"name": "iPhone"})
        token = client["token"]
        app = call("GET", "/application")[0]
        hook = call("POST", "/api/incoming-webhooks", {"name":"Monitor","appid":app["id"]})
        url = call("GET", f"/api/incoming-webhooks/{hook['id']}/url")["url"]
        assert url.startswith("https://rotify.example/api/webhooks/")
        hook_path = url.removeprefix("https://rotify.example")
        call.cookie = ""
        for path in ("/igotify/version","/api/Version","/igotify/api/version"):
            assert call("GET", path) == call("GET", "/Version")
        reg = dict(ClientToken=token, DeviceToken=device, GotifyUrl="https://rotify.example/")
        for wrong in ({"ClientToken": app["token"]}, {"GotifyUrl": "https://wrong.example"}, {"DeviceToken": "bad"}):
            assert not call("POST", "/igotify/Device", reg | wrong)["Successful"]
        for endpoint in ("/igotify/Device", "/device", "/igotify/api/device"):
            assert call("POST", endpoint, reg)["Successful"]
        assert call("POST", "/igotify/Device/CustomHeaders", b'[{"Key":"foo","Value":"bar"}]',
                    **{"Content-Type":"application/json", "X-Gotify-Key":token})["Successful"]
        call("GET", "/igotify/Device/Test/"+device, status=404, Authorization="Bearer "+token)
        call("GET", "/igotify/Device/Test",Authorization="Bearer "+device)
        assert messages.get(timeout=3)["body"] == "Test Notification"
        sent = call("POST", hook_path+"?wait=true", {"embeds":[{"title":"Backup complete"}]})
        assert messages.get(timeout=3)["body"] == "Backup complete"
        call("PATCH", hook_path+"/messages/"+sent["id"], {"content":"New details"})
        Relay.fmt = ser.PublicFormat.SubjectPublicKeyInfo
        Relay.fail = True
        call("POST", "/message", {"title":"🌧" * 80, "message":"☀" * 200, "priority":10},Authorization="Bearer "+app["token"])
        first = messages.get(timeout=3)
        assert first["image"] == f"https://rotify.example$$$1$$${token}"
        assert first["title"] == "🌧"*60+"..." and first["body"] == "☀"*80+"..."
        assert first["notification"]["critical"] and first["notification"]["priority"] == 10
    Relay.fail = False
    with server(folder, **config) as (_, call):
        assert any(c.get("iGotify") for c in call("GET", "/client"))
        assert messages.get(timeout=9) == first
        call("DELETE", "/igotify/Device?token="+token,status=400)
        with sqlite3.connect(Path(folder)/"smoke.db") as db:
            db.execute("UPDATE clients SET ttl=1,seen=unixepoch()-10 WHERE id=?", (client["id"],))
        assert not call("DELETE","/igotify/Device",Authorization="Bearer "+token)["Successful"]
        with sqlite3.connect(Path(folder)/"smoke.db") as db:
            assert db.execute("SELECT count(*) FROM ios_devices").fetchone() == (1,)
            db.execute("UPDATE clients SET ttl=0 WHERE id=?", (client["id"],))
        assert call("DELETE", "/igotify/Device",Authorization="Bearer "+token)["Successful"]
        call("GET", "/Device/Test",status=404,Authorization="Bearer "+device)
        assert call("POST", "/igotify/device", reg)["Successful"]
    with server(folder, ROTIFY_ALLOW_URL_TOKENS="1", **config) as (_, call):
        call("GET", "/igotify/Device/Test/"+device)
        assert messages.get(timeout=3)["body"] == "Test Notification"
        assert call("DELETE", "/igotify/Device?token="+token)["Successful"]
        assert call("POST", "/igotify/device", reg)["Successful"]
        call("DELETE", f"/client/{client['id']}")
        call("GET", "/Device/Test",status=404,Authorization="Bearer "+device)
        assert not call("POST", "/Device", reg)["Successful"]
    relay.shutdown()
    print("Registration, test push, encrypted payloads, retry after restart and revocation passed.")
