use crate::{ApiError, App, error, require_control, state};
use anyhow::{Context, Result, anyhow, ensure};
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use axum::{
    Json,
    extract::{ConnectInfo, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;

const COOKIE: &str = "disklavier_session";
const AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const MAX_SESSIONS: usize = 64;

#[derive(Serialize, Deserialize)]
struct Password {
    hash: String,
}

struct Inner {
    password: Option<Password>,
    sessions: HashMap<String, Instant>,
    attempts: HashMap<IpAddr, Instant>,
}

#[derive(Clone)]
pub struct Auth {
    inner: Arc<Mutex<Inner>>,
    work: Arc<Semaphore>,
    path: PathBuf,
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|e| anyhow!("OS randomness unavailable: {e}"))?;
    Ok(bytes)
}

fn validate(password: &str) -> Result<()> {
    ensure!(
        (8..=128).contains(&password.chars().count()) && !password.trim().is_empty(),
        "Use 8–128 characters and at least one non-space character."
    );
    Ok(())
}

fn hash(password: &str) -> Result<Password> {
    let salt = SaltString::encode_b64(&random::<16>()?).map_err(|e| anyhow!(e))?;
    let hash = Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map_err(|e| anyhow!(e))?;
    Ok(Password {
        hash: hash.to_string(),
    })
}

pub fn set_password(dir: &Path) -> Result<()> {
    let first = rpassword::prompt_password("New player password: ")?;
    validate(&first)?;
    let second = rpassword::prompt_password("Confirm player password: ")?;
    ensure!(first == second, "Passwords did not match.");
    state::save(&dir.join("auth.json"), &hash(&first)?)?;
    println!("Password saved. Start or restart the player before signing in.");
    Ok(())
}

impl Auth {
    pub fn load(dir: &Path) -> Result<Self> {
        let path = dir.join("auth.json");
        let password: Option<Password> = state::read(&path)?;
        if let Some(p) = &password {
            let h = PasswordHash::new(&p.hash)
                .map_err(|e| anyhow!(e))
                .context("invalid password state")?;
            ensure!(
                h.algorithm.as_str() == "argon2id",
                "unexpected password algorithm in state"
            );
        }
        Ok(Self {
            inner: Arc::new(Mutex::new(Inner {
                password,
                sessions: HashMap::new(),
                attempts: HashMap::new(),
            })),
            work: Arc::new(Semaphore::new(1)),
            path,
        })
    }

    pub fn unlocked(&self, headers: &HeaderMap) -> bool {
        let inner = self.inner.lock().expect("auth state lock");
        Self::active(&inner, headers)
    }

    fn active(inner: &Inner, headers: &HeaderMap) -> bool {
        token(headers)
            .and_then(|t| inner.sessions.get(t))
            .is_some_and(|expiry| *expiry > Instant::now())
    }

    async fn submit(
        &self,
        kind: Kind,
        ip: IpAddr,
        headers: HeaderMap,
        data: Input,
    ) -> Result<String, ApiError> {
        let permit = self
            .work
            .clone()
            .try_acquire_owned()
            .map_err(|_| limited())?;
        if kind != Kind::Login {
            validate(&data.password).map_err(|e| error(StatusCode::BAD_REQUEST, e.to_string()))?;
        }
        let existing = {
            let mut inner = self.inner.lock().expect("auth state lock");
            match kind {
                Kind::Setup if inner.password.is_some() => {
                    return Err(error(
                        StatusCode::CONFLICT,
                        "A player password already exists.",
                    ));
                }
                Kind::Login if inner.password.is_none() => {
                    return Err(error(
                        StatusCode::CONFLICT,
                        "Create a player password first.",
                    ));
                }
                Kind::Change if !Self::active(&inner, &headers) => return Err(locked()),
                _ => {}
            }
            let now = Instant::now();
            if kind != Kind::Setup {
                inner.attempts.retain(|_, until| *until > now);
                if inner.attempts.contains_key(&ip) || inner.attempts.len() >= 256 {
                    return Err(limited());
                }
                inner.attempts.insert(ip, now + Duration::from_secs(2));
            }
            inner.password.as_ref().map(|p| p.hash.clone())
        };
        // Keep the permit through the write, even if the HTTP client disconnects.
        let this = self.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            if let Some(existing) = existing {
                let given = if kind == Kind::Change {
                    data.current.as_deref().unwrap_or("")
                } else {
                    &data.password
                };
                if validate(given).is_err()
                    || !PasswordHash::new(&existing).ok().is_some_and(|h| {
                        Argon2::default()
                            .verify_password(given.as_bytes(), &h)
                            .is_ok()
                    })
                {
                    return Err(error(
                        StatusCode::UNAUTHORIZED,
                        "The password is incorrect.",
                    ));
                }
            }
            let token = URL_SAFE_NO_PAD.encode(random::<32>().map_err(internal)?);
            let new_password = if kind != Kind::Login {
                Some(hash(&data.password).map_err(internal)?)
            } else {
                None
            };
            let mut inner = this.inner.lock().expect("auth state lock");
            if kind == Kind::Change && !Self::active(&inner, &headers) {
                return Err(locked());
            }
            if let Some(password) = new_password {
                state::save(&this.path, &password).map_err(internal)?;
                inner.password = Some(password);
                inner.sessions.clear();
            }
            inner.attempts.remove(&ip);
            inner.sessions.retain(|_, expiry| *expiry > Instant::now());
            if inner.sessions.len() >= MAX_SESSIONS
                && let Some(oldest) = inner
                    .sessions
                    .iter()
                    .min_by_key(|(_, t)| *t)
                    .map(|(k, _)| k.clone())
            {
                inner.sessions.remove(&oldest);
            }
            inner.sessions.insert(token.clone(), Instant::now() + AGE);
            Ok(token)
        })
        .await
        .map_err(|e| internal(e.into()))?
    }
}

