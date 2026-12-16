//! Incoming webhook credentials are independent of Gotify tokens and of
//! the operator-configured outbound decision callbacks in actions.rs.
use super::{Input, embeds};
use crate::auth::Identity;
use crate::db::{self, Db, Error, Result, bad, changed};
use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, Path, Query, Request, State},
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use rusqlite::{Connection, params};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn management() -> Router<Db> {
    Router::new()
        .route("/api/incoming-webhooks", get(list).post(create))
        .route("/api/incoming-webhooks/{id}", put(edit).delete(remove))
        .route("/api/incoming-webhooks/{id}/rotate", post(rotate))
        .route("/api/incoming-webhooks/{id}/url", get(copy_url))
}

#[derive(Deserialize)]
struct Settings {
    name: String,
    appid: i64,
    #[serde(default)]
    avatar_url: String,
}
fn validate(name: &str, avatar: &str) -> Result<()> {
    if !(1..=80).contains(&name.trim().encode_utf16().count()) || name.chars().any(char::is_control)
    {
        return Err(bad("Use a webhook name of 1–80 characters"));
    }
    if !avatar.is_empty() && !embeds::web_url(avatar) {
        return Err(bad("Use an HTTP(S) avatar URL"));
    }
    Ok(())
}

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    Ok(
        json!({"id":r.get::<_,i64>(0)?.to_string(),"appid":r.get::<_,i64>(1)?,
        "name":r.get::<_,String>(2)?,"avatar_url":r.get::<_,String>(3)?}),
    )
}

// Some webhook clients require snowflake-length decimal IDs. Neither
// multipart indexes nor recyclable SQLite blob rowids are stable file IDs.
pub(super) fn new_id(c: &Connection) -> Result<i64> {
    Ok(c.query_row(
        "SELECT 100000000000000000 + (random() & 0x07ffffffffffffff)",
        [],
        |r| r.get(0),
    )?)
}

async fn list(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
) -> Result<Json<Vec<Value>>> {
    db.run(move |c| {
        who.require_current(c)?;
        db::list(
            c,
            "SELECT id,appid,name,avatar FROM incoming_hooks ORDER BY name COLLATE NOCASE,id",
            row,
        )
    })
    .await
}
async fn create(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
    Json(s): Json<Settings>,
) -> Result<Json<Value>> {
    validate(&s.name, &s.avatar_url)?;
    db.run(move |c| {
        who.require_current(c)?;
        Ok(Json(c.query_row(
            "INSERT INTO incoming_hooks(id,appid,name,avatar)
             VALUES(?,?,?,?) RETURNING id,appid,name,avatar",
            params![new_id(c)?, s.appid, s.name.trim(), s.avatar_url],
            row,
        )?))
    })
    .await
}
async fn edit(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
    Path(id): Path<i64>,
    Json(s): Json<Settings>,
) -> Result<Json<Value>> {
    validate(&s.name, &s.avatar_url)?;
    db.run(move |c| {
        who.require_current(c)?;
        Ok(Json(c.query_row(
            "UPDATE incoming_hooks SET appid=?,name=?,avatar=? WHERE id=?
             RETURNING id,appid,name,avatar",
            params![s.appid, s.name.trim(), s.avatar_url, id],
            row,
        )?))
    })
    .await
}
async fn remove(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
    Path(id): Path<i64>,
) -> Result<()> {
    db.run(move |c| {
        who.require_current(c)?;
        changed(c.execute("DELETE FROM incoming_hooks WHERE id=?", [id])?)
    })
    .await
}
async fn rotate(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
    Path(id): Path<i64>,
) -> Result<()> {
    db.run(move |c| {
        who.require_current(c)?;
        changed(c.execute(
            "UPDATE incoming_hooks SET token=lower(hex(randomblob(34))) WHERE id=?",
            [id],
        )?)
    })
    .await
}
async fn copy_url(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
    Path(id): Path<i64>,
) -> Result<Json<Value>> {
    db.run(move |c| {
        who.require_current(c)?;
        let token: String =
            c.query_row("SELECT token FROM incoming_hooks WHERE id=?", [id], |r| {
                r.get(0)
            })?;
        let base = std::env::var("ROTIFY_PUBLIC_URL").unwrap_or_default();
        Ok(Json(
            json!({"url":format!("{}/api/webhooks/{id}/{token}",base.trim_end_matches('/'))}),
        ))
    })
    .await
}

// These routes authenticate the URL itself, never browser cookies.
pub fn routes() -> Router<Db> {
    let api = Router::new()
        .route("/{id}/{token}", get(info).post(execute))
        .route(
            "/{id}/{token}/messages/{message}",
            get(message).patch(message).delete(message),
        )
        .layer(DefaultBodyLimit::max(
            crate::attachments::MAX_BYTES + 80 * 1024,
        ));
    Router::new()
        .nest("/api/webhooks", api.clone())
        .nest("/api/v10/webhooks", api.clone())
        .nest("/api/v9/webhooks", api)
}

