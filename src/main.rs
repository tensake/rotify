mod actions;
mod attachments;
mod auth;
mod db;
mod igotify;
mod management;
mod messages;

use axum::{
    Extension, Json, Router,
    extract::{
        DefaultBodyLimit, Query, Request, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{StatusCode, Uri, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{delete, get, post, put},
};
use db::{Db, Error, Event, MISSING, Result};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::sync::broadcast;

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    // A mostly untouched worker stack can otherwise fault in a whole 2 MiB
    // transparent huge page. Limit this to our process; older kernels may ignore it.
    #[cfg(target_os = "linux")]
    // SAFETY: PR_SET_THP_DISABLE takes an integer flag and three zero arguments.
    unsafe {
        libc::prctl(libc::PR_SET_THP_DISABLE, 1usize, 0usize, 0usize, 0usize);
    }
    // glibc normally raises this threshold after a large free, keeping later
    // Argon2 allocations in worker heaps. Map large buffers separately so
    // repeated sign-ins return their 19 MiB workspace to the OS each time.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    if std::env::var_os("MALLOC_MMAP_THRESHOLD_").is_none() {
        // SAFETY: called before starting any worker; both arguments are integers.
        unsafe {
            libc::mallopt(libc::M_MMAP_THRESHOLD, 128 * 1024);
        }
    }
    let file = std::env::var("ROTIFY_DB").unwrap_or_else(|_| "rotify.db".into());
    let addr = std::env::var("ROTIFY_BIND").unwrap_or_else(|_| "127.0.0.1:8585".into());
    let listener = tokio::net::TcpListener::bind(addr).await?;
    actions::configure()?;
    let db = Db::open(&file)?;
    auth::initialize(&db, &file, listener.local_addr()?.ip().is_loopback())
        .await
        .map_err(|e| e.1)?;
    igotify::start(db.clone())?;
    println!(
        "Rotify http://{}  •  {}  •  local authentication",
        listener.local_addr()?,
        file
    );
    axum::serve(listener, routes(db.clone()).with_state(db)).await?;
    Ok(())
}

fn routes(db: Db) -> Router<Db> {
    use management::*;
    Router::new()
        .route("/", get(async || Html(include_str!("../web/index.html"))))
        .route(
            "/ui.css",
            get(async || {
                (
                    [(header::CONTENT_TYPE, "text/css")],
                    include_str!("../web/ui.css"),
                )
            }),
        )
        .route(
            "/ui.js",
            get(async || {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    include_str!("../web/ui.js"),
                )
            }),
        )
        .route("/health", get(health))
        .route(
            "/embeds.js",
            get(async || {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    include_str!("../web/embeds.js"),
                )
            }),
        )
        .route(
            "/editor.js",
            get(async || {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    include_str!("../web/editor.js"),
                )
            }),
        )
        .route(
            "/markdown.mjs",
            get(async || {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    include_str!("../web/vendor/markdown-it.mjs"),
                )
            }),
        )
        .route("/attachments/{key}", get(attachments::download))
        .route("/api/messages/{id}/respond", post(actions::respond))
        .route("/api/webhooks", get(actions::names))
        .merge(messages::discord::management())
        .route("/version", get(async || Json(version())))
        .route("/gotifyinfo", get(info))
        .route("/application", get(apps).post(create_app))
        .route("/application/{id}", put(edit_app).delete(delete_app))
        .route("/application/{id}/security", put(rotate))
        .route(
            "/application/{id}/image",
            post(icon)
                .delete(clear_icon)
                .layer(DefaultBodyLimit::max(1024 * 1024)),
        )
        .route("/image/{key}", get(image))
        .route(
            "/application/{id}/message",
            get(messages::app_page).delete(messages::clear_app),
        )
        .route(
            "/message",
            get(messages::page)
                .post(messages::publish)
                .delete(messages::clear)
                .layer(DefaultBodyLimit::max(attachments::MAX_BYTES + 80 * 1024)),
        )
        .route("/message/{id}", delete(messages::trash_one))
        .route("/stream", get(stream))
        .route("/client", get(clients).post(create_client))
        .route("/client/{id}", put(edit_client).delete(delete_client))
        .route("/client/{id}/elevate", post(auth::elevate))
        .route("/user", get(users).post(create_user))
        .route("/user/{id}", get(user).post(edit_user).delete(delete_user))
        .route("/api/setup", get(auth::setup_status).post(auth::setup))
        .route("/api/profile", put(update_profile))
        .route(
            "/api/profile/avatar",
            get(avatar)
                .post(upload_avatar)
                .delete(remove_avatar)
                .layer(DefaultBodyLimit::max(1024 * 1024)),
        )
        .route("/current/user", get(auth::current))
        .route("/current/user/password", post(auth::password))
        .route("/auth/local/login", post(auth::login))
        .route("/auth/reauth", post(auth::reauth))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/oidc/callback", get(auth_off))
        .route("/auth/oidc/elevate", get(auth_off).post(auth_off))
        .route("/auth/oidc/external/authorize", post(auth_off))
        .route("/auth/oidc/external/token", post(auth_off))
        .route("/auth/oidc/login", get(auth_off))
        .route("/plugin", get(async || Json(json!([]))))
        .route("/plugin/{id}/config", get(no_plugin).post(no_plugin))
        .route("/plugin/{id}/enable", post(no_plugin))
        .route("/plugin/{id}/disable", post(no_plugin))
        .route("/plugin/{id}/display", get(no_plugin))
        .route("/api/channels", get(channels))
        .route("/api/channels/{id}/move", put(move_channel))
        .route(
            "/api/channels/{id}/listener",
            put(set_listener).delete(revoke_listener),
        )
        .route("/api/groups", get(groups).post(create_group))
        .route("/api/groups/{id}", put(rename_group).delete(delete_group))
        .route("/api/history", get(messages::history))
        .route("/api/trash", get(messages::trash))
        .route("/api/trash/restore", post(messages::restore_all))
        .route("/api/trash/{id}/restore", post(messages::restore_trashed))
        .route("/api/messages/{id}/dismiss", post(messages::dismiss))
        .route("/api/channels/{id}/read", post(messages::read))
        .route("/api/messages/{id}/restore", post(messages::restore))
        .route("/api/live", get(stream))
        .fallback(async || MISSING)
        .layer(DefaultBodyLimit::max(64 * 1024))
        .layer(middleware::from_fn_with_state(db, auth::guard))
        // Assistant clients supply credentials in the registration body or URL.
        .merge(igotify::routes())
        .merge(messages::discord::routes())
        .layer(middleware::from_fn(same_origin))
}

