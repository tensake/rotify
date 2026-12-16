"""Regression checks for credential boundaries using isolated loopback servers."""
import base64
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile

from smoke import BINARY, server, websocket, receive

ADMIN = {"username": "admin", "password": "smoke test password"}
PUBLIC = "https://notify.example"


def basic(name, password):
    return "Basic " + base64.b64encode(f"{name}:{password}".encode()).decode()


def startup(folder):
    env = {k:v for k,v in os.environ.items() if not k.startswith("ROTIFY_")}
    result = subprocess.run([BINARY], cwd=folder, timeout=5,
                            env=dict(env, ROTIFY_BIND="127.0.0.1:0", ROTIFY_PUBLIC_URL=PUBLIC),
                            capture_output=True, text=True)
    assert result.returncode != 0 and "ROTIFY_ADMIN_PASSWORD" in result.stderr
    assert not list(Path(folder).glob(".rotify-setup-*"))
    with server(folder, login=False, ROTIFY_PUBLIC_URL=PUBLIC,
                ROTIFY_ADMIN_PASSWORD=ADMIN["password"]) as (_, call):
        assert not call("GET", "/api/setup")["setup"]
        call("POST", "/api/setup", ADMIN, 403)
        call("POST", "/auth/local/login", ADMIN)
        assert "Secure" in call.set_cookie.split("; ")


def client_permissions(folder):
    with server(folder) as (host, call):
        user = call("GET", "/current/user")
        device = call("POST", "/client", {"name":"Receiver"})
        path = f"/client/{device['id']}"
        call("POST", path+"/elevate", {"durationSeconds":900}, 204)
        call("POST", f"/client/{user['clientId']}/elevate", {"durationSeconds":900}, 403)
        listener = call("PUT", "/api/channels/1/listener")["token"]
        app = call("GET", "/application")[0]["token"]
        auth = {"Authorization":"Bearer "+device["token"], "Cookie":""}
        assert call("GET", "/current/user", **auth)["id"] == user["id"]
        for method, endpoint in [
            ("GET", "/client"), ("POST", "/client"), ("PUT", path), ("DELETE", path),
            ("POST", path+"/elevate"), ("GET", "/user"), ("POST", "/auth/reauth"),
            ("POST", "/application"), ("PUT", "/application/1/security"),
            ("PUT", "/api/channels/1/listener"), ("DELETE", "/api/channels/1/listener"),
        ]:
            call(method, endpoint, {"name":"Test","password":"test"}, 403, **auth)
        for endpoint in ("/api/channels", "/application"):
            channel = call("GET", endpoint, **auth)[0]
            assert "token" not in channel and "listenerToken" not in channel
        # Explicit URL credentials must not fall back to an active browser cookie.
        call("GET", "/message?token="+device["token"], status=400)
        call("POST", "/message?token="+app, {"message":"ignored"}, 400)
        call("GET", "/stream?token="+listener, status=400)
        assert call("GET", "/message", **auth)["messages"] == []
        with sqlite3.connect(Path(folder)/"smoke.db") as db:
            db.execute("UPDATE clients SET elevated=0")
        call("GET", "/client", status=403)
        call("GET", "/api/incoming-webhooks", status=403)
        call("POST", "/client", {"name":"Receiver 2"}, 403)
        call("GET", "/user", status=403)
        call("POST", "/auth/reauth", {"password":"wrong"}, 400)
        call("GET", "/client", status=403)
        call("POST", "/auth/reauth", {"password":ADMIN["password"]}, 204)
        assert device["token"] in [row.get("token") for row in call("GET", "/client")]
        assert call("GET", "/user")[0]["admin"]
    with server(folder, ROTIFY_ALLOW_URL_TOKENS="1") as (host, call):
        call.cookie = ""
        with websocket(host, "", "/stream?token="+listener) as ws:
            msg = call("POST", "/message?token="+app, {"message":"Compatibility"})
            assert receive(ws) == msg
        assert call("GET", "/message?token="+device["token"])["messages"] == [msg]


