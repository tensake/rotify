use crate::db::{Db, Error, Event, Result, bad, changed};
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use axum::{
    Extension, Form, Json,
    extract::{FromRequest, Path, Query, Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;

const TTL: i64 = 180 * 86400;
const COOKIE: &str = "rotify_session";
const DENIED: Error = Error(StatusCode::UNAUTHORIZED, "Invalid or expired credentials");
const FORBIDDEN: Error = Error(StatusCode::FORBIDDEN, "Insufficient permissions");
const INTERNAL: Error = Error(StatusCode::INTERNAL_SERVER_ERROR, "Authentication failed");
const BUSY: Error = Error(
    StatusCode::TOO_MANY_REQUESTS,
    "Please wait before trying again",
);
static HASHER: Semaphore = Semaphore::const_new(1);
static FAILURES: Mutex<Vec<Instant>> = Mutex::new(Vec::new());

#[derive(Clone, Copy, Default)]
pub struct Identity {
    pub uid: i64,
    pub client: Option<i64>,
    pub application: Option<i64>,
    pub listener: Option<Listener>,
    pub admin: bool,
    pub basic: bool,
    browser: bool,
    elevated: bool,
}

#[derive(Clone, Copy)]
pub struct Listener {
    id: i64,
    pub appid: i64,
}
impl Identity {
    pub fn channel_filter(self, requested: Option<i64>) -> Result<Option<i64>> {
        match self.listener {
            Some(listener) if requested.is_some_and(|id| id != listener.appid) => Err(FORBIDDEN),
            Some(listener) => Ok(Some(listener.appid)),
            None => Ok(requested),
        }
    }
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|_| INTERNAL)?;
    Ok(bytes)
}

// Never block the network loop or the SQLite worker on Argon2. One hash at
// a time bounds transient memory even if several logins arrive together.
async fn hash_job<T: Send + 'static>(
    job: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    let permit = HASHER.try_acquire().map_err(|_| BUSY)?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        job()
    })
    .await
    .map_err(|_| INTERNAL)?
}
pub async fn hash(pass: String) -> Result<String> {
    if pass.chars().count() < 12 || pass.len() > 1024 {
        return Err(bad("Use at least 12 characters (up to 1024 bytes)"));
    }
    hash_job(move || {
        let salt = SaltString::encode_b64(&random::<16>()?).map_err(|_| INTERNAL)?;
        Argon2::default()
            .hash_password(pass.as_bytes(), &salt)
            .map(|v| v.to_string())
            .map_err(|_| INTERNAL)
    })
    .await
}

async fn verify(db: &Db, name: String, pass: String) -> Result<Identity> {
    {
        let mut failures = FAILURES.lock().unwrap();
        failures.retain(|t| t.elapsed() < Duration::from_secs(60));
        if failures.len() >= 12 {
            return Err(BUSY);
        }
    }
    let record=db.run(move|c|{
        let sql="SELECT id,admin,password_hash FROM users WHERE name=? AND password_hash IS NOT NULL";
        let row=c.query_row(sql,[name],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,bool>(1)?,r.get::<_,String>(2)?)));
        Ok(row.optional()?)
    }).await?;
    let result = hash_job(move || {
        if let Some((uid, admin, encoded)) = record {
            let stored = PasswordHash::new(&encoded).map_err(|_| INTERNAL)?;
            if Argon2::default()
                .verify_password(pass.as_bytes(), &stored)
                .is_ok()
            {
                return Ok(Identity {
                    uid,
                    admin,
                    basic: true,
                    ..Default::default()
                });
            }
        } else {
            // Do comparable work for an unknown username.
            let mut out = [0; 32];
            let _ = Argon2::default().hash_password_into(pass.as_bytes(), &[0; 16], &mut out);
        }
        Err(DENIED)
    })
    .await;
    if matches!(result, Err(Error(StatusCode::UNAUTHORIZED, _))) {
        FAILURES.lock().unwrap().push(Instant::now());
    }
    result
}

fn credentials(headers: &HeaderMap) -> Result<(String, String)> {
    let basic = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Basic "))
        .ok_or(DENIED)?;
    let bytes = STANDARD.decode(basic).map_err(|_| DENIED)?;
    let (name, pass) = std::str::from_utf8(&bytes)
        .map_err(|_| DENIED)?
        .split_once(':')
        .ok_or(DENIED)?;
    Ok((name.to_owned(), pass.to_owned()))
}

