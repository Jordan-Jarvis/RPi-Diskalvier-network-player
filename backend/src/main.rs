mod auth;
mod catalog;
mod library;
mod midi;
mod player;
mod state;

use anyhow::{Context, Result};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{
        IntoResponse, Sse,
        sse::{Event, KeepAlive},
    },
    routing::{delete, get, post},
};
use catalog::Catalog;
use clap::{Args, Parser, Subcommand};
use library::Library;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    convert::Infallible,
    net::SocketAddr,
    path::PathBuf,
    time::{Duration, Instant},
};
use tokio::sync::watch;
use tower_http::{services::ServeDir, set_header::SetResponseHeaderLayer, trace::TraceLayer};

#[derive(Parser)]
#[command(about = "Local web remote for a Yamaha Disklavier")]
struct Cli {
    #[command(flatten)]
    library: LibraryArgs,
    #[command(subcommand)]
    command: Mode,
}

#[derive(Args)]
struct LibraryArgs {
    #[arg(
        long,
        global = true,
        env = "DISKLAVIER_MUSIC_ROOT",
        default_value = "music"
    )]
    music_root: PathBuf,
    #[arg(
        long,
        global = true,
        env = "DISKLAVIER_DATABASE_URL",
        hide_env_values = true
    )]
    database_url: Option<String>,
    #[arg(
        long,
        global = true,
        env = "DISKLAVIER_LEGACY_ROOT",
        default_value = "/app/src/music"
    )]
    legacy_root: PathBuf,
}

#[derive(Subcommand)]
enum Mode {
    /// Generate a catalog reconciliation report without writing to disk or the database.
    Index {
        #[arg(long, required = true)]
        dry_run: bool,
    },
    /// Serve the website and start in idle, with simulated output unless explicitly configured.
    Serve {
        #[arg(long, env = "DISKLAVIER_BIND", default_value = "127.0.0.1:8079")]
        bind: SocketAddr,
        #[arg(long, env = "DISKLAVIER_WEB_ROOT", default_value = "web/dist")]
        web_root: PathBuf,
        #[arg(long, env = "DISKLAVIER_MIDI_PORT")]
        midi_port: Option<String>,
        /// Match a unique MIDI output prefix instead of relying on a changing ALSA address.
        #[arg(long, env = "DISKLAVIER_MIDI_PORT_PREFIX")]
        midi_port_prefix: Option<String>,
    },
    /// Print the exact MIDI output names available to this user.
    ListPorts,
    /// Set the player password interactively with the service stopped.
    SetPassword,
}

#[derive(Clone)]
struct App {
    library: Library,
    player: player::Player,
    auth: auth::Auth,
    shutdown: watch::Receiver<bool>,
}

type ApiError = (StatusCode, Json<Value>);