def revoke(folder):
    with server(folder) as (host, call):
        friend = {"name":"friend","pass":"friend-test-password","admin":False}
        uid = call("POST", "/user", friend)["id"]
        member = basic(friend["name"],friend["pass"])
        with websocket(host, "", authorization=member) as stream:
            call("POST", f"/user/{uid}", friend | {"pass":"updated-password"})
            assert not stream.recv(1)
        call("GET", "/current/user", status=401, Authorization=member)
        call("POST", "/auth/local/login", {"username":"friend","password":"updated-password"})
        cookie = call.set_cookie.split(";")[0]
        call("POST", "/application", {"name":"second"})
        for channel in call("GET", "/api/channels"):
            call("PUT", f"/api/channels/{channel['id']}/listener")
        before = call("GET", "/api/channels", Cookie=cookie)
        hook = call("POST", "/api/incoming-webhooks", {"name":"Monitor","appid":1})
        path = f"/api/incoming-webhooks/{hook['id']}/url"
        url = call("GET", path, Cookie=cookie)["url"]
        with websocket(host, "", authorization="Bearer "+before[0]["listenerToken"]) as stream:
            call("DELETE", f"/user/{uid}")
            assert not stream.recv(1)
        call("GET", "/current/user", Cookie=cookie, status=401)
        call("GET", url, status=404)
        assert call("GET", path)["url"] != url
        after = call("GET", "/api/channels")
        assert len(before) == len(after) == 2
        for old, new in zip(before, after):
            assert old["id"] == new["id"]
            for field in ("token", "listenerToken"):
                assert old[field] != new[field]
            call("POST", "/message", {"message":"revoked"}, 401, Authorization="Bearer "+old["token"])
            call("GET", "/message", status=401, Authorization="Bearer "+old["listenerToken"])
            msg = call("POST", "/message", {"message":"active"}, Authorization="Bearer "+new["token"])
            assert call("GET", "/message", Authorization="Bearer "+new["listenerToken"])["messages"] == [msg]
        with websocket(host, "", "/api/live", basic("admin",ADMIN["password"])) as stream:
            call("POST", "/current/user/password", {"current":ADMIN["password"], "pass":"updated-password"})
            assert not stream.recv(1)
        assert call("GET", "/current/user")["admin"]


def independent_limits(folder):
    with server(folder) as (_, call):
        call("POST", "/user", {"name":"other","pass":"test-other-password","admin":False})
        call.cookie = ""
        for _ in range(12):
            call("POST", "/auth/local/login", {"username":"other","password":"wrong"}, 401)
        call("GET", "/current/user", status=429, Authorization=basic("other","test-other-password"))
        assert call("POST", "/auth/local/login", ADMIN)["admin"]


def upgrade(folder):
    # Construct an initialized schema v3 database with an existing session.
    with server(folder) as (_, call):
        cookie = call.cookie
        device = call("POST", "/client", {"name":"Existing receiver"})
        assert call("GET", "/current/user")["elevatedUntil"]
    with sqlite3.connect(Path(folder)/"smoke.db") as db:
        db.execute("ALTER TABLE users DROP COLUMN auth_version")
        db.execute("PRAGMA user_version=3")
    with server(folder, login=False) as (_, call):
        call.cookie = cookie
        call("GET", "/current/user", status=401)
        assert call("GET", "/current/user", Authorization="Bearer "+device["token"])["admin"]
        call("POST", "/auth/local/login", ADMIN)
        assert "Secure" in call.set_cookie.split("; ")
        call.cookie = call.set_cookie.split(";")[0]
        assert len(call("GET", "/client")) == 2


if __name__ == "__main__":
    for check in (startup, client_permissions, revoke, independent_limits, upgrade):
        with tempfile.TemporaryDirectory() as tmp:
            check(tmp)
    print("Startup, client privileges, revocation, throttling and database upgrade passed.")