async fn needs_setup(db: &Db) -> Result<bool> {
    db.run(|c| {
        Ok(c.query_row(
            "SELECT password_hash IS NULL FROM users WHERE id=1",
            [],
            |r| r.get(0),
        )?)
    })
    .await
}
pub async fn initialize(db: &Db, local: bool) -> Result<()> {
    if needs_setup(db).await? {
        if let Ok(pass) = std::env::var("ROTIFY_ADMIN_PASSWORD") {
            initialize_owner(db, "admin".into(), pass).await?;
        } else if !local {
            return Err(bad(
                "Set ROTIFY_ADMIN_PASSWORD or complete setup on loopback before binding externally",
            ));
        }
    }
    Ok(())
}
async fn initialize_owner(db: &Db, name: String, pass: String) -> Result<()> {
    let password = hash(pass).await?;
    db.run(move |c| {
        if name.trim().is_empty() || name.contains(':') || name.len() > 128 {
            return Err(bad("Invalid username"));
        }
        if c.execute(
            "UPDATE users SET name=?,password_hash=?,admin=1 WHERE id=1 AND password_hash IS NULL",
            params![name.trim(), password],
        )? == 0
        {
            return Err(FORBIDDEN);
        }
        Ok(())
    })
    .await
}
pub async fn setup_status(State(db): State<Db>) -> Result<Json<Value>> {
    Ok(Json(json!({"setup":needs_setup(&db).await?})))
}
#[derive(Deserialize)]
pub struct Login {
    username: String,
    password: String,
    name: Option<String>,
}
pub async fn setup(
    State(db): State<Db>,
    headers: HeaderMap,
    Json(input): Json<Login>,
) -> Result<Response> {
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<axum::http::uri::Authority>().ok());
    if !host.is_some_and(|v| matches!(v.host(), "localhost" | "127.0.0.1" | "[::1]"))
        || !needs_setup(&db).await?
    {
        return Err(FORBIDDEN);
    }
    initialize_owner(&db, input.username, input.password).await?;
    session(db, 1, input.name).await
}
#[derive(Deserialize)]
struct Browser {
    name: Option<String>,
}
pub async fn login(State(db): State<Db>, req: Request) -> Result<Response> {
    let (username, password, device) = if req.headers().contains_key(header::AUTHORIZATION) {
        let (user, pw) = credentials(req.headers())?;
        let form = Form::<Browser>::from_request(req, &())
            .await
            .map_err(|_| bad("Expected a form with a client name"))?;
        (user, pw, form.0.name)
    } else {
        let Json(input) = Json::<Login>::from_request(req, &())
            .await
            .map_err(|_| bad("Expected a username and password"))?;
        (input.username, input.password, input.name)
    };
    let identity = verify(&db, username, password).await?;
    session(db, identity.uid, device).await
}
fn cookie(token: &str, ttl: i64) -> String {
    let secure = if std::env::var("ROTIFY_PUBLIC_URL").is_ok_and(|s| s.starts_with("https://")) {
        "; Secure"
    } else {
        ""
    };
    format!("{COOKIE}={token}; Path=/; Max-Age={ttl}; HttpOnly; SameSite=Strict{secure}")
}
fn digest(token: &str) -> String {
    format!("S{:x}", Sha256::digest(token))
}
async fn session(db: Db, uid: i64, device: Option<String>) -> Result<Response> {
    let token = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random::<32>()?);
    let key = digest(&token);
    let name = device
        .filter(|s| !s.trim().is_empty() && s.len() <= 128)
        .unwrap_or_else(|| "Web browser".into());
    let user = db
        .run(move |c| {
            c.execute(
                "DELETE FROM clients WHERE ttl>0 AND seen+ttl<=unixepoch()",
                [],
            )?;
            let sql = "INSERT INTO clients(owner,name,token,ttl,seen,elevated)
            VALUES(?,?,?,?,unixepoch(),unixepoch()+900)";
            c.execute(sql, params![uid, name, key, TTL])?;
            profile(c, uid, Some(c.last_insert_rowid()))
        })
        .await?;
    Ok(([(header::SET_COOKIE, cookie(&token, TTL))], Json(user)).into_response())
}
pub fn profile(c: &Connection, uid: i64, cid: Option<i64>) -> Result<Value> {
    Ok(c.query_row(
        "SELECT u.id,u.name,u.admin,u.created,coalesce(nullif(u.display_name,''),u.name),
        a.version,strftime('%Y-%m-%dT%H:%M:%SZ',cl.elevated,'unixepoch')
        FROM users u LEFT JOIN avatars a ON a.user_id=u.id
        LEFT JOIN clients cl ON cl.id=? AND cl.elevated>unixepoch() WHERE u.id=?",
        params![cid, uid],
        |r| {
            let mut v = json!({"id":uid,"name":r.get::<_,String>(1)?,"admin":r.get::<_,bool>(2)?,
            "createdAt":r.get::<_,String>(3)?,"displayName":r.get::<_,String>(4)?});
            if let Some(id) = cid {
                v["clientId"] = id.into()
            }
            if let Some(version) = r.get::<_, Option<String>>(5)? {
                v["avatar"] = format!("/api/profile/avatar?v={version}").into()
            }
            if let Some(at) = r.get::<_, Option<String>>(6)? {
                v["elevatedUntil"] = at.into()
            }
            Ok(v)
        },
    )?)
}
pub async fn current(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
) -> Result<Json<Value>> {
    db.run(move |c| Ok(Json(profile(c, who.uid, who.client)?)))
        .await
}