#[derive(Deserialize)]
struct Key {
    id: i64,
    token: String,
}
struct Hook {
    appid: i64,
    name: String,
    avatar: String,
}
impl Key {
    fn lookup(&self, c: &Connection) -> Result<Hook> {
        Ok(c.query_row(
            "SELECT appid,name,avatar FROM incoming_hooks WHERE id=? AND token=?",
            params![self.id, self.token],
            |r| {
                Ok(Hook {
                    appid: r.get(0)?,
                    name: r.get(1)?,
                    avatar: r.get(2)?,
                })
            },
        )?)
    }
    // Reject unknown URLs before spooling files. Recheck in the eventual
    // write transaction so a rotation during an upload takes effect.
    async fn check(&self, db: &Db) -> Result<()> {
        let key = Key {
            id: self.id,
            token: self.token.clone(),
        };
        db.run(move |c| key.lookup(c).map(|_| ())).await
    }
}

fn reply(result: Result<Response>) -> Response {
    result.unwrap_or_else(|Error(status, reason)| {
        let code = match status {
            StatusCode::NOT_FOUND if reason == "Unknown Message" => 10008,
            StatusCode::NOT_FOUND => 10015,
            StatusCode::BAD_REQUEST => 50035,
            _ => 0,
        };
        let reason = if code == 10015 {
            "Unknown Webhook"
        } else {
            reason
        };
        (status, Json(json!({"code":code,"message":reason}))).into_response()
    })
}
async fn info(State(db): State<Db>, Path(key): Path<Key>) -> Response {
    reply(
        db.run(move |c| {
            let hook = key.lookup(c)?;
            Ok(Json(
                json!({"type":1,"id":key.id.to_string(),"channel_id":hook.appid.to_string(),
            "name":hook.name,"avatar":null,"avatar_url":hook.avatar,"application_id":null}),
            )
            .into_response())
        })
        .await,
    )
}

// Only import Discord fields explicitly. A URL must never be able to supply
// Rotify actions, change priority or pick another destination.
fn convert(raw: Input, sender: Value, old: Option<&Value>) -> Result<Input> {
    let mut body = raw.extras;
    let content = match body.remove("content") {
        None => old
            .and_then(|v| v["content"].as_str())
            .unwrap_or("")
            .to_owned(),
        Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s,
        _ => return Err(bad("Expected content to be a string")),
    };
    if content.encode_utf16().count() > 2000 {
        return Err(bad("Content exceeds 2000 characters"));
    }
    let mut data = Input {
        message: content,
        uploads: raw.uploads,
        ..Input::default()
    };
    data.extras.insert("rotify::sender".into(), sender);
    data.extras.insert(
        "client::display".into(),
        json!({"contentType":"text/markdown"}),
    );
    let embeds = body
        .remove("embeds")
        .or_else(|| old.map(|v| v["embeds"].clone()));
    if let Some(mut embeds) = embeds
        && !embeds.is_null()
    {
        if let Some(list) = embeds.as_array_mut() {
            for embed in list {
                if let Some(obj) = embed.as_object_mut() {
                    obj.retain(|k, _| {
                        matches!(
                            k.as_str(),
                            "title"
                                | "description"
                                | "url"
                                | "author"
                                | "footer"
                                | "fields"
                                | "color"
                                | "timestamp"
                                | "image"
                                | "thumbnail"
                        )
                    });
                    obj.insert("type".into(), "rich".into());
                    for key in ["image", "thumbnail", "author", "footer"] {
                        if let Some(media) = obj.get_mut(key).and_then(Value::as_object_mut) {
                            media.retain(|k, _| match key {
                                "author" => matches!(k.as_str(), "name" | "url" | "icon_url"),
                                "footer" => matches!(k.as_str(), "text" | "icon_url"),
                                _ => matches!(k.as_str(), "url" | "description"),
                            });
                        }
                    }
                }
            }
        }
        data.extras.insert("rotify::embeds".into(), embeds);
    }
    Ok(data)
}

fn sender(raw: &Input, hook: &Hook, id: i64) -> Result<Value> {
    let get = |key: &str| match raw.extras.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_str().map(Some).ok_or(bad("Invalid sender override")),
    };
    let name = get("username")?.unwrap_or(&hook.name);
    let avatar = get("avatar_url")?.unwrap_or(&hook.avatar);
    validate(name, avatar)?;
    Ok(
        json!({"id":id.to_string(),"username":name.trim(),"avatar_url":avatar,"bot":true,"avatar":null,"discriminator":"0000"}),
    )
}

