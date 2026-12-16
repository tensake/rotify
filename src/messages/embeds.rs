//! The same rich-embed format is accepted through Gotify and Discord.
use super::Input;
use crate::db::{Result, bad};
use axum::http::Uri;
use rusqlite::Connection;
use serde_json::Value;

pub(super) fn web_url(s: &str) -> bool {
    s.len() <= 2048
        && s.parse::<Uri>().is_ok_and(|u| {
            matches!(u.scheme_str(), Some("http" | "https"))
                && u.host().is_some_and(|h| !h.is_empty())
        })
}

fn url(value: &Value, files: &[Value]) -> Result<()> {
    if let Some(s) = value.as_str() {
        if web_url(s) {
            return Ok(());
        }
        if let Some(name) = s.strip_prefix("attachment://")
            && !name.is_empty()
            && files.iter().filter(|f| f["filename"] == name).count() == 1
        {
            return Ok(());
        }
    }
    Err(bad(
        "Use an HTTP(S) URL or a unique attached image filename",
    ))
}

fn text(value: &Value, max: usize) -> Result<usize> {
    let n = value
        .as_str()
        .ok_or(bad("Expected embed text"))?
        .trim()
        .encode_utf16()
        .count();
    if !(1..=max).contains(&n) {
        return Err(bad("Empty or oversized embed text"));
    }
    Ok(n)
}

fn validate(db: &Connection, e: &Value, files: &[Value]) -> Result<usize> {
    let mut count = 0;
    for (key, max) in [("title", 256), ("description", 4096)] {
        if let Some(v) = e.get(key) {
            count += text(v, max)?;
        }
    }
    if let Some(v) = e.get("url") {
        url(v, &[])?;
    }
    if let Some(v) = e.get("color")
        && v.as_u64().is_none_or(|c| c > 0xffffff)
    {
        return Err(bad("Expected a 24-bit RGB color"));
    }
    if let Some(v) = e.get("timestamp") {
        let ts = v.as_str().unwrap_or("");
        if ts.len() > 40
            || ts.as_bytes().get(10) != Some(&b'T')
            || !db.query_row("SELECT datetime(?) IS NOT NULL", [ts], |r| {
                r.get::<_, bool>(0)
            })?
        {
            return Err(bad("Expected an ISO 8601 timestamp"));
        }
    }
    for (key, field, max) in [("author", "name", 256), ("footer", "text", 2048)] {
        if let Some(v) = e.get(key) {
            count += text(&v[field], max)?;
            if let Some(icon) = v.get("icon_url") {
                url(icon, files)?;
            }
        }
    }
    if let Some(v) = e["author"].get("url") {
        url(v, &[])?;
    }
    for key in ["image", "thumbnail"] {
        if let Some(v) = e.get(key) {
            url(&v["url"], files)?;
            if let Some(alt) = v.get("description") {
                text(alt, 1024)?;
            }
        }
    }
    if let Some(v) = e.get("fields") {
        let fields = v
            .as_array()
            .filter(|a| a.len() <= 25)
            .ok_or(bad("Use up to 25 fields per embed"))?;
        for f in fields {
            count += text(&f["name"], 256)? + text(&f["value"], 1024)?;
            if f.get("inline").is_some_and(|v| !v.is_boolean()) {
                return Err(bad("Expected a boolean inline flag"));
            }
        }
    }
    if count == 0
        && e.get("image").is_none()
        && e.get("thumbnail").is_none()
        && e.get("timestamp").is_none()
    {
        return Err(bad("Empty embed"));
    }
    Ok(count)
}

pub(super) fn prepare(db: &Connection, data: &mut Input, files: &[Value]) -> Result<()> {
    let mut preview = None;
    let needs_preview = data.message.trim().is_empty();
    if let Some(embeds) = data.extras.get("rotify::embeds") {
        let list = embeds
            .as_array()
            .filter(|a| a.len() <= 10)
            .ok_or(bad("Use up to 10 embeds"))?;
        let mut total = 0;
        for e in list {
            total += validate(db, e, files)?;
            if total > 6000 {
                return Err(bad("Embeds exceed 6000 characters combined"));
            }
            if needs_preview && preview.is_none() {
                preview = [
                    &e["title"],
                    &e["description"],
                    &e["fields"][0]["value"],
                    &e["author"]["name"],
                    &e["footer"]["text"],
                ]
                .into_iter()
                .find_map(Value::as_str);
            }
        }
        if needs_preview && !list.is_empty() {
            data.message = preview
                .unwrap_or("Rich embed")
                .trim()
                .chars()
                .take(256)
                .collect();
            data.extras.insert("rotify::fallback".into(), true.into());
            return Ok(());
        }
    }
    if needs_preview && files.is_empty() {
        return Err(bad("Message, embed or image is required"));
    }
    Ok(())
}