#[derive(Deserialize)]
struct Key {
    token: Option<String>,
}
async fn identify(
    db: &Db,
    h: &HeaderMap,
    uri: &axum::http::Uri,
    method: &Method,
) -> Result<(Identity, Option<String>)> {
    let query = Query::<Key>::try_from_uri(uri)
        .map_err(|_| bad("Invalid token"))?
        .0
        .token;
    let mut explicit = query.or_else(|| h.get("x-gotify-key")?.to_str().ok().map(str::to_owned));
    let mut session_key = None;
    if explicit.is_none()
        && let Some(header) = h.get(header::AUTHORIZATION)
    {
        let value = header.to_str().map_err(|_| DENIED)?;
        if value.starts_with("Basic ") {
            let (name, pass) = credentials(h)?;
            return Ok((verify(db, name, pass).await?, None));
        }
        explicit = Some(value.strip_prefix("Bearer ").ok_or(DENIED)?.to_owned());
    }
    let key = match explicit {
        Some(key) if key.starts_with('L') => {
            if method != Method::GET {
                return Err(FORBIDDEN);
            }
            let listener = db
                .run(move |c| {
                    c.query_row("SELECT id,appid FROM listeners WHERE token=?", [key], |r| {
                        Ok(Listener {
                            id: r.get(0)?,
                            appid: r.get(1)?,
                        })
                    })
                    .optional()?
                    .ok_or(DENIED)
                })
                .await?;
            let path = uri.path();
            if !matches!(path, "/stream" | "/message")
                && !path.starts_with("/attachments/")
                && path != format!("/application/{}/message", listener.appid)
            {
                return Err(FORBIDDEN);
            }
            return Ok((
                Identity {
                    listener: Some(listener),
                    ..Default::default()
                },
                None,
            ));
        }
        Some(key) if key.starts_with('A') => {
            if method != Method::POST || uri.path() != "/message" {
                return Err(FORBIDDEN);
            }
            let app = db
                .run(move |c| {
                    c.query_row("SELECT id FROM applications WHERE token=?", [key], |r| {
                        r.get(0)
                    })
                    .optional()?
                    .ok_or(DENIED)
                })
                .await?;
            return Ok((
                Identity {
                    application: Some(app),
                    ..Default::default()
                },
                None,
            ));
        }
        Some(key) if key.starts_with('C') => key,
        Some(_) => return Err(DENIED),
        None => {
            let token = h
                .get(header::COOKIE)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| {
                    v.split(';')
                        .filter_map(|s| s.trim().split_once('='))
                        .find_map(|(name, value)| (name == COOKIE).then_some(value))
                })
                .ok_or(DENIED)?;
            session_key = Some(token.to_owned());
            digest(token)
        }
    };
    let browser = session_key.is_some();
    let (who, renew) = db
        .run(move |c| {
            let (identity, age, ttl) = c
                .query_row(
                    "SELECT u.id,u.admin,cl.id,unixepoch()-cl.seen,cl.ttl,cl.elevated>unixepoch()
             FROM clients cl JOIN users u ON cl.owner=u.id
             WHERE cl.token=? AND (ttl=0 OR seen+ttl>unixepoch())",
                    [key],
                    |r| {
                        Ok((
                            Identity {
                                uid: r.get(0)?,
                                admin: r.get(1)?,
                                client: Some(r.get(2)?),
                                browser,
                                elevated: r.get(5)?,
                                ..Default::default()
                            },
                            r.get::<_, i64>(3)?,
                            r.get::<_, i64>(4)?,
                        ))
                    },
                )
                .optional()?
                .ok_or(DENIED)?;
            let renew = age
                >= if browser {
                    86400
                } else if ttl == 0 {
                    300
                } else {
                    1
                };
            if renew {
                c.execute(
                    "UPDATE clients SET seen=unixepoch() WHERE id=?",
                    [identity.client],
                )?;
            }
            Ok((identity, renew))
        })
        .await?;
    Ok((who, session_key.filter(|_| renew)))
}

