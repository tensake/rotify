use axum::extract::ws::Utf8Bytes;
use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use rusqlite::Connection;
use serde_json::{Value, json};
use tokio::sync::{broadcast, mpsc, oneshot};

pub struct Error(pub StatusCode, pub &'static str);
pub type Result<T> = std::result::Result<T, Error>;
pub const MISSING: Error = Error(StatusCode::NOT_FOUND, "Not found");
pub fn bad(message: &'static str) -> Error {
    Error(StatusCode::BAD_REQUEST, message)
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        match e {
            rusqlite::Error::QueryReturnedNoRows => MISSING,
            _ if e.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) => {
                bad("Invalid reference or duplicate name")
            }
            _ => {
                eprintln!("SQLite: {e}");
                Error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Database operation failed",
                )
            }
        }
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (
            self.0,
            Json(json!({"error":self.0.canonical_reason().unwrap_or("Error"),
            "errorCode":self.0.as_u16(), "errorDescription":self.1})),
        )
            .into_response()
    }
}

pub fn changed(rows: usize) -> Result<()> {
    if rows == 0 { Err(MISSING) } else { Ok(()) }
}

pub fn list(
    db: &Connection,
    sql: &str,
    map: impl FnMut(&rusqlite::Row) -> rusqlite::Result<Value>,
) -> Result<Json<Vec<Value>>> {
    let mut stmt = db.prepare(sql)?;
    let rows = stmt.query_map([], map)?.collect::<rusqlite::Result<_>>()?;
    Ok(Json(rows))
}

// Only message events belong on Gotify's /stream. Browser-only invalidations
// share the same bounded ring, but are filtered before sending to legacy clients.
#[derive(Clone)]
pub enum Event {
    Recheck,
    Message(i64, Utf8Bytes),
    Update(Utf8Bytes),
    Refresh(&'static str),
}
type Job = Box<dyn FnOnce(&mut Connection, &broadcast::Sender<Event>) + Send>;

#[derive(Clone)]
pub struct Db {
    jobs: mpsc::Sender<Job>,
    pub events: broadcast::Sender<Event>,
}

impl Db {
    pub fn open(file: &str) -> std::result::Result<Self, Box<dyn std::error::Error>> {
        let mut db = Connection::open(file)?;
        db.execute_batch(include_str!("schema.sql"))?;
        if db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? == 0 {
            db.execute_batch(include_str!("accounts.sql"))?;
        }
        if db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? == 1 {
            db.execute_batch(include_str!("channels.sql"))?;
        }
        if db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? == 2 {
            db.execute_batch(include_str!("trash.sql"))?;
        }
        if db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? == 3 {
            db.execute_batch(include_str!("security.sql"))?;
        }
        let (jobs, mut rx) = mpsc::channel::<Job>(16);
        let (events, _) = broadcast::channel(32);
        let tx = events.clone();
        std::thread::Builder::new()
            .name("sqlite".into())
            .spawn(move || {
                while let Some(job) = rx.blocking_recv() {
                    job(&mut db, &tx)
                }
            })?;
        Ok(Self { jobs, events })
    }

    pub async fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.dispatch(move |db, _| f(db)).await
    }

    pub async fn update<T: Send + 'static>(
        &self,
        event: &'static str,
        f: impl FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.dispatch(move |db, tx| {
            let result = f(db)?;
            let _ = tx.send(Event::Refresh(event));
            Ok(result)
        })
        .await
    }

    pub async fn dispatch<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Connection, &broadcast::Sender<Event>) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let (tx, rx) = oneshot::channel();
        self.jobs
            .try_send(Box::new(move |db, events| {
                let _ = tx.send(f(db, events));
            }))
            .map_err(|_| {
                Error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "Database busy; retry shortly",
                )
            })?;
        rx.await
            .map_err(|_| Error(StatusCode::INTERNAL_SERVER_ERROR, "Database worker stopped"))?
    }

    pub async fn finish(
        &self,
        f: impl FnOnce(&mut Connection, &broadcast::Sender<Event>) -> Result<()> + Send + 'static,
    ) -> Result<()> {
        let (tx, rx) = oneshot::channel();
        let stopped = || Error(StatusCode::INTERNAL_SERVER_ERROR, "Database worker stopped");
        self.jobs
            .send(Box::new(move |db, events| {
                let _ = tx.send(f(db, events));
            }))
            .await
            .map_err(|_| stopped())?;
        rx.await.map_err(|_| stopped())?
    }
}