async fn same_origin(req: Request, next: Next) -> Response {
    let headers = req.headers();
    if let Some(origin) = headers.get(header::ORIGIN) {
        let authority = origin
            .to_str()
            .ok()
            .and_then(|s| s.parse::<Uri>().ok())
            .and_then(|u| u.into_parts().authority);
        if authority.as_ref().map(|a| a.as_str())
            != headers.get(header::HOST).and_then(|s| s.to_str().ok())
        {
            return Error(StatusCode::FORBIDDEN, "Cross-origin requests disabled").into_response();
        }
    }
    let mut res = next.run(req).await;
    // Axum's extractor rejections are plain text. Gotify consumers expect JSON.
    if res.status().is_client_error()
        && !res
            .headers()
            .get(header::CONTENT_TYPE)
            .is_some_and(|t| t == "application/json")
    {
        let status = match res.status() {
            StatusCode::UNPROCESSABLE_ENTITY | StatusCode::UNSUPPORTED_MEDIA_TYPE => {
                StatusCode::BAD_REQUEST
            }
            status => status,
        };
        res = Error(
            status,
            status.canonical_reason().unwrap_or("Invalid request"),
        )
        .into_response();
    }
    res.headers_mut()
        .insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    res.headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    res.headers_mut()
        .insert(header::REFERRER_POLICY, "no-referrer".parse().unwrap());
    res.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        "frame-ancestors 'none'; script-src 'self'; base-uri 'none'; object-src 'none'"
            .parse()
            .unwrap(),
    );
    res
}

fn version() -> Value {
    json!({"version":"3.2.0","commit":concat!("rotify-",env!("CARGO_PKG_VERSION")),"buildDate":""})
}
async fn info() -> Json<Value> {
    Json(
        json!({"version":"3.2.0","register":false,"localAuth":true,"oidc":false,"oidcIdpName":"","oidcAutoRedirect":false}),
    )
}
async fn health(State(db): State<Db>) -> Result<Json<Value>> {
    db.run(|c| {
        c.query_row("SELECT count(*) FROM users", [], |_| Ok(()))?;
        Ok(Json(json!({"health":"green","database":"green"})))
    })
    .await
}
async fn auth_off() -> Error {
    Error(StatusCode::NOT_IMPLEMENTED, "OIDC is disabled")
}
async fn no_plugin() -> Error {
    Error(StatusCode::NOT_FOUND, "No plugin installed")
}

#[derive(serde::Deserialize)]
struct Subscription {
    appid: Option<i64>,
}
async fn stream(
    State(db): State<Db>,
    Extension(who): Extension<auth::Identity>,
    uri: Uri,
    Query(sub): Query<Subscription>,
    ws: WebSocketUpgrade,
) -> Result<Response> {
    let filter = who.channel_filter(sub.appid)?;
    let events = db.events.subscribe();
    let browser = uri.path() == "/api/live";
    Ok(ws
        .read_buffer_size(1024)
        .write_buffer_size(0)
        .max_message_size(4096)
        .max_frame_size(4096)
        .on_upgrade(move |socket| deliver(socket, events, browser, db, who, filter)))
}

async fn deliver(
    mut socket: WebSocket,
    mut events: broadcast::Receiver<Event>,
    browser: bool,
    db: Db,
    who: auth::Identity,
    filter: Option<i64>,
) {
    use tokio::time::{interval, timeout};
    let mut ping = interval(Duration::from_secs(25));
    let mut waiting = false;
    if !auth::valid(&db, who).await {
        return;
    }
    ping.tick().await;
    loop {
        let frame = tokio::select! {
            input=socket.recv()=>match input{
                Some(Ok(Message::Close(_)))|None|Some(Err(_))=>break,
                Some(Ok(Message::Pong(_)))=>{waiting=false;continue},
                Some(Ok(Message::Text(s))) if browser && s=="ping"=>Message::Text("pong".into()),
                _=>continue,
            },
            event=events.recv()=>match event{
                Ok(Event::Recheck)=>{if !auth::valid(&db,who).await{break}continue},
                Ok(Event::Refresh("channels")) if who.listener.is_some()=>{
                    if !auth::valid(&db,who).await{break}
                    continue
                },
                Ok(Event::Message(appid,data)) if filter.is_none_or(|id|id==appid)=>Message::Text(data),
                Ok(Event::Update(data)) if browser=>Message::Text(data),
                Ok(Event::Refresh(kind)) if browser=>Message::Text(kind.into()),
                Ok(_)=>continue,
                Err(_)=>break, // Slow clients reconnect and fetch persisted history.
            },
            _=ping.tick()=>{
                if waiting || !auth::valid(&db,who).await{break}
                waiting=true;
                Message::Ping(Default::default())
            }
        };
        if !matches!(
            timeout(Duration::from_secs(10), socket.send(frame)).await,
            Ok(Ok(()))
        ) {
            break;
        }
    }
}
