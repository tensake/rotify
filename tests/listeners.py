"""Verify channel isolation, catch-up, rotation and active socket revocation."""
import tempfile
from smoke import server, websocket, receive, multipart
from rich import png


def test(folder):
    endpoint = "/api/channels/1/listener"
    with server(folder) as (host, call):
        other = call("POST", "/application", {"name":"second"})["id"]
        token = call("PUT", endpoint)["token"]
        key = {"X-Gotify-Key": token}
        assert call("GET","/api/channels")[0]["listenerToken"] == token
        for path in ("/application","/client","/api/live","/api/history","/api/trash","/api/channels",
                     f"/application/{other}/message", f"/message?appid={other}"):
            call("GET",path,status=403,**key)
        call("GET",f"/stream?appid={other}",status=403,**key,**{
            "Connection":"Upgrade","Upgrade":"websocket","Sec-WebSocket-Version":"13",
            "Sec-WebSocket-Key":"dGhlIHNhbXBsZSBub25jZQ=="})
        call("POST","/message",{"appid":1,"message":"denied"},403,**key)
        call("DELETE","/message",status=403,**key)
        call("PUT",endpoint,status=403,**key)
        with websocket(host,"",authorization="Bearer "+token) as ws, websocket(host,call.cookie,f"/stream?appid={other}") as filtered:
            other_msg = call("POST","/message",{"appid":other,"message":"private"})
            first = call("POST","/message",{"appid":1,"message":"first"})
            assert receive(ws) == first
            assert receive(filtered) == other_msg
            last = call("POST","/message",{"appid":other,"message":"last"})
            assert receive(filtered) == last
            token = call("PUT",endpoint)["token"]
            assert not ws.recv(1)
        call("GET","/stream",status=401,**key)
        call("GET","/message",status=401,**key)
    with server(folder) as (host,call):
        key = {"Authorization":"Bearer "+token}
        assert call("GET","/message",**key)["messages"] == [first]
        assert call("GET","/application/1/message",**key)["messages"] == [first]
        for appid in (other,1):
            data = png(10)
            result = call("POST",f"/message?appid={appid}",multipart("image",data,"image.png"),
                          **{"Content-Type":"multipart/form-data; boundary=boundary"})
            path = result["extras"]["rotify::images"][0]
            if appid == other:
                call("GET",path,status=404,**key)
            else:
                assert call("GET",path,**key) == data
                call("DELETE",f"/message/{result['id']}")
                call("GET",path,status=404,**key)
                assert call("GET","/message",**key)["messages"] == [first]
                call("POST",f"/api/trash/{result['id']}/restore")
                assert call("GET",path,**key) == data
        with websocket(host,"",authorization="Bearer "+token) as ws:
            call("DELETE",endpoint)
            assert not ws.recv(1)
        call("GET","/message",status=401,**key)
        token = call("PUT",endpoint)["token"]
        with websocket(host,"",authorization="Bearer "+token) as ws:
            call("DELETE","/application/1")
            assert not ws.recv(1)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder:
        test(folder)
    print("Channel streams, read-only permissions, attachments, rotation and revocation passed.")
