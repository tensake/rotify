use crate::db::{Db, Error, Event, Result, bad};
use axum::{
    Json,
    extract::{Path, State},
    http::{StatusCode, Uri},
};
use rusqlite::{Connection, params};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, sync::OnceLock};
use tokio::sync::{Semaphore, SemaphorePermit, broadcast};

// The sender can reference a configured destination, never supply an arbitrary
// URL or headers for the server to fetch. Only names go to clients.
static HOOKS: OnceLock<BTreeMap<String, String>> = OnceLock::new();
static SLOTS: Semaphore = Semaphore::const_new(2);

pub fn configure() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let config = std::env::var("ROTIFY_WEBHOOKS").unwrap_or_else(|_| "{}".into());
    let hooks: BTreeMap<String, String> = serde_json::from_str(&config)?;
    for (name, url) in &hooks {
        let uri: Uri = url.parse()?;
        if name.trim().is_empty()
            || name.len() > 80
            || uri.host().is_none()
            || !matches!(uri.scheme_str(), Some("http" | "https"))
            || uri.authority().is_some_and(|a| a.as_str().contains('@'))
        {
            return Err("Invalid ROTIFY_WEBHOOKS name or URL".into());
        }
    }
    HOOKS.set(hooks).map_err(|_| "Hooks already configured")?;
    Ok(())
}

pub async fn names() -> Json<Vec<&'static String>> {
    Json(HOOKS.get().unwrap().keys().collect())
}

#[derive(Deserialize)]
struct Actions {
    webhook: Option<String>,
    buttons: Vec<Button>,
    #[serde(default)]
    context: Value,
}
#[derive(Deserialize)]
struct Button {
    label: String,
    value: String,
}
impl Actions {
    fn target(&self) -> Result<Option<&'static String>> {
        self.webhook
            .as_ref()
            .map(|name| {
                HOOKS
                    .get()
                    .unwrap()
                    .get(name)
                    .ok_or(bad("Unknown webhook. Configure ROTIFY_WEBHOOKS first."))
            })
            .transpose()
    }
}

