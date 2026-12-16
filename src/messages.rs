pub mod discord;
mod embeds;

use crate::{
    actions,
    attachments::{self, Upload},
    auth::Identity,
    db::{Db, Event, Result, bad, changed},
};
use axum::{
    Extension, Form, Json,
    body::{Body, Bytes},
    extract::{FromRequest, Multipart, Path, Query, Request, State},
    http::header,
    response::{IntoResponse, Response},
};
use rusqlite::{Connection, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashMap, fmt::Write};

#[derive(Deserialize, Default)]
pub struct Filters {
    limit: Option<i64>,
    since: Option<i64>,
    appid: Option<i64>,
    q: Option<String>,
}

#[derive(Deserialize, Default)]
struct Input {
    #[serde(default)]
    message: String,
    #[serde(default)]
    title: String,
    priority: Option<i64>,
    appid: Option<i64>,
    #[serde(default)]
    extras: serde_json::Map<String, Value>,
    #[serde(default)]
    markdown: bool,
    fields: Option<Value>,
    actions: Option<Value>,
    #[serde(skip)]
    uploads: Vec<Upload>,
}
async fn input(req: Request, webhook: bool) -> Result<Input> {
    let ty = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let req = if ty == "multipart/form-data" {
        req
    } else {
        req.map(|body| Body::new(http_body_util::Limited::new(body, 64 * 1024)))
    };
    let invalid = bad("Invalid message body (64 KiB maximum)");
    let mut fields = HashMap::<String, String>::new();
    let mut uploads = vec![];
    match ty.as_str() {
        "application/json" => {
            if webhook {
                let Json(extras) = Json::from_request(req, &()).await.map_err(|_| invalid)?;
                return Ok(Input {
                    extras,
                    ..Default::default()
                });
            }
            return Ok(Json::<Input>::from_request(req, &())
                .await
                .map_err(|_| invalid)?
                .0);
        }
        "multipart/form-data" => {
            let mut form = Multipart::from_request(req, &())
                .await
                .map_err(|_| bad("Invalid multipart form"))?;
            let mut remaining = attachments::MAX_BYTES;
            let mut text_remaining = 64 * 1024usize;
            while let Some(mut field) = form
                .next_field()
                .await
                .map_err(|_| bad("Invalid multipart form"))?
            {
                let key = field.name().unwrap_or("").to_string();
                let index = key
                    .strip_prefix("files[")
                    .and_then(|s| s.strip_suffix(']'))
                    .and_then(|s| s.parse::<usize>().ok());
                if matches!(key.as_str(), "image" | "file" | "images")
                    || (webhook && index.is_some())
                {
                    let limit = if webhook { 10 } else { 4 };
                    let index = index.unwrap_or(uploads.len());
                    if index >= limit || uploads.iter().any(|u: &Upload| u.index == index) {
                        return Err(bad("Too many images or duplicate file index"));
                    }
                    let mut upload = attachments::receive(field, &mut remaining).await?;
                    upload.index = index;
                    uploads.push(upload);
                    continue;
                }
                let mut bytes = Vec::new();
                while let Some(part) = field.chunk().await.map_err(|_| bad("Invalid form"))? {
                    text_remaining = text_remaining
                        .checked_sub(part.len())
                        .ok_or(bad("Text exceeds 64 KiB"))?;
                    bytes.extend_from_slice(&part);
                }
                let accepted = if webhook {
                    matches!(
                        key.as_str(),
                        "payload_json"
                            | "content"
                            | "embeds"
                            | "attachments"
                            | "username"
                            | "avatar_url"
                    )
                } else {
                    matches!(
                        key.as_str(),
                        "message"
                            | "title"
                            | "appid"
                            | "priority"
                            | "extras"
                            | "fields"
                            | "actions"
                            | "markdown"
                    )
                };
                if accepted {
                    fields.insert(
                        key,
                        String::from_utf8(bytes).map_err(|_| bad("Invalid text"))?,
                    );
                }
            }
        }
        _ if webhook => return Err(bad("Use JSON or multipart/form-data")),
        "text/plain" => {
            fields.insert(
                "message".into(),
                String::from_request(req, &()).await.map_err(|_| invalid)?,
            );
        }
        _ => fields = Form::from_request(req, &()).await.map_err(|_| invalid)?.0,
    }
    if webhook {
        let extras = if let Some(payload) = fields.remove("payload_json") {
            serde_json::from_str(&payload).map_err(|_| bad("Invalid payload_json"))?
        } else {
            let mut values = serde_json::Map::new();
            for (k, v) in fields {
                let value = match k.as_str() {
                    "embeds" | "attachments" => {
                        serde_json::from_str(&v).map_err(|_| bad("Invalid JSON form field"))?
                    }
                    _ => Value::String(v),
                };
                values.insert(k, value);
            }
            values
        };
        uploads.sort_by_key(|u| u.index);
        return Ok(Input {
            extras,
            uploads,
            ..Default::default()
        });
    }
    let number = |v: String| v.parse().map_err(|_| bad("Expected an integer"));
    let parse = |v: String| serde_json::from_str(&v).map_err(|_| bad("Invalid JSON form field"));
    Ok(Input {
        message: fields.remove("message").unwrap_or_default(),
        title: fields.remove("title").unwrap_or_default(),
        priority: fields.remove("priority").map(number).transpose()?,
        appid: fields.remove("appid").map(number).transpose()?,
        extras: fields
            .remove("extras")
            .map(|v| serde_json::from_str(&v))
            .transpose()
            .map_err(|_| bad("Invalid extras"))?
            .unwrap_or_default(),
        markdown: fields
            .get("markdown")
            .is_some_and(|v| v == "true" || v == "1"),
        fields: fields.remove("fields").map(parse).transpose()?,
        actions: fields.remove("actions").map(parse).transpose()?,
        uploads,
    })
}