fn error(code: StatusCode, message: impl Into<String>) -> ApiError {
    (code, Json(json!({ "error": message.into() })))
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        // The journal stores raw escape codes, so colour only an interactive terminal.
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stderr()))
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "disklavier_player=info".into()),
        )
        .init();
    let Cli {
        library: args,
        command,
    } = Cli::parse();
    if matches!(command, Mode::ListPorts) {
        return player::list_ports();
    }
    if matches!(command, Mode::SetPassword) {
        return auth::set_password(&state::directory());
    }
    let index_started = Instant::now();
    if matches!(&command, Mode::Serve { .. }) {
        tracing::info!(music_root = %args.music_root.display(), "Indexing music library");
    }
    let mut catalog =
        tokio::task::spawn_blocking(move || Catalog::scan(&args.music_root)).await??;
    if let Some(url) = args.database_url {
        catalog.overlay_postgres(&url, &args.legacy_root).await?;
    }
    let Mode::Serve {
        bind,
        web_root,
        midi_port,
        midi_port_prefix,
    } = command
    else {
        serde_json::to_writer_pretty(std::io::stdout(), &catalog.report)?;
        println!();
        return Ok(());
    };
    tracing::info!(
        elapsed_ms = index_started.elapsed().as_millis(),
        tracks = catalog.report.playable_tracks,
        "Music library indexed"
    );
    let state_dir = state::directory();
    let auth = auth::Auth::load(&state_dir)?;
    let piano_channel: u8 = std::env::var("DISKLAVIER_PIANO_CHANNEL")
        .unwrap_or_else(|_| "1".into())
        .parse()
        .context("invalid DISKLAVIER_PIANO_CHANNEL")?;
    anyhow::ensure!(
        (1..=16).contains(&piano_channel),
        "DISKLAVIER_PIANO_CHANNEL must be 1–16"
    );
    anyhow::ensure!(
        web_root.join("index.html").is_file(),
        "web assets are missing under {}; run npm ci and npm run build in web/",
        web_root.display()
    );
    let listener = tokio::net::TcpListener::bind(bind)
        .await
        .with_context(|| format!("listen on {bind}"))?;
    let (end, shutdown) = watch::channel(false);
    let library = Library::new(catalog);
    let player = player::Player::start(
        library.clone(),
        midi_port.as_deref(),
        midi_port_prefix
            .as_deref()
            .filter(|prefix| !prefix.is_empty()),
        shutdown.clone(),
        state_dir.join("volume.json"),
        piano_channel - 1,
    )?;
    let catalog = library.snapshot();
    let mut worker = player.snapshots.clone();
    let app = Router::new()
        .route("/health", get(health))
        .route("/api/library", get(library_summary))
        .route("/api/library/issues", get(library_issues))
        .route("/api/library/collections", post(create_collection))
        .route("/api/library/collections/{id}", delete(delete_collection))
        .route("/api/library/collections/{id}/rename", post(rename_collection))
        .route("/api/library/tracks/{id}/move", post(move_track))
        .route(
            "/api/library/upload",
            post(upload).layer(DefaultBodyLimit::max(midi::FILE_LIMIT as usize + 1)),
        )
        .route("/api/collections", get(collections))
        .route("/api/tracks", get(tracks))
        .route("/api/tracks/{id}", get(track))
        .route("/api/auth/status", get(auth::status))
        .route("/api/auth/setup", post(auth::setup))
        .route("/api/auth/login", post(auth::login))
        .route("/api/auth/logout", post(auth::logout))
        .route("/api/auth/password", post(auth::change))
        .route("/api/player", get(player_state).post(player_command))
        .route("/api/player/events", get(events))
        .route("/api/{*path}", get(api_not_found))
        .fallback_service(ServeDir::new(web_root))
        .with_state(App { library: library.clone(), player, auth, shutdown })
        .layer(DefaultBodyLimit::max(4096))
        .layer(SetResponseHeaderLayer::if_not_present(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'")))
        .layer(SetResponseHeaderLayer::if_not_present(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")))
        .layer(TraceLayer::new_for_http());
    tracing::info!(url = %format!("http://{}", listener.local_addr()?), source = catalog.report.source, tracks = catalog.report.playable_tracks, ignored = catalog.report.issues.len(), editable = library.editable(), "Disklavier web player ready");
    let signal = async move {
        shutdown_signal().await;
        end.send_replace(true);
    };
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(signal)
    .await?;
    let _ = tokio::time::timeout(Duration::from_secs(5), async {
        while worker.changed().await.is_ok() {}
    })
    .await;
    Ok(())
}

async fn shutdown_signal() {
    #[cfg(unix)]
    if let Ok(mut term) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = term.recv() => {} }
        return;
    }
    let _ = tokio::signal::ctrl_c().await;
}

async fn health() -> impl IntoResponse {
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(
            json!({"status": "ok", "version": env!("CARGO_PKG_VERSION"), "build": std::env::var("DISKLAVIER_BUILD").unwrap_or_else(|_| "local".into())}),
        ),
    )
}
async fn api_not_found() -> ApiError {
    error(StatusCode::NOT_FOUND, "API route not found.")
}

async fn library_summary(State(app): State<App>) -> Json<Value> {
    let catalog = app.library.snapshot();
    let r = &catalog.report;
    Json(
        json!({ "source": r.source, "track_count": r.playable_tracks, "file_count": r.midi_files, "collection_count": catalog.collections.len(), "issue_count": r.issues.len(), "editable": app.library.editable() }),
    )
}

/// Files the index skipped and why, so the website can show them on request.
async fn library_issues(State(app): State<App>) -> Json<Vec<catalog::Issue>> {
    Json(app.library.snapshot().report.issues.clone())
}

async fn collections(State(app): State<App>) -> Json<Vec<catalog::Collection>> {
    Json(app.library.snapshot().collections.clone())
}

#[derive(Default, Deserialize)]
struct Browse {
    collection: Option<String>,
    q: Option<String>,
    offset: Option<usize>,
    limit: Option<usize>,
}

async fn tracks(
    State(app): State<App>,
    Query(browse): Query<Browse>,
) -> Result<Json<Value>, ApiError> {
    let query = browse.q.as_deref().unwrap_or_default();
    if query.chars().count() > 120 {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Search is limited to 120 characters.",
        ));
    }
    let catalog = app.library.snapshot();
    let (tracks, total) = catalog.browse(
        browse.collection.as_deref(),
        query,
        browse.offset.unwrap_or_default(),
        browse.limit.unwrap_or(40).clamp(1, 100),
    );
    Ok(Json(json!({ "tracks": tracks, "total": total })))
}

async fn track(
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<catalog::Track>, ApiError> {
    app.library
        .snapshot()
        .get(&id)
        .cloned()
        .map(Json)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "Track not found."))
}

async fn player_state(State(app): State<App>) -> impl IntoResponse {
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(app.player.snapshots.borrow().clone()),
    )
}

fn require_control(headers: &HeaderMap) -> Result<(), ApiError> {
    if headers
        .get("x-disklavier-control")
        .and_then(|v| v.to_str().ok())
        != Some("1")
        || headers
            .get("sec-fetch-site")
            .is_some_and(|v| v != "same-origin" && v != "none")
    {
        return Err(error(
            StatusCode::FORBIDDEN,
            "Open the player directly to send controls.",
        ));
    }
    Ok(())
}

