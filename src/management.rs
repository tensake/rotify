use crate::{
    auth::{self, Identity},
    db::{Db, Event, Result, bad, changed, list},
};
use axum::{
    Extension, Json,
    extract::{Multipart, Path, State},
    http::header,
    response::{IntoResponse, Response},
};
use rusqlite::{Connection, Row, params};
use serde::Deserialize;
use serde_json::{Value, json};

const APPS: &str =
    "SELECT id,name,description,priority,token,created,sort_key,image,last_used FROM applications";

fn app_row(r: &Row, include_token: bool) -> rusqlite::Result<Value> {
    let mut v = json!({"id":r.get::<_,i64>(0)?, "name":r.get::<_,String>(1)?,
        "description":r.get::<_,String>(2)?, "defaultPriority":r.get::<_,i64>(3)?,
        "createdAt":r.get::<_,String>(5)?,
        "sortKey":r.get::<_,String>(6)?, "image":r.get::<_,String>(7)?, "internal":false});
    if include_token {
        v["token"] = r.get::<_, String>(4)?.into();
    }
    if let Some(date) = r.get::<_, Option<String>>(8)? {
        v["lastUsed"] = date.into()
    }
    Ok(v)
}
fn app(c: &Connection, id: i64, include_token: bool) -> Result<Json<Value>> {
    Ok(Json(c.query_row(
        &format!("{APPS} WHERE id=?"),
        [id],
        |r| app_row(r, include_token),
    )?))
}
pub async fn apps(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
) -> Result<Json<Vec<Value>>> {
    db.run(move |c| {
        who.require_current(c)?;
        list(c, &format!("{APPS} ORDER BY sort_key,id"), |r| {
            app_row(r, who.interactive())
        })
    })
    .await
}
pub async fn channels(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
) -> Result<Json<Vec<Value>>> {
    db.run(move|c| {
        who.require_current(c)?;
        let mut stmt=c.prepare(
            "SELECT id,name,description,priority,token,created,sort_key,image,last_used,coalesce(r.last_read,0),
        (SELECT count(*) FROM messages WHERE appid=a.id AND id>coalesce(r.last_read,0) AND dismissed=0 AND trashed_at IS NULL),coalesce(group_id,0),
        (SELECT token FROM listeners WHERE appid=a.id)
        FROM applications a LEFT JOIN reads r ON r.appid=a.id AND r.owner=? ORDER BY sort_key,id")?;
        let rows=stmt.query_map([who.uid],
            |r| {
                let mut v = app_row(r, who.interactive())?;
                v["lastRead"] = r.get::<_, i64>(9)?.into();
                v["unread"] = r.get::<_, i64>(10)?.into();
                v["groupId"] = r.get::<_,i64>(11)?.into();
                if who.interactive() && let Some(token)=r.get::<_,Option<String>>(12)? {
                    v["listenerToken"]=token.into();
                }
                Ok(v)
            },
        )?.collect::<rusqlite::Result<_>>()?;
        Ok(Json(rows))
    })
    .await
}

#[derive(Deserialize)]
pub struct Group {
    name: String,
}

pub async fn groups(State(db): State<Db>) -> Result<Json<Vec<Value>>> {
    db.run(|c| {
        list(c, "SELECT id,name FROM channel_groups ORDER BY id", |r| {
            Ok(json!({"id":r.get::<_,i64>(0)?,"name":r.get::<_,String>(1)?}))
        })
    })
    .await
}
pub async fn create_group(State(db): State<Db>, Json(g): Json<Group>) -> Result<Json<Value>> {
    db.update("channels", move |c| {
        c.execute(
            "INSERT INTO channel_groups(name) VALUES(?)",
            [name(&g.name)?],
        )?;
        Ok(Json(
            json!({"id":c.last_insert_rowid(),"name":g.name.trim()}),
        ))
    })
    .await
}
pub async fn rename_group(
    State(db): State<Db>,
    Path(id): Path<i64>,
    Json(g): Json<Group>,
) -> Result<()> {
    db.update("channels", move |c| {
        changed(c.execute(
            "UPDATE channel_groups SET name=? WHERE id=?",
            params![name(&g.name)?, id],
        )?)
    })
    .await
}
pub async fn delete_group(State(db): State<Db>, Path(id): Path<i64>) -> Result<()> {
    db.update("channels", move |c| {
        changed(c.execute("DELETE FROM channel_groups WHERE id=?", [id])?)
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Move {
    group_id: i64,
    before: Option<i64>,
}

// Anchor a move to a live destination rather than accepting a stale list
// from the browser. Keep Gotify sort keys usable by other clients.
pub async fn move_channel(
    State(db): State<Db>,
    Path(id): Path<i64>,
    Json(m): Json<Move>,
) -> Result<()> {
    db.update("channels", move |c| {
        let tx = c.transaction()?;
        changed(tx.execute(
            "UPDATE applications SET group_id=nullif(?,0) WHERE id=?",
            params![m.group_id, id],
        )?)?;
        let mut order = tx
            .prepare(
                "SELECT id,coalesce(group_id,0) FROM applications WHERE id!=? ORDER BY sort_key,id",
            )?
            .query_map([id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let pos = match m.before {
            Some(target) => order
                .iter()
                .position(|&row| row == (target, m.group_id))
                .ok_or(bad("Destination changed; try again"))?,
            None => order.len(),
        };
        order.insert(pos, (id, m.group_id));
        {
            let mut update =
                tx.prepare("UPDATE applications SET sort_key=?1 WHERE id=?2 AND sort_key!=?1")?;
            for (i, (key, _)) in order.into_iter().enumerate() {
                update.execute(params![format!("a{i:010}"), key])?;
            }
        }
        Ok(tx.commit()?)
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppParams {
    name: String,
    description: Option<String>,
    default_priority: Option<i64>,
    sort_key: Option<String>,
    group_id: Option<i64>,
}
fn name(s: &str) -> Result<&str> {
    let s = s.trim();
    if s.is_empty() || s.len() > 128 {
        Err(bad("Name must be 1–128 bytes"))
    } else {
        Ok(s)
    }
}

pub async fn create_app(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
    Json(a): Json<AppParams>,
) -> Result<Json<Value>> {
    db.update("channels", move |c| {
        who.require_current(c)?;
        c.execute(
            "INSERT INTO applications(name,description,priority,sort_key,group_id) VALUES(?,?,?,coalesce(?,(SELECT printf('b%010d',coalesce(max(id),0)) FROM applications)),nullif(?,0))",
            params![name(&a.name)?, a.description.unwrap_or_default(), a.default_priority.unwrap_or(0), a.sort_key,a.group_id],
        )?;
        app(c, c.last_insert_rowid(), true)
    })
    .await
}
pub async fn edit_app(
    State(db): State<Db>,
    Path(id): Path<i64>,
    Json(a): Json<AppParams>,
) -> Result<Json<Value>> {
    db.update("channels", move |c| {
        changed(c.execute(
            "UPDATE applications SET name=?,description=coalesce(?,description),
            priority=coalesce(?,priority),sort_key=coalesce(?,sort_key),
            group_id=nullif(coalesce(?,group_id),0) WHERE id=?",
            params![
                name(&a.name)?,
                a.description,
                a.default_priority,
                a.sort_key,
                a.group_id,
                id
            ],
        )?)?;
        app(c, id, false)
    })
    .await
}
pub async fn delete_app(State(db): State<Db>, Path(id): Path<i64>) -> Result<()> {
    db.update("channels", move |c| {
        changed(c.execute("DELETE FROM applications WHERE id=?", [id])?)
    })
    .await
}
pub async fn set_listener(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
    Path(id): Path<i64>,
) -> Result<Json<Value>> {
    db.update("channels", move |c| {
        who.require_current(c)?;
        let token: String = c.query_row(
            "INSERT OR REPLACE INTO listeners(appid) VALUES(?) RETURNING token",
            [id],
            |r| r.get(0),
        )?;
        Ok(Json(json!({"token":token})))
    })
    .await
}
pub async fn revoke_listener(State(db): State<Db>, Path(id): Path<i64>) -> Result<()> {
    db.update("channels", move |c| {
        changed(c.execute("DELETE FROM listeners WHERE appid=?", [id])?)
    })
    .await
}
pub async fn rotate(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> Result<Json<Value>> {
    if body["regenerateToken"] != true {
        return Err(bad("Set regenerateToken to true"));
    }
    db.update("channels", move |c| {
        who.require_current(c)?;
        let token: String = c.query_row("UPDATE applications SET token='A'||lower(hex(randomblob(16))) WHERE id=? RETURNING token", [id], |r| r.get(0))?;
        Ok(Json(json!({"regenerateToken":{"token":token}})))
    })
    .await
}

pub async fn icon(
    State(db): State<Db>,
    Path(id): Path<i64>,
    mut upload: Multipart,
) -> Result<Json<Value>> {
    let invalid = || bad("Upload a PNG, JPEG, WebP or GIF in 'file' (1 MiB request limit)");
    while let Some(field) = upload.next_field().await.map_err(|_| invalid())? {
        if field.name() != Some("file") {
            continue;
        }
        let data = field.bytes().await.map_err(|_| invalid())?;
        let (mime, ext) = crate::attachments::image_type(&data).ok_or_else(invalid)?;
        return db
            .update("channels", move |c| {
                let tx = c.transaction()?;
                let key: String =
                    tx.query_row("SELECT lower(hex(randomblob(10)))||'.'||?", [ext], |r| {
                        r.get(0)
                    })?;
                changed(tx.execute(
                    "UPDATE applications SET image='image/'||? WHERE id=?",
                    params![key, id],
                )?)?;
                tx.execute("DELETE FROM images WHERE appid=?", [id])?;
                tx.execute(
                    "INSERT INTO images VALUES(?,?,?,?)",
                    params![key, id, mime, &data[..]],
                )?;
                tx.commit()?;
                app(c, id, false)
            })
            .await;
    }
    Err(invalid())
}
pub async fn clear_icon(State(db): State<Db>, Path(id): Path<i64>) -> Result<()> {
    db.update("channels", move |c| {
        let tx = c.transaction()?;
        changed(tx.execute("UPDATE applications SET image='' WHERE id=?", [id])?)?;
        tx.execute("DELETE FROM images WHERE appid=?", [id])?;
        tx.commit()?;
        Ok(())
    })
    .await
}
pub async fn image(State(db): State<Db>, Path(key): Path<String>) -> Result<Response> {
    let (mime, data): (String, Vec<u8>) = db
        .run(move |c| {
            Ok(
                c.query_row("SELECT mime,data FROM images WHERE key=?", [key], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?,
            )
        })
        .await?;
    Ok(([(header::CONTENT_TYPE, mime)], data).into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Client {
    name: String,
    #[serde(default)]
    expires_after_inactivity_seconds: u32,
}
fn client_row(r: &Row) -> rusqlite::Result<Value> {
    let token: String = r.get(2)?;
    let mut v = json!({"id":r.get::<_,i64>(0)?,"name":r.get::<_,String>(1)?,
        "expiresAfterInactivitySeconds":r.get::<_,i64>(3)?,"createdAt":r.get::<_,String>(4)?,
        "lastUsed":r.get::<_,String>(5)?,"expiresAt":r.get::<_,Option<String>>(6)?});
    if token.starts_with('C') {
        v["token"] = token.into()
    } else {
        v["browser"] = true.into()
    }
    Ok(v)
}
const CLIENT_FIELDS: &str =
    "id,name,token,ttl,created,strftime('%Y-%m-%dT%H:%M:%SZ',seen,'unixepoch'),
    CASE WHEN ttl>0 THEN strftime('%Y-%m-%dT%H:%M:%SZ',seen+ttl,'unixepoch') END";
pub async fn clients(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
) -> Result<Json<Vec<Value>>> {
    db.run(move |c| {
        who.require_current(c)?;
        let mut stmt = c.prepare(&format!(
            "SELECT {CLIENT_FIELDS},EXISTS(SELECT 1 FROM ios_devices WHERE client=clients.id)
          FROM clients WHERE owner=? AND (ttl=0 OR seen+ttl>unixepoch()) ORDER BY id"
        ))?;
        let rows = stmt
            .query_map([who.uid], |r| {
                let mut v = client_row(r)?;
                if r.get::<_, bool>(7)? {
                    v["iGotify"] = true.into();
                }
                Ok(v)
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Json(rows))
    })
    .await
}
pub async fn create_client(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
    Json(v): Json<Client>,
) -> Result<Json<Value>> {
    db.run(move |c| {
        who.require_current(c)?;
        Ok(Json(c.query_row(
            &format!("INSERT INTO clients(name,ttl,owner,seen) VALUES(?,?,?,unixepoch()) RETURNING {CLIENT_FIELDS}"),
            params![name(&v.name)?, v.expires_after_inactivity_seconds,who.uid],
            client_row,
        )?))
    })
    .await
}
pub async fn edit_client(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
    Path(id): Path<i64>,
    Json(v): Json<Client>,
) -> Result<Json<Value>> {
    db.run(move |c| {
        who.require_current(c)?;
        let mut value = c.query_row(
            &format!("UPDATE clients SET name=?,ttl=? WHERE id=? AND owner=? AND token LIKE 'C%' AND (ttl=0 OR seen+ttl>unixepoch()) RETURNING {CLIENT_FIELDS}"),
            params![name(&v.name)?, v.expires_after_inactivity_seconds, id,who.uid],
            client_row,
        )?;
        value.as_object_mut().unwrap().remove("token");
        Ok(Json(value))
    })
    .await
}
pub async fn delete_client(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
    Path(id): Path<i64>,
) -> Result<()> {
    db.dispatch(move |c, events| {
        who.require_current(c)?;
        changed(c.execute("DELETE FROM clients WHERE id=? AND owner=?", [id, who.uid])?)?;
        let _ = events.send(Event::Recheck);
        Ok(())
    })
    .await
}

#[derive(Deserialize)]
pub struct User {
    name: String,
    admin: bool,
    pass: Option<String>,
}
fn user_row(r: &Row) -> rusqlite::Result<Value> {
    Ok(
        json!({"id":r.get::<_,i64>(0)?,"name":r.get::<_,String>(1)?,"admin":r.get::<_,bool>(2)?,"createdAt":r.get::<_,String>(3)?}),
    )
}
pub async fn users(State(db): State<Db>) -> Result<Json<Vec<Value>>> {
    db.run(|c| {
        list(
            c,
            "SELECT id,name,admin,created FROM users ORDER BY id",
            user_row,
        )
    })
    .await
}
pub async fn user(State(db): State<Db>, Path(id): Path<i64>) -> Result<Json<Value>> {
    db.run(move |c| {
        Ok(Json(c.query_row(
            "SELECT id,name,admin,created FROM users WHERE id=?",
            [id],
            user_row,
        )?))
    })
    .await
}
pub async fn create_user(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
    Json(v): Json<User>,
) -> Result<Json<Value>> {
    let hash = auth::hash(v.pass.ok_or(bad("Password required"))?).await?;
    db.run(move |c| {
        who.require_current(c)?;
        Ok(Json(c.query_row(
            "INSERT INTO users(name,admin,password_hash) VALUES(?,?,?) RETURNING id,name,admin,created",
            params![name(&v.name)?, v.admin,hash],
            user_row,
        )?))
    })
    .await
}
pub async fn edit_user(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
    Path(id): Path<i64>,
    Json(v): Json<User>,
) -> Result<Json<Value>> {
    if id == 1 && !v.admin {
        return Err(bad("The owner must remain an administrator"));
    }
    if who.uid == id && v.pass.is_some() {
        return Err(bad("Use the password change endpoint"));
    }
    let hash = match v.pass {
        Some(pass) => Some(auth::hash(pass).await?),
        None => None,
    };
    db.dispatch(move |c,events| {
        who.require_current(c)?;
        let tx=c.transaction()?;
        let user=tx.query_row(
            "UPDATE users SET name=?,admin=?,password_hash=coalesce(?3,password_hash),auth_version=auth_version+(?3 IS NOT NULL) WHERE id=?4 RETURNING id,name,admin,created",
            params![name(&v.name)?, v.admin,hash,id],
            user_row,
        )?;
        if hash.is_some(){tx.execute("DELETE FROM clients WHERE owner=?",[id])?;}
        tx.commit()?;
        let _=events.send(Event::Recheck);
        Ok(Json(user))
    })
    .await
}
pub async fn delete_user(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
    Path(id): Path<i64>,
) -> Result<()> {
    if id == 1 {
        return Err(bad("Cannot delete the local user"));
    }
    db.dispatch(move |c, events| {
        who.require_current(c)?;
        let tx = c.transaction()?;
        changed(tx.execute("DELETE FROM users WHERE id=?", [id])?)?;
        // All members could copy every integration key. Replace listener IDs
        // as well so open streams cannot follow the replacement token.
        tx.execute(
            "UPDATE applications SET token='A'||lower(hex(randomblob(16)))",
            [],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO listeners(appid) SELECT appid FROM listeners",
            [],
        )?;
        tx.execute(
            "UPDATE incoming_hooks SET token=lower(hex(randomblob(34)))",
            [],
        )?;
        tx.commit()?;
        let _ = events.send(Event::Recheck);
        let _ = events.send(Event::Refresh("channels"));
        Ok(())
    })
    .await
}

#[derive(Deserialize)]
pub struct Profile {
    #[serde(rename = "displayName")]
    display_name: String,
}
pub async fn update_profile(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
    Json(body): Json<Profile>,
) -> Result<Json<Value>> {
    db.run(move |c| {
        c.execute(
            "UPDATE users SET display_name=? WHERE id=?",
            params![name(&body.display_name)?, who.uid],
        )?;
        Ok(Json(auth::profile(c, who.uid, who.client)?))
    })
    .await
}
pub async fn upload_avatar(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
    mut upload: Multipart,
) -> Result<Json<Value>> {
    let invalid = || bad("Choose a PNG, JPEG, WebP or GIF under 1 MiB");
    let field = upload
        .next_field()
        .await
        .map_err(|_| invalid())?
        .ok_or_else(invalid)?;
    let data = field.bytes().await.map_err(|_| invalid())?;
    let (mime, _) = crate::attachments::image_type(&data).ok_or_else(invalid)?;
    db.run(move |c| {
        c.execute(
            "INSERT OR REPLACE INTO avatars VALUES(?,?,?,lower(hex(randomblob(8))))",
            params![who.uid, mime, &data[..]],
        )?;
        Ok(Json(auth::profile(c, who.uid, who.client)?))
    })
    .await
}
pub async fn remove_avatar(
    State(db): State<Db>,
    Extension(who): Extension<Identity>,
) -> Result<Json<Value>> {
    db.run(move |c| {
        c.execute("DELETE FROM avatars WHERE user_id=?", [who.uid])?;
        Ok(Json(auth::profile(c, who.uid, who.client)?))
    })
    .await
}
pub async fn avatar(State(db): State<Db>, Extension(who): Extension<Identity>) -> Result<Response> {
    let (mime, data): (String, Vec<u8>) = db
        .run(move |c| {
            Ok(c.query_row(
                "SELECT mime,data FROM avatars WHERE user_id=?",
                [who.uid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .await?;
    Ok(([(header::CONTENT_TYPE, mime)], data).into_response())
}