const MESSAGE: &str = "json_object('id',id,'appid',appid,'title',title,'message',message,
    'priority',priority,'date',date,'extras',json(coalesce(extras,'{}')))";
fn json_body(body: impl IntoResponse) -> Response {
    ([(header::CONTENT_TYPE, "application/json")], body).into_response()
}

pub async fn publish(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
    Query(q): Query<Filters>,
    req: Request,
) -> Result<Response> {
    let mut data = input(req, false).await?;
    if data.markdown {
        data.extras.insert(
            "client::display".into(),
            json!({"contentType":"text/markdown"}),
        );
    }
    if let Some(fields) = data.fields.take() {
        data.extras.insert("rotify::fields".into(), fields);
    }
    if let Some(actions) = data.actions.take() {
        data.extras.insert("rotify::actions".into(), actions);
    }
    for key in [
        "rotify::images",
        "rotify::response",
        "rotify::sender",
        "rotify::fallback",
        "rotify::files",
    ] {
        data.extras.remove(key);
    }
    actions::validate(&data.extras)?;
    let result = db
        .dispatch(move |c, events| {
            let tx = c.transaction()?;
            let appid = who
                .application
                .or(data.appid)
                .or(q.appid)
                .ok_or_else(|| bad("Provide appid or an application token"))?;
            let id = insert(&tx, appid, data)?;
            commit(tx, events, appid, id)
        })
        .await?;
    Ok(json_body(result))
}

fn insert(tx: &Connection, appid: i64, mut data: Input) -> Result<i64> {
    let default: i64 = tx.query_row(
        "UPDATE applications SET last_used=strftime('%Y-%m-%dT%H:%M:%fZ','now')
         WHERE id=? RETURNING priority",
        [appid],
        |r| r.get(0),
    )?;
    let priority = data.priority.unwrap_or(default);
    // Image keys are assigned inside the transaction, after the message has an ID.
    if data.uploads.is_empty() {
        embeds::prepare(tx, &mut data, &[])?;
        let extras = (!data.extras.is_empty()).then(|| Value::Object(data.extras).to_string());
        tx.execute(
            "INSERT INTO messages(appid,title,message,priority,extras) VALUES(?,?,?,?,?)",
            params![appid, data.title, data.message, priority, extras],
        )?;
        return Ok(tx.last_insert_rowid());
    }
    tx.execute(
        "INSERT INTO messages(appid,title,message,priority) VALUES(?,?,?,?)",
        params![appid, data.title, data.message, priority],
    )?;
    let id = tx.last_insert_rowid();
    save_images(tx, id, &mut data, vec![])?;
    update_body(tx, id, data)?;
    Ok(id)
}

