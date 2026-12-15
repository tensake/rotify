"""Real HTTP/WebSocket checks against two launches of the same database."""
import base64
import sqlite3
import tempfile
from pathlib import Path
from smoke import server, websocket, receive, multipart


def test(folder):
    account = {"username":"tester", "password":"example-password-123"}
    with server(folder, login=False) as (host, call):
        for path in ["/message", "/api/history", "/application", "/client", "/current/user",
                     "/stream", "/api/live", "/api/profile/avatar", "/user", "/attachments/no"]:
            call("GET", path, status=401)
        call("POST","/message",{"appid":1,"message":"denied"},401)
        assert call("GET", "/api/setup")["setup"]
        code_file, = Path(folder).glob(".rotify-setup-*")
        assert not code_file.stat().st_mode & 0o077
        setup = dict(account, setupCode=code_file.read_text().strip())
        call("POST","/api/setup",account,403)
        call("POST","/api/setup",dict(account,setupCode="incorrect"),403)
        call("POST","/api/setup",dict(setup,password="short"),400)
        owner = call("POST","/api/setup",setup)
        assert not code_file.exists()
        assert owner["admin"] and owner["name"] == "tester"
        assert all(k in call.set_cookie for k in ["Secure","HttpOnly","SameSite=Strict","Max-Age=15552000"])
        first = call.set_cookie.split(";")[0]
        call("POST","/api/setup",setup,403)
        call("POST","/auth/local/login",dict(account,password="bad"),401)
        basic = "Basic " + base64.b64encode(b"tester:example-password-123").decode()
        call("POST","/auth/local/login","name=phone",Authorization=basic,
             **{"Content-Type":"application/x-www-form-urlencoded"})
        second = call.set_cookie.split(";")[0]
        assert first != second
        call.cookie = first
        call("POST","/client",{"name":"bad"},403,Cookie=first,Origin="https://other.example")
        user = call("PUT","/api/profile",{"displayName":"Hello World"})
        assert user["displayName"] == "Hello World" and user["name"] == "tester"
        png = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/lFQAAAAASUVORK5CYII=")
        user = call("POST","/api/profile/avatar",multipart("file",png,"avatar.png"),
                    **{"Content-Type":"multipart/form-data; boundary=boundary"})
        assert call("GET",user["avatar"]) == png
        assert all("token" not in c for c in call("GET","/client"))
        app = call("GET","/application")[0]
        call("GET","/message",status=403,Authorization="Bearer "+app["token"])
        device = call("POST","/client",{"name":"device"})
        token = device["token"]
        with websocket(host, "", authorization="Bearer "+token) as ws:
            m = call("POST","/message",{"appid":99,"message":"OK"},Cookie="",**{"X-Gotify-Key":app["token"]})
            assert receive(ws) == m and m["appid"] == app["id"]
            call("DELETE",f"/client/{device['id']}")
            assert not ws.recv(1)
        call("GET","/current/user",status=401,Authorization="Bearer "+token)
        call("POST","/user",{"name":"friend","pass":"friend-test-password","admin":False})
        call("POST","/auth/local/login",{"username":"friend","password":"friend-test-password"})
        friend = call.set_cookie.split(";")[0]
        call("GET","/user",status=403,Cookie=friend)
        assert len(call("GET","/client",Cookie=friend)) == 1
        call("GET",user["avatar"],status=404,Cookie=friend)
        call("POST","/api/channels/1/read",{"id":m["id"]})
        assert call("GET","/api/channels")[0]["unread"] == 0
        assert call("GET","/api/channels",Cookie=friend)[0]["unread"] == 1
    with sqlite3.connect(Path(folder)/"smoke.db") as db:
        assert db.execute("SELECT password_hash FROM users WHERE id=1").fetchone()[0].startswith("$argon2id$")
        db.execute("UPDATE clients SET seen=seen-86401 WHERE id=?", (owner["clientId"],))
    with server(folder,login=False) as (_,call):
        call.cookie = first
        assert call("GET","/current/user")["displayName"] == "Hello World"
        assert call.set_cookie.startswith(first+";")
        assert call("GET",user["avatar"]) == png
        call("DELETE","/api/profile/avatar")
        call("POST","/current/user/password",{"current":"nope","pass":"other-password-456"},400)
        call("POST","/current/user/password",{"current":account["password"],"pass":"other-password-456"})
        call("GET","/current/user",status=401,Cookie=second)
        call("POST","/auth/local/login",account,401)
        call("POST","/auth/logout")
        assert "Max-Age=0" in call.set_cookie
        call("GET","/current/user",status=401)
        call("POST","/auth/local/login",dict(account,password="other-password-456"))


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as wd:
        test(wd)
    print("Setup, access control, profiles, sessions, token revocation and password checks passed.")