fn read(c: &Connection, hook: i64, appid: i64, id: i64) -> Result<Value> {
    let (message, date, raw, edited): (String, String, String, Option<String>) = c
        .query_row(
            "SELECT message,date,extras,edited FROM messages JOIN hook_messages ON message_id=id
         WHERE id=? AND hook=? AND appid=? AND trashed_at IS NULL",
            params![id, hook, appid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .map_err(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Error(StatusCode::NOT_FOUND, "Unknown Message"),
            _ => e.into(),
        })?;
    let mut extras: Value =
        serde_json::from_str(&raw).map_err(|_| bad("Invalid stored message"))?;
    let content = if extras["rotify::fallback"] == true {
        ""
    } else {
        &message
    };
    let mut result = json!({"type":0,"id":id.to_string(),"channel_id":appid.to_string(),
        "webhook_id":hook.to_string(),"content":content,"timestamp":date,"edited_timestamp":edited,
        "tts":false,"pinned":false,"mention_everyone":false,"mentions":[],"mention_roles":[],
        "components":[],"flags":0});
    result["author"] = extras["rotify::sender"].take();
    for (key, field) in [
        ("rotify::embeds", "embeds"),
        ("rotify::files", "attachments"),
    ] {
        result[field] = if extras[key].is_array() {
            extras[key].take()
        } else {
            json!([])
        };
    }
    Ok(result)
}

// Discord's attachments array lists every image to keep on PATCH. New files
// are referenced by their multipart index, existing ones by their returned ID.
fn attachments(raw: &mut Input, mut old: Vec<Value>) -> Result<Vec<Value>> {
    let Some(spec) = raw.extras.get("attachments") else {
        return Ok(old);
    };
    let list = spec
        .as_array()
        .filter(|a| a.len() <= 10)
        .ok_or(bad("Invalid attachments"))?;
    let mut keep = vec![];
    let mut seen = [false; 10];
    for item in list {
        let id = match &item["id"] {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => return Err(bad("Missing attachment ID")),
        };
        if let Some(file) = raw.uploads.iter_mut().find(|f| f.index.to_string() == id) {
            if seen[file.index] {
                return Err(bad("Duplicate attachment ID"));
            }
            seen[file.index] = true;
            if let Some(name) = item["filename"].as_str() {
                file.name = name.to_string();
            }
        } else if let Some(index) = old.iter().position(|f| f["id"] == id) {
            keep.push(old.remove(index));
        } else {
            return Err(bad("Unknown attachment"));
        }
    }
    if raw.uploads.iter().any(|file| !seen[file.index]) {
        return Err(bad("List every uploaded file in attachments"));
    }
    Ok(keep)
}

async fn execute(
    State(db): State<Db>,
    Path(key): Path<Key>,
    Query(query): Query<std::collections::HashMap<String, String>>,
    req: Request,
) -> Response {
    let wait = matches!(query.get("wait").map(String::as_str), Some("true" | "1"));
    reply(
        async {
            key.check(&db).await?;
            let mut raw = super::input(req, true).await?;
            attachments(&mut raw, vec![])?;
            db.dispatch(move |c, events| {
                let tx = c.transaction()?;
                let hook = key.lookup(&tx)?;
                let sender = sender(&raw, &hook, key.id)?;
                let id = super::insert(&tx, hook.appid, convert(raw, sender, None)?)?;
                tx.execute(
                    "INSERT INTO hook_messages(message_id,hook) VALUES(?,?)",
                    params![id, key.id],
                )?;
                let response = if wait {
                    Json(read(&tx, key.id, hook.appid, id)?).into_response()
                } else {
                    StatusCode::NO_CONTENT.into_response()
                };
                super::commit(tx, events, hook.appid, id)?;
                Ok(response)
            })
            .await
        }
        .await,
    )
}

async fn message(
    State(db): State<Db>,
    Path((hook, token, id)): Path<(i64, String, i64)>,
    req: Request,
) -> Response {
    let key = Key { id: hook, token };
    let method = req.method().clone();
    reply(
        async {
            let patch = if method == Method::PATCH {
                key.check(&db).await?;
                Some(super::input(req, true).await?)
            } else {
                None
            };
            db.dispatch(move |c, events| {
                let tx = c.transaction()?;
                let appid = key.lookup(&tx)?.appid;
                let old = read(&tx, hook, appid, id)?;
                let result = if let Some(raw) = patch {
                    update(&tx, id, raw, old)?;
                    Json(read(&tx, hook, appid, id)?).into_response()
                } else if method == Method::DELETE {
                    changed(tx.execute(&format!("{} AND id=?", super::TRASH), [id])?)?;
                    StatusCode::NO_CONTENT.into_response()
                } else {
                    return Ok(Json(old).into_response());
                };
                tx.commit()?;
                let _ = events.send(db::Event::Refresh("history"));
                Ok(result)
            })
            .await
        }
        .await,
    )
}

fn update(tx: &Connection, id: i64, mut raw: Input, mut old: Value) -> Result<()> {
    let Value::Array(files) = old["attachments"].take() else {
        return Err(bad("Invalid attachments"));
    };
    let keep = attachments(&mut raw, files)?;
    let mut data = convert(raw, old["author"].take(), Some(&old))?;
    let keep_urls: Vec<_> = keep.iter().map(|f| &f["url"]).collect();
    tx.execute(
        "DELETE FROM attachments WHERE message_id=?
         AND '/attachments/'||key NOT IN (SELECT value FROM json_each(?))",
        params![id, json!(keep_urls).to_string()],
    )?;
    super::save_images(tx, id, &mut data, keep)?;
    super::update_body(tx, id, data)?;
    tx.execute(
        "UPDATE hook_messages SET edited=strftime('%Y-%m-%dT%H:%M:%fZ','now')
         WHERE message_id=?",
        [id],
    )?;
    Ok(())
}