pub async fn guard(State(db): State<Db>, mut req: Request, next: Next) -> Result<Response> {
    let path = req.uri().path();
    if matches!(
        path,
        "/" | "/ui.css"
            | "/ui.js"
            | "/markdown.mjs"
            | "/health"
            | "/version"
            | "/gotifyinfo"
            | "/auth/local/login"
            | "/api/setup"
    ) || path.starts_with("/auth/oidc/")
    {
        return Ok(next.run(req).await);
    }
    let (who, renew) = identify(&db, req.headers(), req.uri(), req.method()).await?;
    if (path == "/user" || path.starts_with("/user/")) && !(who.admin && (who.basic || who.browser))
    {
        return Err(FORBIDDEN);
    }
    if who.browser
        && !matches!(*req.method(), Method::GET | Method::HEAD)
        && !req.headers().contains_key(header::ORIGIN)
        && !req.headers().contains_key("x-rotify")
    {
        return Err(FORBIDDEN);
    }
    req.extensions_mut().insert(who);
    let mut response = next.run(req).await;
    if let Some(key) = renew
        && !response.headers().contains_key(header::SET_COOKIE)
    {
        response.headers_mut().insert(
            header::SET_COOKIE,
            cookie(&key, TTL).parse().map_err(|_| INTERNAL)?,
        );
    }
    Ok(response)
}

pub async fn valid(db: &Db, who: Identity) -> bool {
    if let Some(listener) = who.listener {
        return db
            .run(move |c| {
                Ok(c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM listeners WHERE id=? AND appid=?)",
                    params![listener.id, listener.appid],
                    |r| r.get(0),
                )?)
            })
            .await
            .unwrap_or(false);
    }
    db.run(move|c|Ok(c.query_row("SELECT EXISTS(SELECT 1 FROM users u WHERE u.id=?1 AND
        (?2 IS NULL OR EXISTS(SELECT 1 FROM clients WHERE id=?2 AND owner=?1 AND (ttl=0 OR seen+ttl>unixepoch()))))",
        params![who.uid,who.client],|r|r.get(0))?)).await.unwrap_or(false)
}
pub async fn logout(State(db): State<Db>, Extension(who): Extension<Identity>) -> Result<Response> {
    if let Some(id) = who.client {
        db.dispatch(move |c, events| {
            c.execute("DELETE FROM clients WHERE id=?", [id])?;
            let _ = events.send(Event::Recheck);
            Ok(())
        })
        .await?;
    }
    Ok(([(header::SET_COOKIE, cookie("", 0))], ()).into_response())
}

#[derive(Deserialize)]
pub struct Change {
    pass: String,
    current: Option<String>,
}
pub async fn password(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
    Json(body): Json<Change>,
) -> Result<()> {
    if !who.basic {
        let name = db
            .run(move |c| {
                Ok(c.query_row("SELECT name FROM users WHERE id=?", [who.uid], |r| r.get(0))?)
            })
            .await?;
        verify(
            &db,
            name,
            body.current.ok_or(bad("Current password required"))?,
        )
        .await
        .map_err(|e| {
            if e.0 == StatusCode::UNAUTHORIZED {
                bad("Incorrect current password")
            } else {
                e
            }
        })?;
    }
    let hash = hash(body.pass).await?;
    db.dispatch(move |c, events| {
        let tx = c.transaction()?;
        changed(tx.execute(
            "UPDATE users SET password_hash=? WHERE id=?",
            params![hash, who.uid],
        )?)?;
        tx.execute(
            "DELETE FROM clients WHERE owner=? AND id IS NOT ?",
            params![who.uid, who.client],
        )?;
        tx.commit()?;
        let _ = events.send(Event::Recheck);
        Ok(())
    })
    .await
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Elevation {
    duration_seconds: i64,
}
pub async fn elevate(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
    Path(id): Path<i64>,
    Json(body): Json<Elevation>,
) -> Result<StatusCode> {
    if !who.basic && !who.elevated {
        return Err(FORBIDDEN);
    }
    if !(1..=3600).contains(&body.duration_seconds) {
        return Err(bad("Duration must be 1–3600 seconds"));
    }
    db.run(move |c| {
        changed(c.execute(
            "UPDATE clients SET elevated=unixepoch()+? WHERE owner=? AND id=?",
            params![body.duration_seconds, who.uid, id],
        )?)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