fn save_images(tx: &Connection, id: i64, data: &mut Input, mut files: Vec<Value>) -> Result<()> {
    if files.len() + data.uploads.len() > 10 {
        return Err(bad("Too many attachments"));
    }
    for upload in data.uploads.drain(..) {
        if upload.name.len() > 1024 || upload.name.chars().any(char::is_control) {
            return Err(bad("Invalid image filename"));
        }
        let mut file = upload.metadata();
        file["url"] = upload.store(tx, id)?.into();
        if data.extras.contains_key("rotify::sender") {
            file["id"] = discord::new_id(tx)?.to_string().into();
        }
        files.push(file);
    }
    if files.iter().filter_map(|f| f["size"].as_u64()).sum::<u64>() > attachments::MAX_BYTES as u64
    {
        return Err(bad("8 MiB image limit"));
    }
    embeds::prepare(tx, data, &files)?;
    if !files.is_empty() {
        let paths: Vec<_> = files.iter().map(|f| &f["url"]).collect();
        if let Ok(base) = std::env::var("ROTIFY_PUBLIC_URL") {
            let notification = data
                .extras
                .entry("client::notification")
                .or_insert(json!({}));
            if let Some(obj) = notification.as_object_mut() {
                obj.entry("bigImageUrl").or_insert_with(|| {
                    format!(
                        "{}{}",
                        base.trim_end_matches('/'),
                        paths[0].as_str().unwrap()
                    )
                    .into()
                });
            }
        }
        data.extras.insert("rotify::images".into(), json!(paths));
        if data.extras.contains_key("rotify::sender") || data.extras.contains_key("rotify::embeds")
        {
            data.extras.insert("rotify::files".into(), files.into());
        }
    }
    Ok(())
}

fn update_body(tx: &Connection, id: i64, data: Input) -> Result<()> {
    changed(tx.execute(
        "UPDATE messages SET message=?,extras=? WHERE id=?",
        params![data.message, Value::Object(data.extras).to_string(), id],
    )?)
}

fn commit(
    tx: rusqlite::Transaction<'_>,
    events: &tokio::sync::broadcast::Sender<Event>,
    appid: i64,
    id: i64,
) -> Result<Bytes> {
    let body: String = tx.query_row(
        &format!("SELECT {MESSAGE} FROM messages WHERE id=?"),
        [id],
        |r| r.get(0),
    )?;
    let queued = crate::igotify::enqueue(&tx)?;
    tx.commit()?;
    if queued {
        crate::igotify::wake();
    }
    let bytes = Bytes::from(body);
    if let Ok(text) = bytes.clone().try_into() {
        let _ = events.send(Event::Message(appid, text));
    }
    Ok(bytes)
}

pub async fn page(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
    Query(q): Query<Filters>,
) -> Result<Response> {
    let channel = who.channel_filter(q.appid)?;
    fetch(db, q, channel, View::Inbox).await
}
pub async fn app_page(
    State(db): State<Db>,
    Path(id): Path<i64>,
    Query(q): Query<Filters>,
) -> Result<Response> {
    fetch(db, q, Some(id), View::Inbox).await
}
pub async fn history(State(db): State<Db>, Query(q): Query<Filters>) -> Result<Response> {
    let id = q.appid;
    fetch(db, q, id, View::History).await
}
pub async fn trash(State(db): State<Db>, Query(q): Query<Filters>) -> Result<Response> {
    let id = q.appid;
    fetch(db, q, id, View::Trash).await
}
#[derive(Clone, Copy)]
enum View {
    Inbox,
    History,
    Trash,
}