pub fn validate(extras: &Map<String, Value>) -> Result<()> {
    if let Some(data) = extras.get("rotify::actions") {
        let actions: Actions =
            Actions::deserialize(data).map_err(|_| bad("Expected buttons with label and value"))?;
        actions.target()?;
        if !(1..=8).contains(&actions.buttons.len()) {
            return Err(bad("Use 1–8 buttons"));
        }
        for (i, b) in actions.buttons.iter().enumerate() {
            if b.label.trim().is_empty()
                || b.label.len() > 128
                || b.value.trim().is_empty()
                || b.value.len() > 256
                || actions.buttons[..i].iter().any(|p| p.value == b.value)
            {
                return Err(bad("Each button needs a short label and unique value"));
            }
        }
    }
    if let Some(fields) = extras.get("rotify::fields") {
        let list = fields
            .as_array()
            .ok_or(bad("Expected an array of fields"))?;
        if list.len() > 24
            || list
                .iter()
                .any(|f| !f["name"].is_string() || !f["value"].is_string())
        {
            return Err(bad("Use up to 24 fields with name and value strings"));
        }
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct Choice {
    value: String,
    #[serde(default)]
    retry: bool,
}

pub async fn respond(
    State(db): State<Db>,
    Path(id): Path<i64>,
    Json(choice): Json<Choice>,
) -> Result<Json<Value>> {
    // Finish the state transition even if the user closes the tab.
    tokio::spawn(deliver(db, id, choice))
        .await
        .map_err(|_| Error(StatusCode::INTERNAL_SERVER_ERROR, "Delivery stopped"))?
}

struct Callback {
    url: &'static String,
    _permit: SemaphorePermit<'static>,
    payload: Value,
}

fn save(c: &Connection, id: i64, response: &Value) -> Result<()> {
    c.execute(
        "UPDATE messages SET extras=json_set(extras,'$.rotify::response',json(?)) WHERE id=?",
        params![response.to_string(), id],
    )?;
    Ok(())
}

fn announce(events: &broadcast::Sender<Event>, id: i64, response: &Value) {
    let update = json!({"type":"response","id":id,"response":response});
    let _ = events.send(Event::Update(update.to_string().into()));
}

fn claim(
    c: &mut Connection,
    events: &broadcast::Sender<Event>,
    id: i64,
    choice: Choice,
) -> Result<(Value, Option<Callback>)> {
    let tx = c.transaction()?;
    let (appid,raw,at,key):(i64,String,String,String)=tx.query_row(
            "SELECT appid,coalesce(extras,'{}'),strftime('%Y-%m-%dT%H:%M:%fZ','now'),lower(hex(randomblob(16))) FROM messages WHERE id=? AND trashed_at IS NULL",
            [id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
    let extras: Value = serde_json::from_str(&raw).map_err(|_| bad("Invalid message extras"))?;
    let actions = Actions::deserialize(&extras["rotify::actions"])
        .map_err(|_| bad("No actions on this message"))?;
    let button = actions
        .buttons
        .iter()
        .find(|b| b.value == choice.value)
        .ok_or(bad("Unknown button"))?;
    let old = &extras["rotify::response"];
    let retry = old["status"] == "failed" && old["value"] == choice.value;
    if (!old.is_null() && !(retry && choice.retry)) || (old.is_null() && choice.retry) {
        return Err(Error(
            StatusCode::CONFLICT,
            "Already answered or retry unavailable",
        ));
    }
    let mut response = if retry {
        old.clone()
    } else {
        json!({"label":button.label,"value":button.value,"at":at,"eventId":key})
    };
    let job = if let Some(url) = actions.target()? {
        let permit = SLOTS
            .try_acquire()
            .map_err(|_| Error(StatusCode::SERVICE_UNAVAILABLE, "Webhook workers busy"))?;
        response["status"] = "sending".into();
        response.as_object_mut().unwrap().remove("httpStatus");
        tx.execute("INSERT INTO pending_callbacks VALUES(?)", [id])?;
        let payload = json!({"eventId":response["eventId"],"messageId":id,"appid":appid,"label":button.label,
                "value":button.value,"at":response["at"],"context":actions.context});
        Some(Callback {
            url,
            _permit: permit,
            payload,
        })
    } else {
        response["status"] = "recorded".into();
        None
    };
    save(&tx, id, &response)?;
    tx.commit()?;
    announce(events, id, &response);
    Ok((response, job))
}

async fn deliver(db: Db, id: i64, choice: Choice) -> Result<Json<Value>> {
    let (mut response, job) = db
        .dispatch(move |c, events| claim(c, events, id, choice))
        .await?;
    if let Some(job) = job {
        let status = tokio::task::spawn_blocking(move || {
            let Callback {
                url,
                _permit,
                payload,
            } = job;
            minreq::post(url)
                .with_header("Content-Type", "application/json")
                .with_header("Idempotency-Key", payload["eventId"].as_str().unwrap())
                .with_body(payload.to_string())
                .with_follow_redirects(false)
                .with_max_headers_size(16384)
                .with_max_status_line_length(1024)
                .with_timeout(10)
                .send_lazy()
                .ok()
                .map(|r| r.status_code)
        })
        .await
        .ok()
        .flatten();
        response["status"] = if matches!(status, Some(200..=299)) {
            "delivered"
        } else {
            "failed"
        }
        .into();
        response["httpStatus"] = json!(status);
        let result = response.clone();
        // Await queue capacity here: a completed callback must not be discarded
        // just because several requests arrived while the network was busy.
        db.finish(move |c, events| {
            let tx = c.transaction()?;
            save(&tx, id, &result)?;
            tx.execute("DELETE FROM pending_callbacks WHERE message_id=?", [id])?;
            tx.commit()?;
            announce(events, id, &result);
            Ok(())
        })
        .await?;
    }
    Ok(Json(response))
}
