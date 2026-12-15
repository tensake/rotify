//! iGotify's mobile Assistant endpoints. Delivery uses the local message
//! transaction, so no per-device WebSocket, proxy headers or HTTP login.
use crate::auth::{allow_url_tokens, token_header};
use crate::db::{Db, Error, Result, bad};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, StatusCode, Uri, header},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use rsa::{
    Pkcs1v15Encrypt, RsaPublicKey, pkcs1::DecodeRsaPublicKey, pkcs8::DecodePublicKey,
    rand_core::OsRng, traits::PublicKeyParts,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{io::Read, sync::OnceLock, time::Duration};
use tokio::sync::{Notify, Semaphore};

static RELAY: OnceLock<String> = OnceLock::new();
static READY: Notify = Notify::const_new();
static TEST_SLOT: Semaphore = Semaphore::const_new(1);

pub fn routes() -> Router<Db> {
    let devices = Router::new()
        .route("/Device", post(register).delete(unregister))
        .route("/device", post(register).delete(unregister))
        .route("/Device/Test", get(test_header))
        .route("/device/test", get(test_header))
        .route("/Device/CustomHeaders", post(custom_header))
        .route("/device/customheaders", post(custom_header))
        .route("/device/customHeaders", post(custom_header))
        .route("/Version", get(version));
    let devices = if allow_url_tokens() {
        devices
            .route("/Device/Test/{token}", get(test))
            .route("/device/test/{token}", get(test))
            .route("/Device/CustomHeaders/{token}", post(headers))
            .route("/device/customheaders/{token}", post(headers))
            .route("/device/customHeaders/{token}", post(headers))
    } else {
        devices
    };
    let assistant = devices.clone().route("/version", get(version));
    devices
        .nest("/api", assistant.clone())
        .nest("/igotify/api", assistant.clone())
        .nest("/igotify", assistant)
        .layer(DefaultBodyLimit::max(16384))
}
async fn version() -> Json<Value> {
    Json(
        json!({"version":"1.6.1.1","commit":concat!("rotify-",env!("CARGO_PKG_VERSION")),
        "buildDate":"2026-12-15T00:00:00"}),
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Registration {
    #[serde(alias = "ClientToken", alias = "clienttoken")]
    client_token: String,
    #[serde(alias = "DeviceToken", alias = "devicetoken")]
    device_token: String,
    #[serde(
        alias = "GotifyUrl",
        alias = "GotifyURL",
        alias = "gotifyURL",
        alias = "gotifyurl"
    )]
    gotify_url: String,
}
fn answer(success: bool, message: &str) -> Json<Value> {
    Json(json!({"Successful":success,"Message":message}))
}
async fn register(
    State(db): State<Db>,
    h: HeaderMap,
    Json(input): Json<Registration>,
) -> Result<Json<Value>> {
    let denied = answer(false, "Device registration failed");
    let device = input.device_token;
    let key = input.client_token;
    if !key.starts_with('C')
        || !device.starts_with("NTFY-DEVICE-")
        || !(60..=512).contains(&device.len())
        || !device.bytes().all(|b| b.is_ascii_graphic())
    {
        return Ok(denied);
    }
    // Never connect to the provided Gotify URL. Only our own origin may
    // appear beside a client key in the phone's encrypted icon descriptor.
    let host = h
        .get(header::HOST)
        .and_then(|s| s.to_str().ok())
        .unwrap_or_default();
    let origin = std::env::var("ROTIFY_PUBLIC_URL").unwrap_or_else(|_| format!("http://{host}"));
    let origin = origin.trim_end_matches('/').to_owned();
    let url = input.gotify_url.trim().trim_end_matches('/');
    if !url.eq_ignore_ascii_case(&origin)
        && !origin
            .strip_prefix("https://")
            .is_some_and(|s| s.eq_ignore_ascii_case(url))
    {
        return Ok(denied);
    }
    db.run(move |c| {
        let tx = c.transaction()?;
        let Some(id) = tx
            .query_row(
                "SELECT id FROM clients WHERE token=? AND (ttl=0 OR seen+ttl>unixepoch())",
                [key],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
        else {
            return Ok(denied);
        };
        // Re-registering a phone is idempotent. A changed pairing must
        // never inherit pending messages for the previous device.
        tx.execute(
            "DELETE FROM ios_devices WHERE client=? AND device<>?",
            params![id, device],
        )?;
        tx.execute(
            "INSERT INTO ios_devices(client,device,origin) VALUES(?,?,?)
            ON CONFLICT(client) DO UPDATE SET origin=excluded.origin",
            params![id, device, origin],
        )?;
        tx.commit()?;
        Ok(answer(true, "Device registered successfully!"))
    })
    .await
}
#[derive(Deserialize)]
struct Token {
    token: Option<String>,
}
fn required_key(h: &HeaderMap) -> Result<String> {
    token_header(h)
        .map(str::to_owned)
        .ok_or(Error(StatusCode::UNAUTHORIZED, "Missing credentials"))
}
async fn test_header(db: State<Db>, h: HeaderMap) -> Result<()> {
    test(db, Path(required_key(&h)?)).await
}
async fn custom_header(
    db: State<Db>,
    h: HeaderMap,
    items: Json<Vec<Value>>,
) -> Result<Json<Value>> {
    headers(db, Path(required_key(&h)?), items).await
}
async fn unregister(
    State(db): State<Db>,
    h: HeaderMap,
    Query(q): Query<Token>,
) -> Result<Json<Value>> {
    let key = match q.token {
        Some(token) if allow_url_tokens() => token,
        Some(_) => return Err(bad("Send credentials in a header")),
        None => required_key(&h)?,
    };
    db.run(move |c| {
        let ok = c.execute(
            "DELETE FROM ios_devices WHERE client=(SELECT id FROM clients
             WHERE token=? AND token LIKE 'C%' AND (ttl=0 OR seen+ttl>unixepoch()))",
            [key],
        )? > 0;
        Ok(answer(
            ok,
            if ok {
                "Device deleted successfully!"
            } else {
                "Device not found"
            },
        ))
    })
    .await
}
async fn headers(
    State(db): State<Db>,
    Path(key): Path<String>,
    Json(items): Json<Vec<Value>>,
) -> Result<Json<Value>> {
    if items.is_empty() {
        return Err(bad("No custom headers"));
    }
    // These are only needed by an external assistant to reach Gotify.
    db.run(move |c| {
        let ok = c.query_row(
            "SELECT EXISTS(SELECT 1 FROM ios_devices d JOIN clients c ON c.id=d.client
            WHERE token=? AND (ttl=0 OR seen+ttl>unixepoch()))",
            [key],
            |r| r.get(0),
        )?;
        Ok(answer(ok, "Local delivery requires no proxy headers"))
    })
    .await
}
async fn test(State(db): State<Db>, Path(device): Path<String>) -> Result<()> {
    let permit = TEST_SLOT
        .try_acquire()
        .map_err(|_| Error(StatusCode::TOO_MANY_REQUESTS, "Test in progress"))?;
    let push = db
        .run(move |c| {
            c.query_row(
                "SELECT 1 FROM ios_devices d JOIN clients c ON c.id=d.client
             WHERE device=? AND (ttl=0 OR seen+ttl>unixepoch()) LIMIT 1",
                [&device],
                |_| Ok(()),
            )?;
            Ok(Push {
                device,
                title: "Test".into(),
                body: "Test Notification".into(),
                image: String::new(),
                priority: 0,
            })
        })
        .await?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        push.send()
    })
    .await
    .ok()
    .flatten()
    .ok_or(Error(StatusCode::BAD_GATEWAY, "SecNtfy delivery failed"))
}

