"""Discord compatibility, credential boundaries and the shared Gotify timeline."""
import json
import tempfile
from rich import png
from smoke import receive, server, websocket

HOOKS = "/api/incoming-webhooks"
EMBED = {
    "title":"Nightly report", "description":"**Finished**", "url":"https://example.org/report",
    "author":{"name":"Admin","icon_url":"https://example.org/a.png","url":"https://example.org"},
    "footer":{"text":"Rotify","icon_url":"https://example.org/b.png"},
    "fields":[{"name":"Duration","value":"42 seconds","inline":True}],
    "color":0, "timestamp":"2026-12-15T12:34:56Z",
    "image":{"url":"https://example.org/report.png"}, "thumbnail":{"url":"https://example.org/t.jpg"},
}


def test(folder):
    with server(folder) as (host, call):
        app = call("POST","/application",{"name":"builds","defaultPriority":6})
        def create(name):
            h = call("POST",HOOKS,{"name":name,"appid":app["id"],"avatar_url":"https://example.org/avatar.png"})
            path = f"{HOOKS}/{h['id']}"
            return path, call("GET",path+"/url")["url"]
        path, url = create("Backups")
        _, other = create("Other")
        assert len(call("GET",HOOKS)) == 2
        assert "token" not in call("GET",HOOKS)[0]
        client = call("POST","/client",{"name":"Reader"})
        for token in (app["token"],client["token"]):
            call("GET",path+"/url",status=403,**{"X-Gotify-Key":token})
        call("GET",HOOKS,status=401,Cookie="")
        assert call("GET",url,Cookie="")["name"] == "Backups"
        assert call("GET",url+"wrong",status=404)["code"] == 10015
        with websocket(host,call.cookie) as ws:
            data = {"username":"NAS","avatar_url":"https://example.org/nas.png","embeds":[EMBED],
                    "appid":1,"extras":{"rotify::actions":{}}}
            result = call("POST",url+"?wait=true",data,Cookie="")
            msg = receive(ws)
            assert msg["appid"] == app["id"] and msg["priority"] == 6
            assert msg["message"] == EMBED["title"] and msg["extras"]["rotify::fallback"]
            assert "rotify::actions" not in msg["extras"]
            assert url.split("/")[-1] not in json.dumps(msg)
            assert result["author"]["username"] == "NAS" and result["content"] == ""
            assert result["embeds"] == [dict(EMBED,type="rich")]
            assert result["id"] == str(msg["id"])
            mid = "/messages/"+result["id"]
            assert call("GET",url+mid) == result
            assert call("GET","/api/history?q=duration")["messages"] == [msg]
            for method in ("GET","DELETE","PATCH"):
                assert call(method,other+mid,{"content":"wrong"},status=404)["code"] == 10008
            updated = call("PATCH",url+mid,{"content":"Success"})
            assert updated["edited_timestamp"] and updated["embeds"] == result["embeds"]
            assert call("PATCH",url+mid,{"embeds":[]})["content"] == "Success"
            call("PATCH",url+mid,{"content":None},status=400)
            assert call("GET",url+mid)["content"] == "Success"
            call("POST",url.replace("/api/","/api/v10/"),{"content":"second"},status=204,Cookie="")
            assert receive(ws)["message"] == "second"  # no repeat pushes on edits
            fake = call("POST","/message",{"extras":{"rotify::embeds":[EMBED],
                "rotify::sender":result["author"]}},**{"X-Gotify-Key":app["token"]})
            assert receive(ws) == fake and "rotify::sender" not in fake["extras"]
            call("GET",url+f"/messages/{fake['id']}",status=404)
        for embeds in ([{}],[{"title":"x"*257}],[{"description":"a"*3001}]*2,
                       [{"title":"test"}]*11,[{"fields":EMBED["fields"]*26}],
                       [{"image":{"url":"attachment://missing.png"}}],
                       [{"title":"oops","url":"javascript:foo"}],[{"title":"x","color":16777216}]):
            assert call("POST",url,{"embeds":embeds},status=400)["code"] == 50035
            call("POST","/message",{"appid":1,"message":"x","extras":{"rotify::embeds":embeds}},status=400)
        call("POST",url,{"content":"🎵"*1001},status=400)
        call("POST",url,{"content":"x"*65536},status=400)
        img = png(30)
        body = {"embeds":[{"image":{"url":"attachment://one.png"}}],"attachments":[{"id":0,"filename":"one.png"}]}
        parts = (b'--b\r\nContent-Disposition: form-data; name="files[0]"; filename="x.png"\r\n\r\n'+img+
                 b'\r\n--b\r\nContent-Disposition: form-data; name="payload_json"\r\n\r\n'+json.dumps(body).encode()+b'\r\n--b--\r\n')
        upload = call("POST",url+"?wait=1",parts,**{"Content-Type":"multipart/form-data; boundary=b"})
        file = upload["attachments"][0]
        assert call("GET",file["url"]) == img
        target = url+"/messages/"+upload["id"]
        call("PATCH",target,{"attachments":[]},status=400)
        assert call("GET",file["url"]) == img
        assert call("PATCH",target,{"attachments":[file]})["attachments"] == [file]
        replaced = call("PATCH",target,parts,**{"Content-Type":"multipart/form-data; boundary=b"})
        call("GET",file["url"],status=404)
        file = replaced["attachments"][0]
        assert call("GET",file["url"]) == img
        call("PATCH",target,{"attachments":[],"embeds":[],"content":"replaced"})
        call("GET",file["url"],status=404)
    with server(folder) as (_,call):
        assert call("GET",url+mid)["author"]["username"] == "NAS"
        call("DELETE",url+mid,status=204)
        call("GET",url+mid,status=404)
        call("POST","/api/trash/"+result["id"]+"/restore")
        assert call("GET",url+mid)["content"] == "Success"
        call("POST",path+"/rotate")
        call("POST",url,{"content":"old"},status=404)
        new = call("GET",path+"/url")["url"]
        call("PUT",path,{"name":"Moved","appid":1})
        call("GET",new+mid,status=404)
        assert call("POST",new+"?wait=true",{"content":"new"})["channel_id"] == "1"
        call("DELETE",path)
        call("GET",new,status=404)
        assert call("GET","/api/history?q=success")["messages"][0]["id"] == msg["id"]
        call("DELETE",f"/application/{app['id']}")
        assert call("GET",HOOKS) == []


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder:
        test(folder)
    print("Discord webhooks, shared embeds, uploads, rotation and persistence passed.")