fn token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(';'))
        .filter_map(|s| s.trim().split_once('='))
        .find_map(|(name, value)| (name == COOKIE && value.len() == 43).then_some(value))
}

pub fn locked() -> ApiError {
    error(
        StatusCode::UNAUTHORIZED,
        "Sign in to use the player controls.",
    )
}
fn limited() -> ApiError {
    error(StatusCode::TOO_MANY_REQUESTS, "Try again in a few seconds.")
}
fn internal(err: anyhow::Error) -> ApiError {
    tracing::error!(%err, "password operation failed");
    error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not save or verify the player password.",
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    password: String,
    current: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Setup,
    Login,
    Change,
}

fn local(addr: SocketAddr, headers: &HeaderMap) -> bool {
    addr.ip().is_loopback()
        && headers
            .get(header::HOST)
            .and_then(|h| h.to_str().ok())
            .and_then(|h| h.parse::<axum::http::uri::Authority>().ok())
            .is_some_and(|a| matches!(a.host(), "127.0.0.1" | "localhost" | "[::1]"))
}

pub async fn status(
    State(app): State<App>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let inner = app.auth.inner.lock().expect("auth state lock");
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({
            "configured": inner.password.is_some(), "authenticated": Auth::active(&inner, &headers),
            "setup_allowed": local(addr, &headers),
        })),
    )
}

fn cookie(value: &str, age: u64) -> String {
    format!("{COOKIE}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={age}")
}

async fn perform(
    app: App,
    addr: SocketAddr,
    headers: HeaderMap,
    data: Input,
    kind: Kind,
) -> Result<Response, ApiError> {
    require_control(&headers)?;
    if kind == Kind::Setup && !local(addr, &headers) {
        return Err(error(
            StatusCode::FORBIDDEN,
            "Run disklavier-passwd on the Pi or connect through a loopback SSH tunnel for first-time setup.",
        ));
    }
    let token = app.auth.submit(kind, addr.ip(), headers, data).await?;
    Ok((
        [
            (header::CACHE_CONTROL, "no-store".into()),
            (header::SET_COOKIE, cookie(&token, AGE.as_secs())),
        ],
        Json(json!({"authenticated": true})),
    )
        .into_response())
}

pub async fn setup(
    State(app): State<App>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(data): Json<Input>,
) -> Result<Response, ApiError> {
    perform(app, addr, headers, data, Kind::Setup).await
}

pub async fn login(
    State(app): State<App>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(data): Json<Input>,
) -> Result<Response, ApiError> {
    perform(app, addr, headers, data, Kind::Login).await
}

pub async fn change(
    State(app): State<App>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(data): Json<Input>,
) -> Result<Response, ApiError> {
    perform(app, addr, headers, data, Kind::Change).await
}

pub async fn logout(
    State(app): State<App>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    require_control(&headers)?;
    if let Some(token) = token(&headers) {
        app.auth
            .inner
            .lock()
            .expect("auth state lock")
            .sessions
            .remove(token);
    }
    Ok((
        [
            (header::CACHE_CONTROL, "no-store".into()),
            (header::SET_COOKIE, cookie("", 0)),
        ],
        StatusCode::NO_CONTENT,
    ))
}