// Insert inside the same write transaction as the new message. Attachments
// may have changed last_insert_rowid(), so use the monotonic message PK.
pub fn enqueue(c: &Connection) -> Result<bool> {
    Ok(c.execute(
        "INSERT INTO ios_outbox(client,message)
        SELECT d.client,(SELECT max(id) FROM messages) FROM ios_devices d
        JOIN clients c ON d.client=c.id WHERE ttl=0 OR seen+ttl>unixepoch()",
        [],
    )? > 0)
}
pub fn wake() {
    READY.notify_one();
}
pub fn start(db: Db) -> std::result::Result<(), &'static str> {
    let relay =
        std::env::var("SECNTFY_SERVER_URL").unwrap_or_else(|_| "https://api.secntfy.app".into());
    let uri = relay
        .parse::<Uri>()
        .map_err(|_| "Invalid SECNTFY_SERVER_URL")?;
    if uri.host().is_none()
        || uri.query().is_some()
        || uri.authority().is_some_and(|a| a.as_str().contains('@'))
        || !(uri.scheme_str() == Some("https")
            || (uri.scheme_str() == Some("http")
                && matches!(uri.host(), Some("127.0.0.1" | "[::1]" | "localhost"))))
    {
        return Err("Use HTTPS or loopback HTTP for SECNTFY_SERVER_URL");
    }
    RELAY
        .set(relay.trim_end_matches('/').to_owned())
        .map_err(|_| "Already initialized")?;
    tokio::spawn(async move {
        loop {
            match next(&db).await {
                Ok(None) => READY.notified().await,
                Ok(Some(0)) => continue,
                Ok(Some(seconds)) => {
                    let _ =
                        tokio::time::timeout(Duration::from_secs(seconds), READY.notified()).await;
                }
                Err(_) => tokio::time::sleep(Duration::from_secs(1)).await,
            }
        }
    });
    Ok(())
}

