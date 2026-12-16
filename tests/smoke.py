"""Run after cargo build --release. Uses a disposable database and loopback port."""
import base64
import http.client
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
from contextlib import contextmanager
from urllib.parse import urlencode

ROOT = Path(__file__).resolve().parents[1]
BINARY = Path(os.environ.get("ROTIFY_TEST_BIN", ROOT / "target/release/rotify")).resolve()


@contextmanager
def server(folder, login=True, *, command=None, stderr=None, **config):
    env = {k:v for k,v in os.environ.items() if not k.startswith("ROTIFY_") and k != "SECNTFY_SERVER_URL"}
    if login and "ROTIFY_PUBLIC_URL" in config:
        config.setdefault("ROTIFY_ADMIN_PASSWORD", "smoke test password")
    proc = subprocess.Popen(
        command or [BINARY], cwd=folder, stdout=subprocess.PIPE, stderr=stderr,
        env=dict(env, ROTIFY_BIND="127.0.0.1:0", ROTIFY_DB="smoke.db", **config), text=True
    )
    try:
        host = proc.stdout.readline().split()[1].removeprefix("http://")
        conn = http.client.HTTPConnection(host, timeout=4)

        def call(method, path, body=None, status=200, **headers):
            if call.cookie and "Cookie" not in headers:
                headers["Cookie"] = call.cookie
                headers["Origin"] = "http://" + host
            if isinstance(body, dict):
                headers["Content-Type"] = "application/json"
                body = json.dumps(body)
            conn.request(method, path, body, headers)
            res = conn.getresponse()
            call.set_cookie = res.getheader("Set-Cookie")
            data = res.read()
            if res.status >= 400:
                conn.close()
            assert res.status == status, (method, path, res.status, data[:200])
            if res.getheader("Content-Type", "").startswith("application/json"):
                return json.loads(data)
            return data

        call.pid = proc.pid
        call.cookie = ""
        if login:
            endpoint = "/api/setup" if call("GET", "/api/setup")["setup"] else "/auth/local/login"
            data = {"username": "admin", "password": "smoke test password"}
            if endpoint == "/api/setup":
                data["setupCode"] = next(Path(folder).glob(".rotify-setup-*")).read_text().strip()
            call("POST", endpoint, data)
            call.cookie = call.set_cookie.split(";")[0]
        yield host, call
        conn.close()
    finally:
        proc.terminate()
        proc.wait(timeout=5)


def multipart(name, data, filename=""):
    field = f'--boundary\r\nContent-Disposition: form-data; name="{name}"'
    if filename:
        field += f'; filename="{filename}"'
    return (field + "\r\n\r\n").encode() + data + b"\r\n--boundary--\r\n"


def websocket(host, cookie, path="/stream", authorization=None):
    s = socket.create_connection(("127.0.0.1", int(host.split(":")[1])), timeout=4)
    key = base64.b64encode(os.urandom(16)).decode()
    auth = f"Authorization: {authorization}\r\n" if authorization else ""
    s.sendall((f"GET {path} HTTP/1.1\r\nHost: {host}\r\nCookie: {cookie}\r\n"
               f"{auth}Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\n"
               "Sec-WebSocket-Version: 13\r\n\r\n").encode())
    assert b"101 Switching" in s.recv(1024)
    return s


def receive(s):
    frame, size = s.recv(2, socket.MSG_WAITALL)
    assert frame == 0x81
    if size in (126, 127):
        size = int.from_bytes(s.recv(2 if size == 126 else 8, socket.MSG_WAITALL), "big")
    return json.loads(s.recv(size, socket.MSG_WAITALL))