async fn player_command(
    State(app): State<App>,
    headers: HeaderMap,
    Json(command): Json<player::Command>,
) -> Result<impl IntoResponse, ApiError> {
    require_control(&headers)?;
    if !app.auth.unlocked(&headers) {
        return Err(auth::locked());
    }
    let snapshot = app
        .player
        .command(command)
        .await
        .map_err(|message| error(StatusCode::CONFLICT, message))?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(snapshot)))
}

async fn events(State(app): State<App>, headers: HeaderMap) -> Result<impl IntoResponse, ApiError> {
    if headers
        .get("sec-fetch-site")
        .is_some_and(|v| v != "same-origin" && v != "none")
    {
        return Err(error(
            StatusCode::FORBIDDEN,
            "Open the player directly to see live status.",
        ));
    }
    let mut states = app.player.snapshots;
    let mut shutdown = app.shutdown;
    let stream = async_stream::stream! {
        loop {
            if *shutdown.borrow() { break; }
            let snapshot = states.borrow_and_update().clone();
            if let Ok(event) = Event::default().json_data(snapshot) { yield Ok::<Event, Infallible>(event); }
            tokio::select! { _ = shutdown.changed() => break, result = states.changed() => if result.is_err() { break; } }
        }
    };
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(10))),
    ))
}

/// Anything that changes the library needs the same proof as the playback controls.
fn authorize(app: &App, headers: &HeaderMap) -> Result<(), ApiError> {
    require_control(headers)?;
    if !app.auth.unlocked(headers) {
        return Err(auth::locked());
    }
    Ok(())
}

/// Put before the body in a handler's arguments: the request is refused before its body is read,
/// so someone who is not signed in cannot make the player buffer a large upload.
struct Authorized;

impl axum::extract::FromRequestParts<App> for Authorized {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        app: &App,
    ) -> Result<Self, Self::Rejection> {
        authorize(app, &parts.headers)?;
        Ok(Self)
    }
}

fn edit_error(err: library::EditError) -> ApiError {
    use library::EditError::*;
    match err {
        ReadOnly => error(
            StatusCode::CONFLICT,
            "The library can only be edited when it is read from files.",
        ),
        NotWritable => error(
            StatusCode::FORBIDDEN,
            "The player isn't allowed to change that part of the music folder. See the SSH update guide to turn on library editing.",
        ),
        NotFound(what) => error(
            StatusCode::NOT_FOUND,
            format!("That {what} is no longer in the library."),
        ),
        Invalid(message) => error(StatusCode::BAD_REQUEST, message),
        Conflict(message) => error(StatusCode::CONFLICT, message),
        Disk(err) => {
            tracing::error!(%err, "library change failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not save that change. Check free space and permissions on the Pi.",
            )
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CollectionName {
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MoveTo {
    collection: String,
}

#[derive(Deserialize)]
struct UploadParams {
    collection: String,
    name: String,
}

async fn create_collection(
    State(app): State<App>,
    _: Authorized,
    Json(body): Json<CollectionName>,
) -> Result<impl IntoResponse, ApiError> {
    let created = app
        .library
        .create_collection(&body.name)
        .await
        .map_err(edit_error)?;
    Ok((
        StatusCode::CREATED,
        [(header::CACHE_CONTROL, "no-store")],
        Json(created),
    ))
}

async fn rename_collection(
    State(app): State<App>,
    _: Authorized,
    Path(id): Path<String>,
    Json(body): Json<CollectionName>,
) -> Result<impl IntoResponse, ApiError> {
    let renamed = app
        .library
        .rename_collection(&id, &body.name)
        .await
        .map_err(edit_error)?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(renamed)))
}

async fn delete_collection(
    State(app): State<App>,
    _: Authorized,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    app.library
        .delete_collection(&id)
        .await
        .map_err(edit_error)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn move_track(
    State(app): State<App>,
    _: Authorized,
    Path(id): Path<String>,
    Json(body): Json<MoveTo>,
) -> Result<impl IntoResponse, ApiError> {
    let moved = app
        .library
        .move_track(&id, &body.collection)
        .await
        .map_err(edit_error)?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(moved)))
}

/// One MIDI file per request: the file is the body, its name and collection are in the query.
async fn upload(
    State(app): State<App>,
    _: Authorized,
    Query(params): Query<UploadParams>,
    body: Bytes,
) -> Result<impl IntoResponse, ApiError> {
    let added = app
        .library
        .add_track(&params.collection, &params.name, body.to_vec())
        .await
        .map_err(edit_error)?;
    let (status, label) = if added.duplicate {
        (StatusCode::OK, "duplicate")
    } else {
        (StatusCode::CREATED, "added")
    };
    Ok((
        status,
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({ "status": label, "track": added.track })),
    ))
}
