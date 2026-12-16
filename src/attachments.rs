use crate::db::{Db, Error, Result, bad};
use axum::{
    body::Body,
    extract::{Path, State, multipart::Field},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use rusqlite::{Connection, params};
use std::io::{Read, Seek};
use tokio::io::AsyncWriteExt;

pub const MAX_BYTES: usize = 8 * 1024 * 1024;
const CHUNK: usize = 32 * 1024;
const STORAGE_ERROR: Error = Error(StatusCode::INTERNAL_SERVER_ERROR, "Image storage failed");

pub struct Upload {
    pub name: String,
    pub index: usize,
    file: std::fs::File,
    size: usize,
    mime: &'static str,
    ext: &'static str,
}

pub fn image_type(head: &[u8]) -> Option<(&'static str, &'static str)> {
    if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(("image/png", "png"))
    } else if head.starts_with(b"\xff\xd8\xff") {
        Some(("image/jpeg", "jpg"))
    } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        Some(("image/gif", "gif"))
    } else if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP") {
        Some(("image/webp", "webp"))
    } else {
        None
    }
}

// Multipart fields have no trustworthy size. Spool to an anonymous temporary
// file so a slow upload never owns the SQLite writer or an image-sized buffer.
pub async fn receive(mut field: Field<'_>, remaining: &mut usize) -> Result<Upload> {
    let name = field.file_name().unwrap_or_default().to_owned();
    let mut file = tokio::fs::File::from_std(tempfile::tempfile().map_err(|_| STORAGE_ERROR)?);
    let mut size = 0;
    let mut head = Vec::with_capacity(12);
    while let Some(chunk) = field
        .chunk()
        .await
        .map_err(|_| bad("Invalid or oversized image"))?
    {
        *remaining = remaining
            .checked_sub(chunk.len())
            .ok_or(bad("8 MiB image limit"))?;
        size += chunk.len();
        head.extend_from_slice(&chunk[..chunk.len().min(12 - head.len())]);
        file.write_all(&chunk).await.map_err(|_| STORAGE_ERROR)?;
    }
    let (mime, ext) = image_type(&head).ok_or(bad("Use PNG, JPEG, WebP or GIF"))?;
    file.flush().await.map_err(|_| STORAGE_ERROR)?;
    Ok(Upload {
        name,
        index: 0,
        file: file.into_std().await,
        size,
        mime,
        ext,
    })
}

impl Upload {
    pub fn metadata(&self) -> serde_json::Value {
        serde_json::json!({"filename":self.name,"size":self.size,"content_type":self.mime})
    }

    pub fn store(mut self, db: &Connection, message_id: i64) -> Result<String> {
        let key: String = db.query_row(
            "SELECT lower(hex(randomblob(16)))||'.'||?",
            [self.ext],
            |r| r.get(0),
        )?;
        db.execute(
            "INSERT INTO attachments VALUES(?,?,?,zeroblob(?))",
            params![key, message_id, self.mime, self.size as i64],
        )?;
        let mut blob =
            db.blob_open("main", "attachments", "data", db.last_insert_rowid(), false)?;
        self.file.rewind().map_err(|_| STORAGE_ERROR)?;
        let mut buf = [0; CHUNK];
        for offset in (0..self.size).step_by(CHUNK) {
            let part = &mut buf[..CHUNK.min(self.size - offset)];
            self.file.read_exact(part).map_err(|_| STORAGE_ERROR)?;
            blob.write_at(part, offset)?;
        }
        blob.close()?;
        Ok(format!("/attachments/{key}"))
    }
}

pub async fn download(
    State(db): State<Db>,
    axum::Extension(who): axum::Extension<crate::auth::Identity>,
    Path(key): Path<String>,
) -> Result<Response> {
    let (mime, size): (String, usize) = db
        .run({
            let key = key.clone();
            move |c| {
                Ok(c.query_row(
                    "SELECT mime,length(data) FROM attachments WHERE key=?1
                     AND (?2 IS NULL OR EXISTS(SELECT 1 FROM messages WHERE id=message_id AND appid=?2 AND trashed_at IS NULL))",
                    rusqlite::params![key,who.listener.map(|l|l.appid)],
                    |r| Ok((r.get(0)?, r.get::<_, u32>(1)? as usize)),
                )?)
            }
        })
        .await?;
    // Resolve by key for each chunk: a deleted rowid can be reused while a
    // browser is still reading. Never hold the worker while waiting for TCP.
    let stream =
        futures_util::stream::try_unfold((db, key, 0), move |(db, key, offset)| async move {
            if offset >= size {
                return Ok::<_, std::io::Error>(None);
            }
            let (key, bytes) = db
                .run(move |c| {
                    let rowid =
                        c.query_row("SELECT rowid FROM attachments WHERE key=?", [&key], |r| {
                            r.get(0)
                        })?;
                    let blob = c.blob_open("main", "attachments", "data", rowid, true)?;
                    let mut bytes = vec![0; CHUNK.min(size - offset)];
                    blob.read_at_exact(&mut bytes, offset)?;
                    Ok((key, bytes))
                })
                .await
                .map_err(|err| std::io::Error::other(err.1))?;
            let next = offset + bytes.len();
            Ok(Some((bytes, (db, key, next))))
        });
    Ok((
        [
            (header::CONTENT_TYPE, mime),
            (header::CONTENT_LENGTH, size.to_string()),
        ],
        Body::from_stream(stream),
    )
        .into_response())
}