def test(folder):
    with server(folder) as (host, call):
        assert call("GET", "/health")["database"] == "green"
        assert call("GET", "/gotifyinfo")["version"] == call("GET", "/version")["version"]
        assert call("GET", "/current/user")["id"] == 1
        assert call("POST", "/application", {}, status=400)["errorCode"] == 400
        assert call("GET", "/message?limit=no", status=400)["error"] == "Bad Request"
        assert call("GET", "/plugin") == []
        for method, path in [("GET","config"),("POST","config"),("POST","enable"),
                             ("POST","disable"),("GET","display")]:
            call(method, "/plugin/1/" + path, status=404)
        for method, path in [("GET","auth/oidc/callback"),("GET","auth/oidc/login"),
                             ("GET","auth/oidc/elevate"),("POST","auth/oidc/elevate"),
                             ("POST","auth/oidc/external/authorize"),("POST","auth/oidc/external/token")]:
            call(method, "/" + path, status=501)
        user = call("POST", "/user", {"name":"second","admin":False,"pass":"another test password"})
        upath = f"/user/{user['id']}"
        assert "pass" not in user and user in call("GET","/user")
        assert call("GET", upath) == user
        assert call("POST", upath, {"name":"renamed","admin":True})["admin"]
        call("DELETE", upath)
        client = call("POST", "/client", {"name":"phone"})
        cpath = f"/client/{client['id']}"
        assert client in call("GET","/client")
        call("POST", cpath+"/elevate", {"durationSeconds":900}, status=204)
        assert "token" not in call("PUT", cpath, {"name":"tablet"})
        call("DELETE", cpath)

        app = call("POST","/application",{"name":"deploys","defaultPriority":6})
        aid = app["id"]
        path = f"/application/{aid}"
        assert app in call("GET","/application")
        assert call("PUT", path, {"name":"deployments"})["defaultPriority"] == 6
        form = {"Content-Type":"multipart/form-data; boundary=boundary"}
        png = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/lFQAAAAASUVORK5CYII=")
        icon = call("POST", path+"/image", multipart("file",png,"pic.png"), **form)
        assert call("GET","/"+icon["image"]) == png
        call("DELETE",path+"/image")
        call("GET","/"+icon["image"],status=404)
        token = call("PUT",path+"/security",{"regenerateToken":True})["regenerateToken"]["token"]
        assert token != app["token"]
        call("POST","/message",{"message":"stale"},status=401,Authorization="Bearer "+app["token"])
        with websocket(host, call.cookie) as ws:
            call("POST","/message",{"appid":1,"message":"unrelated"})
            assert receive(ws)["appid"] == 1
            data = {"appid":1,"message":"**test**","extras":{"demo::id":{"a":1}}}
            first = call("POST","/message",data,Authorization="Bearer "+token)
            assert first["appid"] == aid and first["priority"] == 6
            assert first["extras"] == data["extras"] and receive(ws) == first
            second = call("POST","/message",urlencode({"message":"hello & hi","priority":0}),
                          **{"Content-Type":"application/x-www-form-urlencoded","X-Gotify-Key":token})
            assert second["priority"] == 0 and second["message"] == "hello & hi"
            assert receive(ws) == second
            third = call("POST","/message",multipart("message",b"three"),Authorization="Bearer "+token,**form)
            assert receive(ws) == third
        page = call("GET",path+"/message?limit=2")
        assert page["messages"] == [third,second]
        assert call("GET",page["paging"]["next"])["messages"] == [first]
        call("GET","/message?limit=0",status=400)
        call("POST",f"/api/channels/{aid}/read",{"id":second["id"]})
        call("POST",f"/api/channels/{aid}/read",{"id":first["id"]})
        assert next(a for a in call("GET","/api/channels") if a["id"]==aid)["unread"]==1
        group = call("POST", "/api/groups", {"name":"Servers"})
        move = f"/api/channels/{aid}/move"
        call("PUT", move, {"groupId":group["id"]})
        # A stale drop target must not ungroup the channel or change its key.
        call("PUT", move, {"groupId":0, "before":999}, status=400)
        call("PUT", f"/api/groups/{group['id']}", {"name":"Hosts"})
        call("DELETE",f"/message/{third['id']}")
        assert call("GET",path+"/message")["messages"]==[second,first]
    with server(folder) as (_, call):
        assert call("GET", "/api/groups") == [dict(group, name="Hosts")]
        def channel():
            return next(a for a in call("GET","/api/channels") if a["id"]==aid)
        assert channel()["groupId"] == group["id"]
        call("DELETE", f"/api/groups/{group['id']}")
        assert channel()["groupId"] == 0 and channel()["token"] == token
        assert channel()["unread"] == 0
        assert call("GET",f"/api/history?appid={aid}")["messages"] == [second,first]
        trashed = call("GET","/api/trash?q=THREE")["messages"]
        assert len(trashed)==1 and trashed[0].pop("trashedAt").endswith("Z") and trashed[0]==third
        call("POST",f"/api/messages/{third['id']}/restore",status=404)
        call("POST",f"/api/trash/{third['id']}/restore")
        assert channel()["unread"] == 1
        assert call("GET",path+"/message")["messages"][0] == third
        call("POST",f"/api/messages/{second['id']}/dismiss")
        assert call("GET",path+"/message")["messages"] == [third,first]
        call("DELETE",path+"/message")
        assert call("GET","/message")["paging"]["size"] == 1
        page = call("GET",f"/api/trash?appid={aid}&limit=1")
        assert page["messages"][0]["id"] == third["id"]
        assert call("GET",page["paging"]["next"])["messages"][0]["dismissed"]
        call("DELETE","/message")
        assert not call("GET","/message")["messages"]
        assert not call("GET","/api/history")["messages"]
        assert len(call("GET","/api/trash")["messages"]) == 4
        call("POST","/api/trash/restore")
        assert not call("GET","/api/trash")["messages"]
        assert call("GET",path+"/message")["messages"] == [third,first]
        assert len(call("GET","/api/history")["messages"]) == 4
        call("POST",f"/api/messages/{second['id']}/restore")
        assert call("GET",path+"/message")["messages"] == [third,second,first]
        call("DELETE",path)
        assert len(call("GET","/api/history")["messages"]) == 1


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        test(tmp)
    print("Rotify API, WebSocket and restart checks passed.")