async fn fetch(db: Db, q: Filters, app: Option<i64>, view: View) -> Result<Response> {
    let limit = q.limit.unwrap_or(100);
    let before = q.since.unwrap_or(0);
    if !(1..=200).contains(&limit) || before < 0 {
        return Err(bad("limit must be 1–200 and since nonnegative"));
    }
    let result = db
        .run(move |c| {
            if let Some(id) = app {
                exists(c, id)?;
            }
            let filter = if app.is_some() { "AND appid=?2" } else { "" };
            let visibility = match view {
                View::Inbox => "AND trashed_at IS NULL AND dismissed=0",
                View::History => "AND trashed_at IS NULL",
                View::Trash => "AND trashed_at IS NOT NULL",
            };
            let search = q.q.unwrap_or_default();
            let matching = if search.is_empty() { "" } else { "AND (instr(lower(title||' '||message),lower(?3))>0
                OR EXISTS(SELECT 1 FROM json_tree(extras,'$.rotify::embeds')
                    WHERE key IN ('title','description','name','value','text') AND instr(lower(atom),lower(?3))>0))" };
            let sql = format!("SELECT id,{MESSAGE},dismissed,trashed_at FROM messages WHERE id<?1 {filter} {visibility} {matching} ORDER BY id DESC LIMIT ?4");
            let mut stmt = c.prepare(&sql)?;
            let mut rows = stmt.query(params![if before == 0 { i64::MAX } else { before }, app, search, limit + 1])?;
            // Build one wire buffer, never an in-memory history. Use smaller pages
            // for very large messages; the ordinary next cursor still works.
            let mut body = String::from("{\"messages\":[");
            let (mut size, mut last, mut more) = (0, 0, false);
            while let Some(row) = rows.next()? {
                if size == limit || body.len() >= 512 * 1024 {
                    more = true;
                    break;
                }
                if size > 0 {
                    body.push(',')
                }
                last = row.get::<_, i64>(0)?;
                body.push_str(&row.get::<_, String>(1)?);
                if row.get::<_, bool>(2)? {
                    body.pop();
                    body.push_str(",\"dismissed\":true}");
                }
                if let Some(date) = row.get::<_,Option<String>>(3)? {
                    body.pop();
                    write!(body,",\"trashedAt\":{}}}",json!(date)).unwrap();
                }
                size += 1;
            }
            let mut next = String::new();
            if more {
                let base = match (view, app) {
                    (View::History, Some(id)) => format!("/api/history?appid={id}&"),
                    (View::History, None) => "/api/history?".to_owned(),
                    (View::Trash, Some(id)) => format!("/api/trash?appid={id}&"),
                    (View::Trash, None) => "/api/trash?".to_owned(),
                    (View::Inbox, Some(id)) => format!("/application/{id}/message?"),
                    (View::Inbox, None) => "/message?".to_owned(),
                };
                next = format!("{base}limit={limit}&since={last}");
                if !search.is_empty() {
                    next.push_str("&q=");
                    for b in search.bytes() {
                        write!(next, "%{b:02X}").unwrap();
                    }
                }
            }
            let paging = json!({"limit":limit,"since":last,"size":size,"next":next});
            write!(body, "],\"paging\":{paging}}}").unwrap();
            Ok(body)
        })
        .await?;
    Ok(json_body(result))
}
fn exists(db: &Connection, id: i64) -> Result<()> {
    Ok(db.query_row("SELECT 1 FROM applications WHERE id=?", [id], |_| Ok(()))?)
}
const TRASH: &str =
    "UPDATE messages SET trashed_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE trashed_at IS NULL";
pub async fn clear(State(db): State<Db>) -> Result<()> {
    db.update("history", |c| {
        c.execute(TRASH, [])?;
        Ok(())
    })
    .await
}
pub async fn clear_app(State(db): State<Db>, Path(id): Path<i64>) -> Result<()> {
    db.update("history", move |c| {
        exists(c, id)?;
        c.execute(&format!("{TRASH} AND appid=?"), [id])?;
        Ok(())
    })
    .await
}
pub async fn trash_one(State(db): State<Db>, Path(id): Path<i64>) -> Result<()> {
    db.update("history", move |c| {
        changed(c.execute(&format!("{TRASH} AND id=?"), [id])?)
    })
    .await
}
pub async fn restore_trashed(State(db): State<Db>, Path(id): Path<i64>) -> Result<()> {
    db.update("history", move |c| {
        changed(c.execute(
            "UPDATE messages SET trashed_at=NULL WHERE id=? AND trashed_at IS NOT NULL",
            [id],
        )?)
    })
    .await
}
pub async fn restore_all(State(db): State<Db>) -> Result<()> {
    db.update("history", |c| {
        c.execute(
            "UPDATE messages SET trashed_at=NULL WHERE trashed_at IS NOT NULL",
            [],
        )?;
        Ok(())
    })
    .await
}
pub async fn dismiss(State(db): State<Db>, Path(id): Path<i64>) -> Result<()> {
    db.update("history", move |c| {
        changed(c.execute(
            "UPDATE messages SET dismissed=1 WHERE id=? AND dismissed=0 AND trashed_at IS NULL",
            [id],
        )?)
    })
    .await
}
pub async fn restore(State(db): State<Db>, Path(id): Path<i64>) -> Result<()> {
    db.update("history", move |c| {
        changed(c.execute(
            "UPDATE messages SET dismissed=0 WHERE id=? AND trashed_at IS NULL",
            [id],
        )?)
    })
    .await
}
#[derive(Deserialize)]
pub struct Read {
    id: i64,
}
pub async fn read(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
    Path(app): Path<i64>,
    Json(read): Json<Read>,
) -> Result<()> {
    db.update("read", move |c| {
        changed(c.execute(
            "INSERT INTO reads(owner,appid,last_read) SELECT ?3,?2,?1
        WHERE EXISTS(SELECT 1 FROM messages WHERE id=?1 AND appid=?2)
        ON CONFLICT(owner,appid) DO UPDATE SET last_read=max(last_read,excluded.last_read)",
            params![read.id, app, who.uid],
        )?)
    })
    .await
}