struct Push {
    device: String,
    title: String,
    body: String,
    image: String,
    priority: i64,
}
async fn next(db: &Db) -> Result<Option<u64>> {
    let job=db.run(|c|{
        Ok(c.query_row("SELECT o.id,o.due-unixepoch(),d.device,m.title,m.message,m.priority,d.origin,m.appid,c.token,
            ttl>0 AND seen+ttl<=unixepoch(),o.attempts
            FROM ios_outbox o JOIN ios_devices d ON d.client=o.client JOIN clients c ON c.id=d.client
            JOIN messages m ON m.id=o.message ORDER BY o.due,o.id LIMIT 1",[],|r|{
            let origin:String=r.get(6)?;
            let app:i64=r.get(7)?;
            let token:String=r.get(8)?;
            let push=Push{device:r.get(2)?,title:r.get(3)?,body:r.get(4)?,priority:r.get(5)?,
                image:format!("{origin}$$${app}$$${token}")};
            Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,push,r.get::<_,bool>(9)?,r.get::<_,i64>(10)?))
        }).optional()?)
    }).await?;
    let Some((id, delay, push, expired, attempts)) = job else {
        return Ok(None);
    };
    if delay > 0 {
        return Ok(Some(delay as u64));
    }
    let failed = !expired
        && !matches!(
            tokio::task::spawn_blocking(move || push.send()).await,
            Ok(Some(()))
        );
    db.finish(move |c, _| {
        if failed && attempts < 2 {
            c.execute(
                "UPDATE ios_outbox SET attempts=attempts+1,due=unixepoch()+? WHERE id=?",
                params![if attempts == 0 { 5 } else { 30 }, id],
            )?;
        } else {
            if failed {
                eprintln!("SecNtfy delivery {id} failed after three attempts");
            }
            c.execute("DELETE FROM ios_outbox WHERE id=?", [id])?;
        }
        Ok(())
    })
    .await?;
    Ok(Some(0))
}

fn request(req: minreq::Request, device: &str) -> Option<Value> {
    let response = req
        .with_header("X-NTFYME-DEVICE-KEY", device)
        .with_header("Accept", "application/json")
        .with_follow_redirects(false)
        .with_max_headers_size(16384)
        .with_max_status_line_length(1024)
        .with_timeout(10)
        .send_lazy()
        .ok()?;
    if !(200..300).contains(&response.status_code) {
        return None;
    }
    let mut data = Vec::new();
    response.take(16385).read_to_end(&mut data).ok()?;
    if data.len() > 16384 {
        return None;
    }
    let result: Value = serde_json::from_slice(&data).ok()?;
    (200..300)
        .contains(&result["Status"].as_i64()?)
        .then_some(result)
}
impl Push {
    fn send(self) -> Option<()> {
        let relay = RELAY.get()?;
        let info = request(minreq::get(format!("{relay}/Message/Device")), &self.device)?;
        let der = STANDARD.decode(info["Token"].as_str()?).ok()?;
        let public = RsaPublicKey::from_pkcs1_der(&der)
            .or_else(|_| RsaPublicKey::from_public_key_der(&der))
            .ok()?;
        if !(2048..=4096).contains(&public.n().bits()) {
            return None;
        }
        let limit = public.size() - 11;
        let encrypt = |s: &str| {
            public
                .encrypt(&mut OsRng, Pkcs1v15Encrypt, s.as_bytes())
                .ok()
                .map(|b| STANDARD.encode(b))
        };
        let preview = |mut s: String, chars: usize| {
            let end = s.char_indices().nth(chars).map_or(s.len(), |(i, _)| i);
            if end < s.len() || s.len() > limit {
                s.truncate(s.floor_char_boundary(end.min(limit - 3)));
                s.push_str("...");
            }
            s
        };
        let payload = json!({
            "title":encrypt(&preview(self.title,limit))?,
            "body":encrypt(&preview(self.body,150))?,
            "image":encrypt(if self.image.len()<=limit{&self.image}else{""})?,
            "notification":{"critical":self.priority==10,"priority":self.priority,"mutablecontent":1,
                "sound":{"name":"default","volume":1.0}}
        });
        request(
            minreq::post(format!("{relay}/Message"))
                .with_header("Content-Type", "application/json")
                .with_body(payload.to_string()),
            &self.device,
        )?;
        Some(())
    }
}
