//! Embedded local HTTP API server for browser extension and Web-to-Desktop integration.
//!
//! Listens strictly on `127.0.0.1:24242` to securely allow browser extensions,
//! userscripts, and local web applications to set online wallpapers, query
//! active monitors, and control playback.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tracing::{error, info, warn};
use wallpaper_core::storage_cleanup::ActivePathGuard;
use wallpaper_protocol::{Command, RequestEnvelope, Response};

use crate::ipc::PendingRequest;

pub const DEFAULT_PORT: u16 = 24242;
pub const MAX_CONCURRENT_CONNECTIONS: usize = 64;
pub const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(5);
pub const BODY_READ_TIMEOUT: Duration = Duration::from_secs(30);
pub const BODY_IDLE_TIMEOUT: Duration = Duration::from_secs(10);
pub const PAIRING_CODE_TTL_SECS: u64 = 300;
pub const PAIRING_MAX_FAILURES: u32 = 5;
pub const PAIRING_BASE_BACKOFF: Duration = Duration::from_secs(1);
pub const PAIRING_LOCKOUT_DURATION: Duration = Duration::from_secs(30);
pub const REGISTER_NONCE_TTL: Duration = Duration::from_secs(300);
const MAX_REGISTER_NONCES: usize = 64;

const WEB_ASSET_CSP: &str = "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline' blob: http://127.0.0.1:24242; worker-src blob: http://127.0.0.1:24242; style-src 'unsafe-inline' http://127.0.0.1:24242; img-src data: blob: http://127.0.0.1:24242; media-src data: blob: http://127.0.0.1:24242; font-src data: http://127.0.0.1:24242; connect-src 'none'; form-action 'none';";

fn default_data_dir() -> PathBuf {
    let local_app_data = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData\RustWallpaper"));
    local_app_data.join("RustWallpaper")
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    std::hint::black_box(diff) == 0
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PairingCodeInfo {
    pub code: String,
    pub expires_at_unix: u64,
}

fn pairing_code_path(data_dir: &Path) -> PathBuf {
    data_dir.join("pairing_code.json")
}

/// Creates and persists a short-lived, single-use pairing code for extension bootstrap.
pub fn create_pairing_code() -> Result<PairingCodeInfo, String> {
    create_pairing_code_in_dir(&default_data_dir(), PAIRING_CODE_TTL_SECS)
}

fn create_pairing_code_in_dir(data_dir: &Path, ttl_secs: u64) -> Result<PairingCodeInfo, String> {
    let raw = uuid::Uuid::new_v4().simple().to_string().to_uppercase();
    let code = format!("{}-{}-{}", &raw[0..4], &raw[4..8], &raw[8..12]);
    let info = PairingCodeInfo {
        code,
        expires_at_unix: unix_now_secs().saturating_add(ttl_secs),
    };
    std::fs::create_dir_all(data_dir)
        .map_err(|e| format!("Failed to create RustWallpaper data directory: {e}"))?;
    let json = serde_json::to_string(&info)
        .map_err(|e| format!("Failed to serialize pairing code: {e}"))?;
    std::fs::write(pairing_code_path(data_dir), json)
        .map_err(|e| format!("Failed to write pairing code file: {e}"))?;
    Ok(info)
}

#[derive(Debug, Default)]
struct PairingThrottleState {
    consecutive_failures: u32,
    locked_until: Option<tokio::time::Instant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PairConsumeResult {
    Accepted,
    Rejected {
        invalidated_code: bool,
        retry_after_secs: u64,
    },
    RateLimited {
        retry_after_secs: u64,
    },
}

#[derive(Clone)]
struct WebApiState {
    api_token: String,
    data_dir: PathBuf,
    pairing_state: Arc<Mutex<PairingThrottleState>>,
    pairing_max_failures: u32,
    pairing_base_backoff: Duration,
    pairing_lockout: Duration,
    register_nonces: Arc<Mutex<HashMap<String, tokio::time::Instant>>>,
    register_nonce_ttl: Duration,
    max_connections: usize,
    header_timeout: Duration,
    body_timeout: Duration,
    body_idle_timeout: Duration,
}

impl WebApiState {
    fn from_env() -> Self {
        Self {
            api_token: get_or_create_api_token(),
            data_dir: default_data_dir(),
            pairing_state: Arc::new(Mutex::new(PairingThrottleState::default())),
            pairing_max_failures: PAIRING_MAX_FAILURES,
            pairing_base_backoff: Duration::ZERO,
            pairing_lockout: PAIRING_LOCKOUT_DURATION,
            register_nonces: Arc::new(Mutex::new(HashMap::new())),
            register_nonce_ttl: REGISTER_NONCE_TTL,
            max_connections: MAX_CONCURRENT_CONNECTIONS,
            header_timeout: HEADER_READ_TIMEOUT,
            body_timeout: BODY_READ_TIMEOUT,
            body_idle_timeout: BODY_IDLE_TIMEOUT,
        }
    }

    fn issue_register_nonce(&self) -> String {
        let nonce = format!("{:032x}", uuid::Uuid::new_v4().as_u128());
        let now = tokio::time::Instant::now();
        let expires_at = now + self.register_nonce_ttl;
        let mut map = match self.register_nonces.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        map.retain(|_, exp| *exp > now);
        if map.len() >= MAX_REGISTER_NONCES {
            if let Some(oldest_key) = map
                .iter()
                .min_by_key(|(_, exp)| *exp)
                .map(|(k, _)| k.clone())
            {
                map.remove(&oldest_key);
            }
        }
        map.insert(nonce.clone(), expires_at);
        nonce
    }

    fn consume_register_nonce(&self, candidate: &str) -> bool {
        let trimmed = candidate.trim();
        if trimmed.is_empty() {
            return false;
        }
        let now = tokio::time::Instant::now();
        let mut map = match self.register_nonces.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        map.retain(|_, exp| *exp > now);
        let matched = map
            .keys()
            .find(|k| constant_time_eq(trimmed.as_bytes(), k.as_bytes()))
            .cloned();
        if let Some(key) = matched {
            map.remove(&key);
            true
        } else {
            false
        }
    }

    fn consume_pairing_code(&self, candidate: &str) -> PairConsumeResult {
        let now_inst = tokio::time::Instant::now();
        let mut throttle = match self.pairing_state.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(until) = throttle.locked_until {
            if until > now_inst {
                let remaining = until.saturating_duration_since(now_inst);
                let retry_after_secs = remaining.as_secs().max(1);
                return PairConsumeResult::RateLimited { retry_after_secs };
            }
            throttle.locked_until = None;
        }

        let trimmed = candidate.trim();
        let path = pairing_code_path(&self.data_dir);
        let mut valid = false;
        if !trimmed.is_empty() {
            if let Ok(contents) = std::fs::read_to_string(&path) {
                match serde_json::from_str::<PairingCodeInfo>(&contents) {
                    Ok(info) => {
                        let now_unix = unix_now_secs();
                        valid = now_unix <= info.expires_at_unix
                            && constant_time_eq(trimmed.as_bytes(), info.code.as_bytes());
                        if valid || now_unix > info.expires_at_unix {
                            let _ = std::fs::remove_file(&path);
                        }
                    }
                    Err(_) => {
                        let _ = std::fs::remove_file(&path);
                    }
                }
            }
        }

        if valid {
            throttle.consecutive_failures = 0;
            throttle.locked_until = None;
            return PairConsumeResult::Accepted;
        }

        throttle.consecutive_failures = throttle.consecutive_failures.saturating_add(1);
        let max_failures = self.pairing_max_failures.max(1);
        let invalidated_code = if throttle.consecutive_failures >= max_failures {
            let _ = std::fs::remove_file(&path);
            throttle.consecutive_failures = 0;
            throttle.locked_until = Some(now_inst + self.pairing_lockout);
            true
        } else {
            let shift = (throttle.consecutive_failures - 1).min(10);
            let backoff = self
                .pairing_base_backoff
                .saturating_mul(1u32 << shift)
                .min(self.pairing_lockout);
            if !backoff.is_zero() {
                throttle.locked_until = Some(now_inst + backoff);
            }
            false
        };

        let retry_after_secs = throttle
            .locked_until
            .map(|u| u.saturating_duration_since(now_inst).as_secs().max(1))
            .unwrap_or(0);
        PairConsumeResult::Rejected {
            invalidated_code,
            retry_after_secs,
        }
    }
}

/// Retrieves the existing API bearer token or securely generates and persists a new 32-hex secret token.
pub fn get_or_create_api_token() -> String {
    let data_dir = default_data_dir();
    let token_file = data_dir.join("api_token.txt");
    if let Ok(token) = std::fs::read_to_string(&token_file) {
        let trimmed = token.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    let new_token = format!("{:032x}", uuid::Uuid::new_v4().as_u128());
    let _ = std::fs::create_dir_all(&data_dir);
    let _ = std::fs::write(&token_file, &new_token);
    new_token
}

/// Starts the embedded Web API HTTP server in a background thread.
pub fn start(
    tx: SyncSender<PendingRequest>,
    port: u16,
    stats: std::sync::Arc<std::sync::RwLock<wallpaper_core::SystemStats>>,
) {
    std::thread::Builder::new()
        .name("wallpaper-web-api".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    error!(%e, "Failed to create Web API tokio runtime");
                    return;
                }
            };
            runtime.block_on(server_loop(tx, port, stats));
        })
        .expect("failed to spawn Web API thread");
}

async fn server_loop(
    tx: SyncSender<PendingRequest>,
    port: u16,
    stats: std::sync::Arc<std::sync::RwLock<wallpaper_core::SystemStats>>,
) {
    let addr = format!("127.0.0.1:{port}");
    let listener = match TcpListener::bind(&addr).await {
        Ok(l) => {
            info!(endpoint = %addr, "Web API bridge server listening on loopback");
            l
        }
        Err(e) => {
            warn!(%e, endpoint = %addr, "Could not bind Web API port (already running?)");
            return;
        }
    };

    let state = WebApiState::from_env();
    server_loop_with_listener(listener, tx, stats, state).await;
}

async fn server_loop_with_listener(
    listener: TcpListener,
    tx: SyncSender<PendingRequest>,
    stats: std::sync::Arc<std::sync::RwLock<wallpaper_core::SystemStats>>,
    state: WebApiState,
) {
    let semaphore = Arc::new(Semaphore::new(state.max_connections));

    loop {
        match listener.accept().await {
            Ok((stream, client_addr)) => {
                let Ok(permit) = semaphore.clone().try_acquire_owned() else {
                    warn!(%client_addr, "Web API connection limit reached; rejecting with 503");
                    let _ = stream.try_write(
                        b"HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: 47\r\nConnection: close\r\n\r\n{\"error\":\"Service Unavailable\",\"status\":503}",
                    );
                    drop(stream);
                    continue;
                };
                let tx = tx.clone();
                let stats = stats.clone();
                let state = state.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    if let Err(e) = handle_connection(stream, tx, stats, state).await {
                        tracing::debug!(%e, %client_addr, "Web API connection closed with error");
                    }
                });
            }
            Err(e) => {
                warn!(%e, "Web API accept error; retrying in 1s");
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    }
}

fn requires_auth(method: &str, route_path: &str) -> bool {
    if route_path == "/api/auth/pair" || route_path == "/api/auth/pair/" {
        return false;
    }
    if route_path.starts_with("/api/wallpaper")
        || route_path.starts_with("/api/action")
        || route_path.starts_with("/api/import-local")
        || route_path.starts_with("/api/icon-pack")
        || route_path.starts_with("/api/widget-pack")
        || route_path == "/extension/register"
        || route_path == "/extension/register/"
    {
        return true;
    }
    method.eq_ignore_ascii_case("POST")
}

async fn handle_connection(
    mut stream: TcpStream,
    tx: SyncSender<PendingRequest>,
    stats: std::sync::Arc<std::sync::RwLock<wallpaper_core::SystemStats>>,
    state: WebApiState,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut buffer = Vec::with_capacity(4096);
    let mut temp = [0u8; 2048];

    // Enforce an absolute deadline for the entire header read (prevents slowloris).
    let header_deadline = tokio::time::Instant::now() + state.header_timeout;
    let mut headers_end = None;
    while headers_end.is_none() {
        let n = match tokio::time::timeout_at(header_deadline, stream.read(&mut temp)).await {
            Ok(Ok(n)) => n,
            Ok(Err(e)) => return Err(e.into()),
            Err(_) => {
                let _ = send_response(
                    &mut stream,
                    408,
                    "Request Timeout",
                    "Header read timed out",
                    None,
                )
                .await;
                return Ok(());
            }
        };
        if n == 0 {
            return Ok(());
        }
        buffer.extend_from_slice(&temp[..n]);

        if buffer.len() > 16 * 1024 {
            // 16KB request header limit
            send_response(
                &mut stream,
                413,
                "Payload Too Large",
                "Request too large",
                None,
            )
            .await?;
            return Ok(());
        }

        if let Some(pos) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            headers_end = Some(pos);
        }
    }

    let headers_pos = headers_end.unwrap();
    let header_bytes = &buffer[..headers_pos];
    let header_str = String::from_utf8_lossy(header_bytes);

    let mut lines = header_str.lines();
    let req_line = lines.next().unwrap_or("");
    let parts: Vec<&str> = req_line.split_whitespace().collect();
    if parts.len() < 2 {
        send_response(
            &mut stream,
            400,
            "Bad Request",
            "Malformed request line",
            None,
        )
        .await?;
        return Ok(());
    }

    let method = parts[0];
    let path = parts[1];
    let host = lines.clone().find_map(|line| {
        line.split_once(':')
            .filter(|(name, _)| name.trim().eq_ignore_ascii_case("host"))
            .map(|(_, value)| value.trim().to_ascii_lowercase())
    });
    let expected_port = stream.local_addr()?.port();
    if !host.is_some_and(|value| {
        value == format!("127.0.0.1:{expected_port}")
            || value == format!("localhost:{expected_port}")
    }) {
        send_response(&mut stream, 403, "Forbidden", "Host is not allowed", None).await?;
        return Ok(());
    }
    let origin = lines.clone().find_map(|line| {
        line.split_once(':')
            .filter(|(name, _)| name.trim().eq_ignore_ascii_case("origin"))
            .map(|(_, value)| value.trim().to_owned())
    });

    if origin
        .as_deref()
        .is_some_and(|value| !is_allowed_origin_for_port(value, expected_port))
    {
        send_response(&mut stream, 403, "Forbidden", "Origin is not allowed", None).await?;
        return Ok(());
    }

    let allowed_origin = origin.as_deref();

    // Handle CORS preflight
    if method == "OPTIONS" {
        send_cors_preflight(&mut stream, allowed_origin).await?;
        return Ok(());
    }

    // Extract Content-Length
    let mut content_length = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                match v.trim().parse::<usize>() {
                    Ok(len) => content_length = len,
                    Err(_) => {
                        send_response(
                            &mut stream,
                            400,
                            "Bad Request",
                            "Invalid Content-Length header",
                            allowed_origin,
                        )
                        .await?;
                        return Ok(());
                    }
                }
            }
        }
    }

    if content_length > 1024 * 1024 {
        send_response(
            &mut stream,
            413,
            "Payload Too Large",
            "Request body too large",
            allowed_origin,
        )
        .await?;
        return Ok(());
    }

    // Read remaining body with both absolute deadline and per-chunk idle timeout
    let body_start = headers_pos + 4;
    let mut body_bytes = buffer[body_start..].to_vec();
    let body_deadline = tokio::time::Instant::now() + state.body_timeout;
    while body_bytes.len() < content_length {
        let step_deadline =
            body_deadline.min(tokio::time::Instant::now() + state.body_idle_timeout);
        let n = match tokio::time::timeout_at(step_deadline, stream.read(&mut temp)).await {
            Ok(Ok(n)) => n,
            Ok(Err(e)) => return Err(e.into()),
            Err(_) => {
                let _ = send_response(
                    &mut stream,
                    408,
                    "Request Timeout",
                    "Request body timed out",
                    allowed_origin,
                )
                .await;
                return Ok(());
            }
        };
        if n == 0 {
            send_response(
                &mut stream,
                400,
                "Bad Request",
                "Incomplete request body",
                allowed_origin,
            )
            .await?;
            return Ok(());
        }
        body_bytes.extend_from_slice(&temp[..n]);
        if body_bytes.len() > 5 * 1024 * 1024 {
            // 5MB body limit
            send_response(
                &mut stream,
                413,
                "Payload Too Large",
                "Body too large",
                allowed_origin,
            )
            .await?;
            return Ok(());
        }
    }

    let route_path = path.split('?').next().unwrap_or(path);

    // Require Bearer or X-RustWallpaper-Token header with constant-time comparison
    // on all mutating / privileged routes. Never trust Origin or query-parameter tokens.
    // `POST /extension/register` also accepts a short-lived, single-use nonce issued by `/extension/install`.
    if requires_auth(method, route_path) {
        let expected = state.api_token.as_bytes();
        let auth_header = header_str.lines().find_map(|line| {
            line.split_once(':')
                .filter(|(name, _)| name.trim().eq_ignore_ascii_case("authorization"))
                .map(|(_, value)| value.trim().to_owned())
        });
        let token_header = header_str.lines().find_map(|line| {
            line.split_once(':')
                .filter(|(name, _)| name.trim().eq_ignore_ascii_case("x-rustwallpaper-token"))
                .map(|(_, value)| value.trim().to_owned())
        });
        let is_register_route = method.eq_ignore_ascii_case("POST")
            && (route_path == "/extension/register" || route_path == "/extension/register/");
        let nonce_header = if is_register_route {
            header_str.lines().find_map(|line| {
                line.split_once(':')
                    .filter(|(name, _)| {
                        name.trim()
                            .eq_ignore_ascii_case("x-rustwallpaper-register-nonce")
                    })
                    .map(|(_, value)| value.trim().to_owned())
            })
        } else {
            None
        };
        let is_authed = auth_header.as_deref().is_some_and(|h| {
            h.strip_prefix("Bearer ")
                .is_some_and(|tok| constant_time_eq(tok.trim().as_bytes(), expected))
        }) || token_header
            .as_deref()
            .is_some_and(|h| constant_time_eq(h.as_bytes(), expected))
            || nonce_header
                .as_deref()
                .is_some_and(|nonce| state.consume_register_nonce(nonce));

        if !is_authed {
            warn!(
                path = route_path,
                "Rejected Web API request: missing or invalid bearer token"
            );
            let json = serde_json::json!({
                "error": "Unauthorized",
                "message": "Missing or invalid Bearer authorization token"
            });
            send_json_response(&mut stream, 401, "Unauthorized", &json, allowed_origin).await?;
            return Ok(());
        }
    }

    match (method, route_path) {
        ("POST", "/api/auth/pair") | ("POST", "/api/auth/pair/") => {
            let body_str = String::from_utf8_lossy(&body_bytes);
            handle_auth_pair(&mut stream, &state, &body_str, allowed_origin).await?;
        }
        ("GET", "/api/status") | ("GET", "/api/status/") => {
            handle_status(&mut stream, &tx, allowed_origin).await?;
        }
        ("GET", "/api/system-stats") | ("GET", "/api/system-stats/") => {
            handle_system_stats(&mut stream, &stats, allowed_origin).await?;
        }
        ("GET", "/web/__rw_pause.js") => {
            let js = wallpaper_windows::WEB_PAUSE_SHIM_JS.as_bytes();
            let header = format!(
                "HTTP/1.1 200 OK\r\n\
Content-Type: application/javascript; charset=utf-8\r\n\
X-Content-Type-Options: nosniff\r\n\
Cache-Control: public, max-age=3600\r\n\
Content-Length: {}\r\n\
Connection: close\r\n\r\n",
                js.len()
            );
            stream.write_all(header.as_bytes()).await?;
            stream.write_all(js).await?;
            stream.flush().await?;
        }
        ("GET", "/web/__rw_pause_poll.js") => {
            let query = path.split_once('?').map(|(_, q)| q).unwrap_or("");
            let player_id = query.split('&').find_map(|pair| {
                let (k, v) = pair.split_once('=')?;
                if k == "id" && !v.is_empty() && v.bytes().all(|b| b.is_ascii_alphanumeric()) {
                    Some(v)
                } else {
                    None
                }
            });
            let (paused, max_fps, render_scale) =
                wallpaper_windows::web_player::get_web_player_control_state(player_id);
            let body = format!(
                "window.___rwSetPaused&&window.___rwSetPaused({});window.___rwSetPerf&&window.___rwSetPerf({},{:.2});",
                if paused { "true" } else { "false" },
                max_fps,
                render_scale
            );
            let header = format!(
                "HTTP/1.1 200 OK\r\n\
Content-Type: application/javascript; charset=utf-8\r\n\
X-Content-Type-Options: nosniff\r\n\
Cache-Control: no-store\r\n\
Content-Length: {}\r\n\
Connection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(header.as_bytes()).await?;
            stream.write_all(body.as_bytes()).await?;
            stream.flush().await?;
        }
        ("GET", p) if p.starts_with("/web/streams/") => {
            handle_local_web_asset(
                &mut stream,
                "streams",
                &p["/web/streams/".len()..],
                allowed_origin,
            )
            .await?;
        }
        ("GET", p) if p.starts_with("/web/widgets/") => {
            handle_local_web_asset(
                &mut stream,
                "widgets",
                &p["/web/widgets/".len()..],
                allowed_origin,
            )
            .await?;
        }
        ("GET", p) if p.starts_with("/web/scenes/") => {
            handle_subdir_web_asset(
                &mut stream,
                "scenes",
                &p["/web/scenes/".len()..],
                allowed_origin,
            )
            .await?;
        }
        ("GET", p) if p.starts_with("/web/downloads/") => {
            handle_subdir_web_asset(
                &mut stream,
                "downloads",
                &p["/web/downloads/".len()..],
                allowed_origin,
            )
            .await?;
        }
        ("POST", "/api/wallpaper") | ("POST", "/api/wallpaper/") => {
            let body_str = String::from_utf8_lossy(&body_bytes);
            handle_wallpaper(&mut stream, &tx, &body_str, allowed_origin).await?;
        }
        ("POST", "/api/import-local") | ("POST", "/api/import-local/") => {
            let body_str = String::from_utf8_lossy(&body_bytes);
            handle_import_local(&mut stream, &tx, &body_str, allowed_origin).await?;
        }
        ("GET", "/api/icon-packs") | ("GET", "/api/icon-packs/") => {
            handle_list_icon_packs(&mut stream, allowed_origin).await?;
        }
        ("POST", "/api/icon-pack/import-local") | ("POST", "/api/icon-pack/import-local/") => {
            let body_str = String::from_utf8_lossy(&body_bytes);
            handle_import_local_icon_pack(&mut stream, &body_str, allowed_origin).await?;
        }
        ("POST", "/api/icon-pack") | ("POST", "/api/icon-pack/") => {
            let body_str = String::from_utf8_lossy(&body_bytes);
            handle_download_icon_pack(&mut stream, &body_str, allowed_origin).await?;
        }
        ("GET", "/api/widget-packs") | ("GET", "/api/widget-packs/") => {
            handle_list_widget_packs(&mut stream, allowed_origin).await?;
        }
        ("POST", "/api/widget-pack/import-local") | ("POST", "/api/widget-pack/import-local/") => {
            let body_str = String::from_utf8_lossy(&body_bytes);
            handle_import_local_widget_pack(&mut stream, &body_str, allowed_origin).await?;
        }
        ("POST", "/api/widget-pack/delete") | ("POST", "/api/widget-pack/delete/") => {
            let body_str = String::from_utf8_lossy(&body_bytes);
            handle_delete_widget_pack(&mut stream, &body_str, allowed_origin).await?;
        }
        ("POST", "/api/widget-pack") | ("POST", "/api/widget-pack/") => {
            let body_str = String::from_utf8_lossy(&body_bytes);
            handle_download_widget_pack(&mut stream, &body_str, allowed_origin).await?;
        }
        ("POST", "/api/action") | ("POST", "/api/action/") => {
            let body_str = String::from_utf8_lossy(&body_bytes);
            handle_action(&mut stream, &tx, &body_str, allowed_origin).await?;
        }
        ("GET", "/extension/update.xml") => {
            handle_extension_update_manifest(&mut stream).await?;
        }
        ("GET", "/extension/rust-wallpaper.crx")
        | ("GET", "/extension/chrome.crx")
        | ("GET", "/extension/extension.crx") => {
            handle_extension_crx_download(&mut stream, allowed_origin).await?;
        }
        ("POST", "/extension/register") | ("POST", "/extension/register/") => {
            handle_extension_register(&mut stream, allowed_origin).await?;
        }
        ("GET", "/extension/install") | ("GET", "/extension/install/") => {
            handle_extension_install_page(&mut stream, &state).await?;
        }
        _ => {
            let json = serde_json::json!({
                "error": "Not Found",
                "message": format!("Route '{method} {path}' not found on Rust Wallpaper API")
            });
            send_json_response(&mut stream, 404, "Not Found", &json, allowed_origin).await?;
        }
    }

    Ok(())
}

#[derive(Debug, serde::Deserialize)]
struct PairRequest {
    code: String,
}

async fn handle_auth_pair(
    stream: &mut TcpStream,
    state: &WebApiState,
    body: &str,
    allowed_origin: Option<&str>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let req: PairRequest = match serde_json::from_str(body) {
        Ok(r) => r,
        Err(e) => {
            let json = serde_json::json!({
                "error": "Bad Request",
                "message": format!("Invalid JSON body: {e}")
            });
            send_json_response(stream, 400, "Bad Request", &json, allowed_origin).await?;
            return Ok(());
        }
    };

    match state.consume_pairing_code(&req.code) {
        PairConsumeResult::Accepted => {
            let json = serde_json::json!({
                "token": state.api_token
            });
            send_json_response(stream, 200, "OK", &json, allowed_origin).await?;
        }
        PairConsumeResult::RateLimited { retry_after_secs } => {
            warn!(
                retry_after_secs,
                "Rate-limited pairing attempt due to repeated invalid codes"
            );
            let json = serde_json::json!({
                "error": "Too Many Requests",
                "message": format!("Too many failed pairing attempts. Retry in {retry_after_secs}s."),
                "retry_after_secs": retry_after_secs
            });
            send_json_response_with_headers(
                stream,
                429,
                "Too Many Requests",
                &json,
                allowed_origin,
                &[("Retry-After", &retry_after_secs.to_string())],
            )
            .await?;
        }
        PairConsumeResult::Rejected {
            invalidated_code,
            retry_after_secs,
        } => {
            if invalidated_code {
                warn!(
                    retry_after_secs,
                    "Invalidated active pairing code after too many failed attempts"
                );
            } else {
                warn!("Rejected pairing attempt: invalid, expired, or already used pairing code");
            }
            let message = if invalidated_code {
                "Invalid pairing code; active code was invalidated after too many failed attempts"
            } else {
                "Invalid, expired, or already used pairing code"
            };
            let json = serde_json::json!({
                "error": "Unauthorized",
                "message": message,
                "code_invalidated": invalidated_code,
                "retry_after_secs": retry_after_secs
            });
            send_json_response(stream, 401, "Unauthorized", &json, allowed_origin).await?;
        }
    }
    Ok(())
}

async fn handle_status(
    stream: &mut TcpStream,
    tx: &SyncSender<PendingRequest>,
    allowed_origin: Option<&str>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let monitors_res = dispatch_command(tx, Command::ListMonitors).await;
    let players_res = dispatch_command(tx, Command::GetStatus { monitor: None }).await;

    let monitors_val = match monitors_res {
        Ok(Response::MonitorList(list)) => serde_json::to_value(list).unwrap_or_default(),
        _ => serde_json::json!([]),
    };

    let players_val = match players_res {
        Ok(Response::PlayerStatus(list)) => serde_json::to_value(list).unwrap_or_default(),
        _ => serde_json::json!([]),
    };

    let payload = serde_json::json!({
        "status": "online",
        "version": env!("CARGO_PKG_VERSION"),
        "app": "Rust Wallpaper",
        "monitors": monitors_val,
        "active_players": players_val,
    });

    send_json_response(stream, 200, "OK", &payload, allowed_origin).await
}

async fn handle_system_stats(
    stream: &mut TcpStream,
    stats: &std::sync::Arc<std::sync::RwLock<wallpaper_core::SystemStats>>,
    allowed_origin: Option<&str>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let snapshot = stats.read().map(|s| s.clone()).unwrap_or_default();
    let payload = serde_json::to_value(&snapshot).unwrap_or_default();
    send_json_response(stream, 200, "OK", &payload, allowed_origin).await
}

fn sanitize_web_asset_filename(raw: &str) -> Option<&str> {
    let raw = raw.split('?').next().unwrap_or(raw);
    if raw.is_empty()
        || raw.starts_with('.')
        || raw.contains("..")
        || raw.contains('/')
        || raw.contains('\\')
        || raw.contains('%')
        || raw.contains('\0')
    {
        return None;
    }
    if !raw
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        return None;
    }
    let mut comps = std::path::Path::new(raw).components();
    match (comps.next(), comps.next()) {
        (Some(std::path::Component::Normal(_)), None) => Some(raw),
        _ => None,
    }
}

async fn handle_local_web_asset(
    stream: &mut TcpStream,
    subdir: &str,
    raw_filename: &str,
    allowed_origin: Option<&str>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let Some(filename) = sanitize_web_asset_filename(raw_filename) else {
        let json = serde_json::json!({
            "error": "Bad Request",
            "message": "Invalid web asset filename"
        });
        send_json_response(stream, 400, "Bad Request", &json, allowed_origin).await?;
        return Ok(());
    };

    let local_app_data = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData\RustWallpaper"));
    let file_path = local_app_data
        .join("RustWallpaper")
        .join(subdir)
        .join(filename);

    let bytes = match tokio::fs::read(&file_path).await {
        Ok(b) => wallpaper_windows::inject_web_pause_shim(&b),
        Err(_) => {
            let json = serde_json::json!({
                "error": "Not Found",
                "message": format!("Web asset '{filename}' not found")
            });
            send_json_response(stream, 404, "Not Found", &json, allowed_origin).await?;
            return Ok(());
        }
    };

    let header = format!(
        "HTTP/1.1 200 OK\r\n\
Content-Type: text/html; charset=utf-8\r\n\
Content-Security-Policy: {WEB_ASSET_CSP}\r\n\
X-Content-Type-Options: nosniff\r\n\
Referrer-Policy: no-referrer\r\n\
Content-Length: {}\r\n\
Connection: close\r\n\r\n",
        bytes.len()
    );
    stream.write_all(header.as_bytes()).await?;
    stream.write_all(&bytes).await?;
    stream.flush().await?;
    Ok(())
}

fn sanitize_scene_rel_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.split('?').next().unwrap_or(raw).trim_start_matches('/');
    if trimmed.is_empty()
        || trimmed.contains("..")
        || trimmed.contains('\\')
        || trimmed.contains(':')
        || trimmed.contains('%')
        || trimmed.contains('\0')
    {
        return None;
    }
    let mut rel = PathBuf::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." || seg.starts_with('.') {
            return None;
        }
        if !seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        {
            return None;
        }
        rel.push(seg);
    }
    if rel.as_os_str().is_empty() {
        None
    } else {
        Some(rel)
    }
}

fn content_type_for_scene_asset(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("html") | Some("htm") => "text/html; charset=utf-8",
        Some("js") => "application/javascript; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("svg") => "image/svg+xml",
        Some("otf") => "font/otf",
        Some("ttf") => "font/ttf",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        Some("mp3") => "audio/mpeg",
        Some("ogg") => "audio/ogg",
        _ => "application/octet-stream",
    }
}

async fn handle_subdir_web_asset(
    stream: &mut TcpStream,
    subdir: &str,
    raw_rel: &str,
    allowed_origin: Option<&str>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let Some(rel_path) = sanitize_scene_rel_path(raw_rel) else {
        let json = serde_json::json!({
            "error": "Bad Request",
            "message": "Invalid scene asset path"
        });
        send_json_response(stream, 400, "Bad Request", &json, allowed_origin).await?;
        return Ok(());
    };

    let local_app_data = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData\RustWallpaper"));
    let file_path = local_app_data
        .join("RustWallpaper")
        .join(subdir)
        .join(&rel_path);

    let raw_bytes = match tokio::fs::read(&file_path).await {
        Ok(b) => b,
        Err(_) => {
            let json = serde_json::json!({
                "error": "Not Found",
                "message": format!("Scene asset '{}' not found", rel_path.display())
            });
            send_json_response(stream, 404, "Not Found", &json, allowed_origin).await?;
            return Ok(());
        }
    };

    let content_type = content_type_for_scene_asset(&file_path);
    let bytes = if content_type.starts_with("text/html") {
        wallpaper_windows::inject_web_pause_shim(&raw_bytes)
    } else {
        raw_bytes
    };
    let header = format!(
        "HTTP/1.1 200 OK\r\n\
Content-Type: {content_type}\r\n\
Content-Security-Policy: {WEB_ASSET_CSP}\r\n\
X-Content-Type-Options: nosniff\r\n\
Referrer-Policy: no-referrer\r\n\
Cache-Control: no-cache\r\n\
Content-Length: {}\r\n\
Connection: close\r\n\r\n",
        bytes.len()
    );
    stream.write_all(header.as_bytes()).await?;
    stream.write_all(&bytes).await?;
    stream.flush().await?;
    Ok(())
}

#[derive(serde::Deserialize)]
struct WallpaperRequest {
    url: String,
    title: Option<String>,
    monitor: Option<String>,
    apply: Option<bool>,
}

async fn handle_wallpaper(
    stream: &mut TcpStream,
    tx: &SyncSender<PendingRequest>,
    body: &str,
    allowed_origin: Option<&str>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let req: WallpaperRequest = match serde_json::from_str(body) {
        Ok(r) => r,
        Err(e) => {
            let json = serde_json::json!({
                "error": "Bad Request",
                "message": format!("Invalid JSON body: {e}")
            });
            send_json_response(stream, 400, "Bad Request", &json, allowed_origin).await?;
            return Ok(());
        }
    };

    let raw_url = req.url.trim().to_string();
    if !raw_url.starts_with("http://") && !raw_url.starts_with("https://") {
        let json = serde_json::json!({
            "error": "Bad Request",
            "message": "URL must begin with http:// or https://"
        });
        send_json_response(stream, 400, "Bad Request", &json, allowed_origin).await?;
        return Ok(());
    }

    let steam_match = if raw_url.contains("steamcommunity.com") && raw_url.contains("id=") {
        raw_url
            .split("id=")
            .nth(1)
            .and_then(|s| s.split('&').next())
            .and_then(|id_str| {
                wallpaper_core::scan_wallpaper_engine_items(&[])
                    .into_iter()
                    .find(|i| i.id == id_str && i.is_compatible_video)
                    .map(|i| (i.file_path, i.title))
            })
    } else {
        None
    };
    let (final_dest, title, download_guards) = if let Some((steam_path, steam_title)) = steam_match
    {
        let title = req
            .title
            .filter(|t| !t.trim().is_empty())
            .unwrap_or(steam_title);
        let guard = ActivePathGuard::global(&steam_path);
        (steam_path, title, vec![guard])
    } else {
        let resolved = match tokio::task::spawn_blocking({
            let raw_url = raw_url.clone();
            move || {
                wallpaper_core::resolve_web_media_info_with_policy(
                    &raw_url,
                    &std::sync::atomic::AtomicBool::new(false),
                    false,
                )
            }
        })
        .await
        {
            Ok(Ok(resolved)) => resolved,
            Ok(Err(error)) => {
                let json = serde_json::json!({
                    "error": "Media Resolution Failed",
                    "message": error.to_string()
                });
                send_json_response(stream, 422, "Unprocessable Entity", &json, allowed_origin)
                    .await?;
                return Ok(());
            }
            Err(error) => {
                let json = serde_json::json!({
                    "error": "Media Resolution Failed",
                    "message": format!("Media resolver failed: {error}")
                });
                send_json_response(stream, 502, "Bad Gateway", &json, allowed_origin).await?;
                return Ok(());
            }
        };
        let url = resolved.media_url;

        // Determine filename
        let parsed_filename = url
            .split('?')
            .next()
            .and_then(|u| u.split('/').next_back())
            .filter(|s| !s.is_empty())
            .unwrap_or("web_wallpaper.mp4");

        let parsed_filename_lower = parsed_filename.to_ascii_lowercase();
        let has_ext = [
            ".mp4", ".webm", ".mkv", ".mov", ".gif", ".jpg", ".jpeg", ".png", ".webp", ".bmp",
            ".zip",
        ]
        .iter()
        .any(|extension| parsed_filename_lower.ends_with(extension));

        let stem = if has_ext {
            parsed_filename
                .rsplit_once('.')
                .map(|(s, _)| s)
                .unwrap_or(parsed_filename)
        } else {
            parsed_filename
        };

        let ext = if has_ext {
            parsed_filename_lower
                .rsplit_once('.')
                .map(|(_, e)| e)
                .unwrap_or("mp4")
        } else if url.to_ascii_lowercase().contains("image") {
            "jpg"
        } else {
            "mp4"
        };

        let safe_stem: String = stem
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let safe_name = if safe_stem.is_empty() {
            "web_wallpaper".to_string()
        } else {
            safe_stem
        };

        let local_app_data = std::env::var_os("LOCALAPPDATA").unwrap_or_default();
        let downloads_dir = PathBuf::from(local_app_data)
            .join("RustWallpaper")
            .join("downloads");
        let dest = downloads_dir.join(format!("{safe_name}.{ext}"));
        let mut download_guards = vec![ActivePathGuard::global(&dest)];

        let title = req
            .title
            .filter(|t| !t.trim().is_empty())
            .or(resolved.title)
            .unwrap_or_else(|| safe_name.replace('_', " "));

        // Download in blocking task
        let download_url = url.clone();
        let dest_clone = dest.clone();
        let download_result = tokio::task::spawn_blocking(move || {
            wallpaper_core::download_online_file(&download_url, &dest_clone)
        })
        .await?;

        if let Err(e) = download_result {
            let json = serde_json::json!({
                "error": "Download Failed",
                "message": format!("Failed to download video file: {e}")
            });
            send_json_response(stream, 502, "Bad Gateway", &json, allowed_origin).await?;
            return Ok(());
        }

        let is_html = if let Ok(mut f) = std::fs::File::open(&dest) {
            let mut buf = [0u8; 128];
            if let Ok(n) = std::io::Read::read(&mut f, &mut buf) {
                let s = String::from_utf8_lossy(&buf[..n]).to_lowercase();
                s.contains("<!doctype")
                    || s.contains("<html")
                    || s.contains("<body")
                    || s.contains("<head")
            } else {
                false
            }
        } else {
            false
        };
        if is_html {
            let _ = std::fs::remove_file(&dest);
            let json = serde_json::json!({
                "error": "Invalid Media Format",
                "message": "Downloaded content is a web page HTML document, not a playable video or wallpaper file."
            });
            send_json_response(stream, 422, "Unprocessable Entity", &json, allowed_origin).await?;
            return Ok(());
        }

        let mut final_dest = dest.clone();
        if let Some(detected_ext) = wallpaper_core::detect_media_extension_from_magic_bytes(&dest) {
            let candidate = dest.with_extension(detected_ext);
            if candidate != dest {
                download_guards.push(ActivePathGuard::global(&candidate));
                if let Ok(()) = std::fs::rename(&dest, &candidate) {
                    final_dest = candidate;
                }
            }
        }
        (final_dest, title, download_guards)
    };

    let mut from_zip = false;
    let mut final_dest = final_dest;
    let mut title = title;
    let mut _active_guards = download_guards;
    if wallpaper_core::is_zip_file(&final_dest) {
        let local_app_data = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData\RustWallpaper"));
        let downloads_dir = local_app_data.join("RustWallpaper").join("downloads");
        let zip_src = final_dest.clone();
        let title_clone = title.clone();
        match tokio::task::spawn_blocking(move || {
            wallpaper_core::extract_wallpaper_from_zip(&zip_src, &downloads_dir, Some(&title_clone))
        })
        .await
        {
            Ok(Ok(extracted)) => {
                _active_guards.push(ActivePathGuard::global(&extracted.media_path));
                let _ = std::fs::remove_file(&final_dest);
                final_dest = extracted.media_path;
                title = extracted.title;
                from_zip = true;
            }
            Ok(Err(error)) => {
                let _ = std::fs::remove_file(&final_dest);
                let json = serde_json::json!({
                    "error": "ZIP Extraction Failed",
                    "message": error.to_string()
                });
                send_json_response(stream, 422, "Unprocessable Entity", &json, allowed_origin)
                    .await?;
                return Ok(());
            }
            Err(error) => {
                let json = serde_json::json!({
                    "error": "ZIP Extraction Failed",
                    "message": format!("ZIP extraction worker failed: {error}")
                });
                send_json_response(stream, 502, "Bad Gateway", &json, allowed_origin).await?;
                return Ok(());
            }
        }
    }

    import_and_respond(
        stream,
        tx,
        final_dest,
        title,
        req.monitor,
        req.apply.unwrap_or(true),
        from_zip,
        allowed_origin,
    )
    .await
}

#[derive(Debug, serde::Deserialize)]
struct ImportLocalRequest {
    path: String,
    title: Option<String>,
    source_url: Option<String>,
    referrer: Option<String>,
    monitor: Option<String>,
    apply: Option<bool>,
    only_if_wallpaper_zip: Option<bool>,
}

async fn handle_import_local(
    stream: &mut TcpStream,
    tx: &SyncSender<PendingRequest>,
    body: &str,
    allowed_origin: Option<&str>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let req: ImportLocalRequest = match serde_json::from_str(body) {
        Ok(r) => r,
        Err(e) => {
            let json = serde_json::json!({
                "error": "Bad Request",
                "message": format!("Invalid JSON body: {e}")
            });
            send_json_response(stream, 400, "Bad Request", &json, allowed_origin).await?;
            return Ok(());
        }
    };

    let src_path = PathBuf::from(req.path.trim());
    if !src_path.is_file() {
        let json = serde_json::json!({
            "error": "Not Found",
            "message": format!("Local file not found: {}", src_path.display())
        });
        send_json_response(stream, 404, "Not Found", &json, allowed_origin).await?;
        return Ok(());
    }

    let ext = src_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(
        ext.as_str(),
        "zip" | "mp4" | "webm" | "mkv" | "mov" | "gif" | "jpg" | "jpeg" | "png" | "webp" | "bmp"
    ) {
        let json = serde_json::json!({
            "error": "Unsupported File Type",
            "message": format!("Unsupported local file extension '.{ext}'")
        });
        send_json_response(stream, 400, "Bad Request", &json, allowed_origin).await?;
        return Ok(());
    }

    let _ = (&req.source_url, &req.referrer);
    let only_if_wallpaper = req.only_if_wallpaper_zip.unwrap_or(false);
    let mut from_zip = false;
    let mut final_dest = src_path.clone();
    let mut title = req
        .title
        .clone()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| {
            src_path
                .file_stem()
                .and_then(|s| s.to_str())
                .map(wallpaper_core::clean_wallpaper_zip_title)
                .unwrap_or_else(|| "Web Wallpaper".to_string())
        });

    let mut _local_guards: Vec<ActivePathGuard> = vec![ActivePathGuard::global(&src_path)];
    if wallpaper_core::is_zip_file(&src_path) {
        let local_app_data = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData\RustWallpaper"));
        let downloads_dir = local_app_data.join("RustWallpaper").join("downloads");
        let zip_src = src_path.clone();
        let title_hint = req.title.clone();
        match tokio::task::spawn_blocking(move || {
            wallpaper_core::extract_wallpaper_from_zip(
                &zip_src,
                &downloads_dir,
                title_hint.as_deref(),
            )
        })
        .await
        {
            Ok(Ok(extracted)) => {
                _local_guards.push(ActivePathGuard::global(&extracted.media_path));
                final_dest = extracted.media_path;
                title = extracted.title;
                from_zip = true;
            }
            Ok(Err(wallpaper_core::ZipExtractError::NoSupportedMedia)) if only_if_wallpaper => {
                let json = serde_json::json!({
                    "success": false,
                    "ignored": true,
                    "message": "Archive does not contain a supported wallpaper"
                });
                send_json_response(stream, 200, "OK", &json, allowed_origin).await?;
                return Ok(());
            }
            Ok(Err(error)) => {
                let json = serde_json::json!({
                    "error": "ZIP Extraction Failed",
                    "message": error.to_string()
                });
                send_json_response(stream, 422, "Unprocessable Entity", &json, allowed_origin)
                    .await?;
                return Ok(());
            }
            Err(error) => {
                let json = serde_json::json!({
                    "error": "ZIP Extraction Failed",
                    "message": format!("ZIP extraction worker failed: {error}")
                });
                send_json_response(stream, 502, "Bad Gateway", &json, allowed_origin).await?;
                return Ok(());
            }
        }
    }

    import_and_respond(
        stream,
        tx,
        final_dest,
        title,
        req.monitor,
        req.apply.unwrap_or(true),
        from_zip,
        allowed_origin,
    )
    .await
}

const MAX_ICON_PACK_DOWNLOAD_BYTES: u64 = 150 * 1024 * 1024;
const MAX_ICON_PACK_HTML_BYTES: u64 = 10 * 1024 * 1024;
const ICON_PACK_DOWNLOAD_TIMEOUT_SECS: u64 = 30;

async fn handle_list_icon_packs(
    stream: &mut TcpStream,
    allowed_origin: Option<&str>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let packs = tokio::task::spawn_blocking(wallpaper_core::list_imported_icon_packs)
        .await
        .unwrap_or_default();
    let list: Vec<serde_json::Value> = packs
        .into_iter()
        .map(|p| {
            serde_json::json!({
                "id": p.id,
                "name": p.name,
                "icon_count": p.icon_count,
                "source_url": p.source_url,
            })
        })
        .collect();
    let payload = serde_json::Value::Array(list);
    send_json_response(stream, 200, "OK", &payload, allowed_origin).await
}

#[derive(Debug, serde::Deserialize)]
struct ImportLocalIconPackRequest {
    path: String,
    name: Option<String>,
    source_url: Option<String>,
    referrer: Option<String>,
    only_if_icon_pack: Option<bool>,
}

async fn handle_import_local_icon_pack(
    stream: &mut TcpStream,
    body: &str,
    allowed_origin: Option<&str>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let req: ImportLocalIconPackRequest = match serde_json::from_str(body) {
        Ok(r) => r,
        Err(e) => {
            let json = serde_json::json!({
                "error": "Bad Request",
                "message": format!("Invalid JSON body: {e}")
            });
            send_json_response(stream, 400, "Bad Request", &json, allowed_origin).await?;
            return Ok(());
        }
    };

    let src_path = PathBuf::from(req.path.trim());
    if !src_path.is_file() {
        let json = serde_json::json!({
            "error": "Not Found",
            "message": format!("Local file not found: {}", src_path.display())
        });
        send_json_response(stream, 404, "Not Found", &json, allowed_origin).await?;
        return Ok(());
    }

    if !wallpaper_core::is_icon_pack_archive_ext(&src_path) {
        let json = serde_json::json!({
            "error": "Unsupported File Type",
            "message": format!("Expected .zip, .rar, or .7z archive: {}", src_path.display())
        });
        send_json_response(stream, 400, "Bad Request", &json, allowed_origin).await?;
        return Ok(());
    }

    let only_if_icon_pack = req.only_if_icon_pack.unwrap_or(false);
    let name = req.name.filter(|s| !s.trim().is_empty());
    let source_url = req
        .source_url
        .filter(|s| !s.trim().is_empty())
        .or_else(|| req.referrer.filter(|s| !s.trim().is_empty()));

    match tokio::task::spawn_blocking(move || {
        wallpaper_core::import_icon_pack_archive(
            &src_path,
            name.as_deref(),
            source_url.as_deref(),
            only_if_icon_pack,
        )
    })
    .await
    {
        Ok(Ok(Some(pack))) => {
            let json = serde_json::json!({
                "success": true,
                "pack_id": pack.id,
                "name": pack.name,
                "icon_count": pack.icon_count,
            });
            send_json_response(stream, 200, "OK", &json, allowed_origin).await?;
        }
        Ok(Ok(None)) => {
            let json = serde_json::json!({
                "success": false,
                "ignored": true,
            });
            send_json_response(stream, 200, "OK", &json, allowed_origin).await?;
        }
        Ok(Err(err)) => {
            let json = serde_json::json!({
                "error": "Icon Pack Import Failed",
                "message": err.to_string(),
            });
            send_json_response(stream, 422, "Unprocessable Entity", &json, allowed_origin).await?;
        }
        Err(err) => {
            let json = serde_json::json!({
                "error": "Icon Pack Import Failed",
                "message": format!("Icon pack import worker failed: {err}"),
            });
            send_json_response(stream, 502, "Bad Gateway", &json, allowed_origin).await?;
        }
    }
    Ok(())
}

#[derive(Debug, serde::Deserialize)]
struct DownloadIconPackRequest {
    url: Option<String>,
    page_url: Option<String>,
    title: Option<String>,
}

fn archive_ext_from_url(url: &str) -> Option<&'static str> {
    let without_query = url.split(['?', '#']).next().unwrap_or(url);
    let lower = without_query.to_ascii_lowercase();
    if lower.ends_with(".zip") {
        Some("zip")
    } else if lower.ends_with(".rar") {
        Some("rar")
    } else if lower.ends_with(".7z") {
        Some("7z")
    } else {
        None
    }
}

fn detect_archive_ext_from_magic(path: &Path) -> Option<&'static str> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut buf = [0u8; 8];
    let n = std::io::Read::read(&mut file, &mut buf).ok()?;
    if n >= 4 && buf[..4] == [0x50, 0x4B, 0x03, 0x04] {
        Some("zip")
    } else if n >= 6 && buf[..6] == [0x52, 0x61, 0x72, 0x21, 0x1A, 0x07] {
        Some("rar")
    } else if n >= 6 && buf[..6] == [0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C] {
        Some("7z")
    } else {
        None
    }
}

fn is_probably_html_file(path: &Path) -> bool {
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let mut buf = [0u8; 256];
    let Ok(n) = std::io::Read::read(&mut f, &mut buf) else {
        return false;
    };
    let s = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
    s.contains("<!doctype") || s.contains("<html") || s.contains("<head") || s.contains("<body")
}

fn resolve_relative_url(base_url: &str, candidate: &str) -> Option<String> {
    let trimmed = candidate.trim();
    if trimmed.is_empty()
        || trimmed.starts_with("javascript:")
        || trimmed.starts_with('#')
        || trimmed.starts_with("data:")
    {
        return None;
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return Some(trimmed.to_string());
    }
    let scheme_end = base_url.find("://")?;
    let scheme = &base_url[..scheme_end];
    if let Some(rest) = trimmed.strip_prefix("//") {
        return Some(format!("{scheme}://{rest}"));
    }
    let after_scheme = &base_url[scheme_end + 3..];
    let origin_end = after_scheme
        .find('/')
        .map(|i| scheme_end + 3 + i)
        .unwrap_or(base_url.len());
    let origin = &base_url[..origin_end];
    if trimmed.starts_with('/') {
        Some(format!("{origin}{trimmed}"))
    } else {
        let base_dir = base_url
            .split(['?', '#'])
            .next()
            .unwrap_or(base_url)
            .rsplit_once('/')
            .map(|(dir, _)| dir)
            .unwrap_or(origin);
        Some(format!("{base_dir}/{trimmed}"))
    }
}

fn extract_archive_url_from_html(html: &str, base_url: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let mut candidates: Vec<(usize, String)> = Vec::new();
    for attr in ["href=", "data-url=", "data-href="] {
        let mut search_from = 0usize;
        while let Some(rel_idx) = lower[search_from..].find(attr) {
            let val_start = search_from + rel_idx + attr.len();
            let rest = &html[val_start..];
            let quote = rest.as_bytes().first().copied();
            let raw_val = if quote == Some(b'"') || quote == Some(b'\'') {
                let q = quote.unwrap() as char;
                rest[1..].split(q).next().unwrap_or("")
            } else {
                rest.split([' ', '>', '\r', '\n']).next().unwrap_or("")
            };
            let decoded = raw_val.replace("&amp;", "&");
            let val_lower = decoded.to_ascii_lowercase();
            let score = if archive_ext_from_url(&val_lower).is_some() {
                3
            } else if val_lower.contains("download")
                && (val_lower.contains(".zip")
                    || val_lower.contains(".rar")
                    || val_lower.contains(".7z")
                    || val_lower.contains("download.php"))
            {
                2
            } else {
                0
            };
            if score > 0 {
                if let Some(resolved) = resolve_relative_url(base_url, &decoded) {
                    candidates.push((score, resolved));
                }
            }
            search_from = val_start + 1;
            if search_from >= html.len() {
                break;
            }
        }
    }
    candidates.sort_by_key(|item| std::cmp::Reverse(item.0));
    candidates.into_iter().next().map(|(_, u)| u)
}

async fn download_bounded_with_timeout(
    url: String,
    dest: PathBuf,
    max_bytes: u64,
    timeout_secs: u64,
) -> Result<(), String> {
    let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancel_worker = cancelled.clone();
    let mut handle = tokio::task::spawn_blocking(move || {
        wallpaper_core::download_online_file_cancellable(
            &url,
            &dest,
            &cancel_worker,
            max_bytes,
            |_, _| {},
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    });

    match tokio::time::timeout(Duration::from_secs(timeout_secs), &mut handle).await {
        Ok(Ok(res)) => res,
        Ok(Err(e)) => Err(format!("Download worker panicked: {e}")),
        Err(_) => {
            cancelled.store(true, std::sync::atomic::Ordering::SeqCst);
            handle.abort();
            Err(format!("Download timed out after {timeout_secs}s"))
        }
    }
}

async fn handle_download_icon_pack(
    stream: &mut TcpStream,
    body: &str,
    allowed_origin: Option<&str>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let req: DownloadIconPackRequest = match serde_json::from_str(body) {
        Ok(r) => r,
        Err(e) => {
            let json = serde_json::json!({
                "error": "Bad Request",
                "message": format!("Invalid JSON body: {e}")
            });
            send_json_response(stream, 400, "Bad Request", &json, allowed_origin).await?;
            return Ok(());
        }
    };

    let primary_url = req
        .url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            req.page_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .map(str::to_string);

    let Some(target_url) = primary_url else {
        let json = serde_json::json!({
            "error": "Bad Request",
            "message": "Either 'url' or 'page_url' is required"
        });
        send_json_response(stream, 400, "Bad Request", &json, allowed_origin).await?;
        return Ok(());
    };

    if !target_url.starts_with("http://") && !target_url.starts_with("https://") {
        let json = serde_json::json!({
            "error": "Bad Request",
            "message": "URL must begin with http:// or https://"
        });
        send_json_response(stream, 400, "Bad Request", &json, allowed_origin).await?;
        return Ok(());
    }

    let local_app_data = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData\RustWallpaper"));
    let downloads_dir = local_app_data.join("RustWallpaper").join("downloads");
    let _ = std::fs::create_dir_all(&downloads_dir);
    let temp_id = uuid::Uuid::new_v4();

    let mut archive_url = target_url.clone();
    let mut temp_archive = downloads_dir.join(format!(
        "icon_pack_{temp_id}.{}",
        archive_ext_from_url(&archive_url).unwrap_or("bin")
    ));
    let mut _icon_pack_guards = vec![ActivePathGuard::global(&temp_archive)];

    if let Err(err) = download_bounded_with_timeout(
        archive_url.clone(),
        temp_archive.clone(),
        MAX_ICON_PACK_DOWNLOAD_BYTES,
        ICON_PACK_DOWNLOAD_TIMEOUT_SECS,
    )
    .await
    {
        let _ = std::fs::remove_file(&temp_archive);
        let json = serde_json::json!({
            "error": "Download Failed",
            "message": err
        });
        send_json_response(stream, 502, "Bad Gateway", &json, allowed_origin).await?;
        return Ok(());
    }

    // If the downloaded payload is an HTML page (e.g. vsthemes.org), extract the archive link and download it.
    if archive_ext_from_url(&archive_url).is_none() || is_probably_html_file(&temp_archive) {
        let html_bytes = std::fs::read(&temp_archive).unwrap_or_default();
        let _ = std::fs::remove_file(&temp_archive);
        let max_html = MAX_ICON_PACK_HTML_BYTES as usize;
        let html = String::from_utf8_lossy(&html_bytes[..html_bytes.len().min(max_html)]);
        let Some(discovered) = extract_archive_url_from_html(&html, &archive_url) else {
            let json = serde_json::json!({
                "error": "Icon Pack Not Found",
                "message": "Could not find a .zip, .rar, or .7z download link on the page"
            });
            send_json_response(stream, 422, "Unprocessable Entity", &json, allowed_origin).await?;
            return Ok(());
        };
        archive_url = discovered;
        temp_archive = downloads_dir.join(format!(
            "icon_pack_{temp_id}.{}",
            archive_ext_from_url(&archive_url).unwrap_or("bin")
        ));
        _icon_pack_guards.push(ActivePathGuard::global(&temp_archive));
        if let Err(err) = download_bounded_with_timeout(
            archive_url.clone(),
            temp_archive.clone(),
            MAX_ICON_PACK_DOWNLOAD_BYTES,
            ICON_PACK_DOWNLOAD_TIMEOUT_SECS,
        )
        .await
        {
            let _ = std::fs::remove_file(&temp_archive);
            let json = serde_json::json!({
                "error": "Download Failed",
                "message": err
            });
            send_json_response(stream, 502, "Bad Gateway", &json, allowed_origin).await?;
            return Ok(());
        }
    }

    // Ensure the temp file has a recognized archive extension via magic bytes if needed.
    if !wallpaper_core::is_icon_pack_archive_ext(&temp_archive) {
        if let Some(ext) = detect_archive_ext_from_magic(&temp_archive) {
            let renamed = temp_archive.with_extension(ext);
            _icon_pack_guards.push(ActivePathGuard::global(&renamed));
            if std::fs::rename(&temp_archive, &renamed).is_ok() {
                temp_archive = renamed;
            }
        }
    }

    let source_url = req
        .page_url
        .filter(|s| !s.trim().is_empty())
        .or(Some(target_url));
    let title = req.title.filter(|s| !s.trim().is_empty());
    let archive_for_worker = temp_archive.clone();
    let import_res = tokio::task::spawn_blocking(move || {
        wallpaper_core::import_icon_pack_archive(
            &archive_for_worker,
            title.as_deref(),
            source_url.as_deref(),
            false,
        )
    })
    .await;
    let _ = std::fs::remove_file(&temp_archive);

    match import_res {
        Ok(Ok(Some(pack))) => {
            let json = serde_json::json!({
                "success": true,
                "pack_id": pack.id,
                "name": pack.name,
                "icon_count": pack.icon_count,
            });
            send_json_response(stream, 200, "OK", &json, allowed_origin).await?;
        }
        Ok(Ok(None)) => {
            let json = serde_json::json!({
                "error": "Icon Pack Import Failed",
                "message": "Archive did not contain any supported icon files"
            });
            send_json_response(stream, 422, "Unprocessable Entity", &json, allowed_origin).await?;
        }
        Ok(Err(err)) => {
            let json = serde_json::json!({
                "error": "Icon Pack Import Failed",
                "message": err.to_string()
            });
            send_json_response(stream, 422, "Unprocessable Entity", &json, allowed_origin).await?;
        }
        Err(err) => {
            let json = serde_json::json!({
                "error": "Icon Pack Import Failed",
                "message": format!("Icon pack import worker failed: {err}")
            });
            send_json_response(stream, 502, "Bad Gateway", &json, allowed_origin).await?;
        }
    }
    Ok(())
}

const MAX_WIDGET_PACK_DOWNLOAD_BYTES: u64 = 150 * 1024 * 1024;
const MAX_GITHUB_RELEASE_JSON_BYTES: u64 = 2 * 1024 * 1024;
const WIDGET_PACK_DOWNLOAD_TIMEOUT_SECS: u64 = 30;

fn widget_pack_ext_from_url(url: &str) -> Option<&'static str> {
    let without_query = url.split(['?', '#']).next().unwrap_or(url);
    let lower = without_query.to_ascii_lowercase();
    if lower.ends_with(".rmskin") {
        Some("rmskin")
    } else if lower.ends_with(".zip") {
        Some("zip")
    } else {
        None
    }
}

fn is_safe_github_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg != "."
        && seg != ".."
        && seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn parse_github_repo_root(url: &str) -> Option<(String, String)> {
    let trimmed = url.trim();
    let without_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))?;
    let without_query = without_scheme
        .split(['?', '#'])
        .next()
        .unwrap_or(without_scheme);
    let (host, path) = without_query.split_once('/')?;
    if !host.eq_ignore_ascii_case("github.com") && !host.eq_ignore_ascii_case("www.github.com") {
        return None;
    }
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if segments.len() != 2 {
        return None;
    }
    let owner = segments[0];
    let repo = segments[1].strip_suffix(".git").unwrap_or(segments[1]);
    if !is_safe_github_segment(owner) || !is_safe_github_segment(repo) {
        return None;
    }
    Some((owner.to_string(), repo.to_string()))
}

fn github_latest_release_api_url(owner: &str, repo: &str) -> String {
    format!("https://api.github.com/repos/{owner}/{repo}/releases/latest")
}

fn github_main_archive_url(owner: &str, repo: &str) -> String {
    format!("https://github.com/{owner}/{repo}/archive/refs/heads/main.zip")
}

fn pick_github_release_asset_url(release_json: &str) -> Option<String> {
    let parsed: serde_json::Value = serde_json::from_str(release_json).ok()?;
    let assets = parsed.get("assets")?.as_array()?;
    let mut best: Option<(u8, String)> = None;
    for asset in assets {
        let Some(dl_url) = asset
            .get("browser_download_url")
            .and_then(|v| v.as_str())
            .map(str::trim)
        else {
            continue;
        };
        if !dl_url.starts_with("https://") && !dl_url.starts_with("http://") {
            continue;
        }
        let rank = match widget_pack_ext_from_url(dl_url) {
            Some("rmskin") => 2,
            Some("zip") => 1,
            _ => continue,
        };
        if best.as_ref().is_none_or(|(best_rank, _)| rank > *best_rank) {
            best = Some((rank, dl_url.to_string()));
        }
    }
    best.map(|(_, u)| u)
}

fn is_safe_widget_pack_id(id: &str) -> bool {
    let trimmed = id.trim();
    !trimmed.is_empty()
        && trimmed == id
        && trimmed != "."
        && trimmed != ".."
        && !trimmed.contains("..")
        && !trimmed.contains('/')
        && !trimmed.contains('\\')
        && !trimmed.contains(':')
        && !trimmed.contains('\0')
}

async fn handle_list_widget_packs(
    stream: &mut TcpStream,
    allowed_origin: Option<&str>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let packs =
        tokio::task::spawn_blocking(wallpaper_core::widget_packs::list_imported_widget_packs)
            .await
            .unwrap_or_default();
    let payload = serde_json::to_value(packs).unwrap_or_else(|_| serde_json::json!([]));
    send_json_response(stream, 200, "OK", &payload, allowed_origin).await
}

#[derive(Debug, serde::Deserialize)]
struct ImportLocalWidgetPackRequest {
    path: String,
    title: Option<String>,
    source_url: Option<String>,
}

async fn handle_import_local_widget_pack(
    stream: &mut TcpStream,
    body: &str,
    allowed_origin: Option<&str>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let req: ImportLocalWidgetPackRequest = match serde_json::from_str(body) {
        Ok(r) => r,
        Err(e) => {
            let json = serde_json::json!({
                "error": "Bad Request",
                "message": format!("Invalid JSON body: {e}")
            });
            send_json_response(stream, 400, "Bad Request", &json, allowed_origin).await?;
            return Ok(());
        }
    };

    let src_path = PathBuf::from(req.path.trim());
    if !src_path.is_file() {
        let json = serde_json::json!({
            "error": "Not Found",
            "message": format!("Local file not found: {}", src_path.display())
        });
        send_json_response(stream, 404, "Not Found", &json, allowed_origin).await?;
        return Ok(());
    }

    if !wallpaper_core::widget_packs::is_widget_pack_archive_ext(&src_path) {
        let json = serde_json::json!({
            "error": "Unsupported File Type",
            "message": format!("Expected .rmskin or .zip archive: {}", src_path.display())
        });
        send_json_response(stream, 400, "Bad Request", &json, allowed_origin).await?;
        return Ok(());
    }

    let _guard = ActivePathGuard::global(&src_path);
    let title = req.title.filter(|s| !s.trim().is_empty());
    let source_url = req.source_url.filter(|s| !s.trim().is_empty());

    match tokio::task::spawn_blocking(move || {
        wallpaper_core::widget_packs::import_widget_pack_archive(
            &src_path,
            title.as_deref(),
            source_url.as_deref(),
        )
    })
    .await
    {
        Ok(Ok(pack)) => {
            let json = serde_json::json!({
                "success": true,
                "pack": pack,
            });
            send_json_response(stream, 200, "OK", &json, allowed_origin).await?;
        }
        Ok(Err(err)) => {
            let json = serde_json::json!({
                "error": "Widget Pack Import Failed",
                "message": err,
            });
            send_json_response(stream, 422, "Unprocessable Entity", &json, allowed_origin).await?;
        }
        Err(err) => {
            let json = serde_json::json!({
                "error": "Widget Pack Import Failed",
                "message": format!("Widget pack import worker failed: {err}"),
            });
            send_json_response(stream, 502, "Bad Gateway", &json, allowed_origin).await?;
        }
    }
    Ok(())
}

#[derive(Debug, serde::Deserialize)]
struct DownloadWidgetPackRequest {
    url: String,
    title: Option<String>,
}

async fn handle_download_widget_pack(
    stream: &mut TcpStream,
    body: &str,
    allowed_origin: Option<&str>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let req: DownloadWidgetPackRequest = match serde_json::from_str(body) {
        Ok(r) => r,
        Err(e) => {
            let json = serde_json::json!({
                "error": "Bad Request",
                "message": format!("Invalid JSON body: {e}")
            });
            send_json_response(stream, 400, "Bad Request", &json, allowed_origin).await?;
            return Ok(());
        }
    };

    let target_url = req.url.trim().to_string();
    if !target_url.starts_with("http://") && !target_url.starts_with("https://") {
        let json = serde_json::json!({
            "error": "Bad Request",
            "message": "URL must begin with http:// or https://"
        });
        send_json_response(stream, 400, "Bad Request", &json, allowed_origin).await?;
        return Ok(());
    }

    let downloads_dir = default_data_dir().join("downloads");
    let _ = std::fs::create_dir_all(&downloads_dir);
    let temp_id = uuid::Uuid::new_v4();

    // If URL is a GitHub repo root, try resolving the latest release .rmskin/.zip asset first,
    // falling back to the main branch zip archive.
    let download_url = if let Some((owner, repo)) = parse_github_repo_root(&target_url) {
        let api_url = github_latest_release_api_url(&owner, &repo);
        let release_json_path = downloads_dir.join(format!("widget_release_{temp_id}.json"));
        let _release_guard = ActivePathGuard::global(&release_json_path);
        let release_asset = match download_bounded_with_timeout(
            api_url,
            release_json_path.clone(),
            MAX_GITHUB_RELEASE_JSON_BYTES,
            WIDGET_PACK_DOWNLOAD_TIMEOUT_SECS,
        )
        .await
        {
            Ok(()) => {
                let raw = std::fs::read_to_string(&release_json_path).unwrap_or_default();
                let _ = std::fs::remove_file(&release_json_path);
                pick_github_release_asset_url(&raw)
            }
            Err(_) => {
                let _ = std::fs::remove_file(&release_json_path);
                None
            }
        };
        release_asset.unwrap_or_else(|| github_main_archive_url(&owner, &repo))
    } else {
        target_url.clone()
    };

    let mut temp_archive = downloads_dir.join(format!(
        "widget_pack_{temp_id}.{}",
        widget_pack_ext_from_url(&download_url).unwrap_or("bin")
    ));
    let mut _widget_pack_guards = vec![ActivePathGuard::global(&temp_archive)];

    if let Err(err) = download_bounded_with_timeout(
        download_url,
        temp_archive.clone(),
        MAX_WIDGET_PACK_DOWNLOAD_BYTES,
        WIDGET_PACK_DOWNLOAD_TIMEOUT_SECS,
    )
    .await
    {
        let _ = std::fs::remove_file(&temp_archive);
        let json = serde_json::json!({
            "error": "Download Failed",
            "message": err
        });
        send_json_response(stream, 502, "Bad Gateway", &json, allowed_origin).await?;
        return Ok(());
    }

    if is_probably_html_file(&temp_archive) {
        let _ = std::fs::remove_file(&temp_archive);
        let json = serde_json::json!({
            "error": "Invalid Archive",
            "message": "Downloaded content is an HTML page, not a .rmskin or .zip archive"
        });
        send_json_response(stream, 422, "Unprocessable Entity", &json, allowed_origin).await?;
        return Ok(());
    }

    if !wallpaper_core::widget_packs::is_widget_pack_archive_ext(&temp_archive) {
        if let Some("zip") = detect_archive_ext_from_magic(&temp_archive) {
            let renamed = temp_archive.with_extension("zip");
            _widget_pack_guards.push(ActivePathGuard::global(&renamed));
            if std::fs::rename(&temp_archive, &renamed).is_ok() {
                temp_archive = renamed;
            }
        }
    }

    if !wallpaper_core::widget_packs::is_widget_pack_archive_ext(&temp_archive) {
        let _ = std::fs::remove_file(&temp_archive);
        let json = serde_json::json!({
            "error": "Unsupported File Type",
            "message": "Downloaded file is not a supported .rmskin or .zip widget pack archive"
        });
        send_json_response(stream, 422, "Unprocessable Entity", &json, allowed_origin).await?;
        return Ok(());
    }

    let title = req.title.filter(|s| !s.trim().is_empty());
    let source_url = Some(target_url);
    let archive_for_worker = temp_archive.clone();
    let import_res = tokio::task::spawn_blocking(move || {
        wallpaper_core::widget_packs::import_widget_pack_archive(
            &archive_for_worker,
            title.as_deref(),
            source_url.as_deref(),
        )
    })
    .await;
    let _ = std::fs::remove_file(&temp_archive);

    match import_res {
        Ok(Ok(pack)) => {
            let json = serde_json::json!({
                "success": true,
                "pack": pack,
            });
            send_json_response(stream, 200, "OK", &json, allowed_origin).await?;
        }
        Ok(Err(err)) => {
            let json = serde_json::json!({
                "error": "Widget Pack Import Failed",
                "message": err,
            });
            send_json_response(stream, 422, "Unprocessable Entity", &json, allowed_origin).await?;
        }
        Err(err) => {
            let json = serde_json::json!({
                "error": "Widget Pack Import Failed",
                "message": format!("Widget pack import worker failed: {err}"),
            });
            send_json_response(stream, 502, "Bad Gateway", &json, allowed_origin).await?;
        }
    }
    Ok(())
}

#[derive(Debug, serde::Deserialize)]
struct DeleteWidgetPackRequest {
    id: String,
}

async fn handle_delete_widget_pack(
    stream: &mut TcpStream,
    body: &str,
    allowed_origin: Option<&str>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let req: DeleteWidgetPackRequest = match serde_json::from_str(body) {
        Ok(r) => r,
        Err(e) => {
            let json = serde_json::json!({
                "error": "Bad Request",
                "message": format!("Invalid JSON body: {e}")
            });
            send_json_response(stream, 400, "Bad Request", &json, allowed_origin).await?;
            return Ok(());
        }
    };

    if !is_safe_widget_pack_id(&req.id) {
        let json = serde_json::json!({
            "error": "Bad Request",
            "message": "Invalid widget pack id"
        });
        send_json_response(stream, 400, "Bad Request", &json, allowed_origin).await?;
        return Ok(());
    }

    let id = req.id;
    let id_for_worker = id.clone();
    match tokio::task::spawn_blocking(move || {
        wallpaper_core::widget_packs::delete_imported_widget_pack(&id_for_worker)
    })
    .await
    {
        Ok(Ok(())) => {
            let json = serde_json::json!({
                "success": true,
                "id": id,
            });
            send_json_response(stream, 200, "OK", &json, allowed_origin).await?;
        }
        Ok(Err(err)) => {
            let is_not_found = err.to_ascii_lowercase().contains("not found");
            let (code, text) = if is_not_found {
                (404, "Not Found")
            } else {
                (422, "Unprocessable Entity")
            };
            let json = serde_json::json!({
                "error": "Widget Pack Delete Failed",
                "message": err,
            });
            send_json_response(stream, code, text, &json, allowed_origin).await?;
        }
        Err(err) => {
            let json = serde_json::json!({
                "error": "Widget Pack Delete Failed",
                "message": format!("Widget pack delete worker failed: {err}"),
            });
            send_json_response(stream, 502, "Bad Gateway", &json, allowed_origin).await?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn import_and_respond(
    stream: &mut TcpStream,
    tx: &SyncSender<PendingRequest>,
    final_dest: PathBuf,
    title: String,
    monitor: Option<String>,
    should_apply: bool,
    from_zip: bool,
    allowed_origin: Option<&str>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // Import into library via IPC
    let import_cmd = Command::ImportWallpaper {
        path: final_dest.to_string_lossy().to_string(),
        title: Some(title.clone()),
        replace_existing: false,
    };

    let import_res = dispatch_command(tx, import_cmd).await;
    match import_res {
        Ok(Response::Accepted) => {}
        Ok(Response::Error { message, .. }) => {
            let json = serde_json::json!({
                "error": "Import Failed",
                "message": message
            });
            send_json_response(stream, 500, "Internal Server Error", &json, allowed_origin).await?;
            return Ok(());
        }
        Err(e) => {
            let json = serde_json::json!({
                "error": "IPC Communication Error",
                "message": e
            });
            send_json_response(stream, 500, "Internal Server Error", &json, allowed_origin).await?;
            return Ok(());
        }
        _ => {}
    }

    // Find the newly imported wallpaper in the library
    let mut wallpaper_id = None;
    let mut resolved_title = title.clone();
    let mut width = None;
    let mut height = None;
    let mut media_type = "video";
    let downloaded_ext = final_dest
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if matches!(
        downloaded_ext.as_str(),
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp"
    ) {
        media_type = "image";
    } else if matches!(downloaded_ext.as_str(), "html" | "htm") {
        if final_dest
            .parent()
            .is_some_and(|dir| dir.join("scene_meta.json").is_file())
        {
            media_type = "scene";
        } else {
            media_type = "web";
        }
    }

    // Metadata extraction is asynchronous in the library. Wait briefly for the actual
    // dimensions so the extension can report what was downloaded, not just the URL hint.
    let metadata_deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        if let Ok(Response::WallpaperList(list)) =
            dispatch_command(tx, Command::ListWallpapers).await
        {
            let final_dest_str = final_dest.to_string_lossy();
            if let Some(wp) = list.iter().find(|w| {
                w.source() == final_dest_str
                    || std::path::Path::new(w.source()) == final_dest.as_path()
            }) {
                wallpaper_id = Some(wp.id);
                resolved_title = wp.title().to_string();
                width = wp.metadata.width;
                height = wp.metadata.height;
                if (width.is_some() && height.is_some() && !wp.metadata.is_processing())
                    || wp.metadata.is_failed()
                {
                    break;
                }
            }
        }
        if tokio::time::Instant::now() >= metadata_deadline {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    // Read image dimensions directly if the asynchronous worker has not finished yet.
    if media_type == "image" && (width.is_none() || height.is_none()) {
        if let Ok(reader) = image::ImageReader::open(&final_dest) {
            if let Ok(reader) = reader.with_guessed_format() {
                if let Ok(image) = reader.decode() {
                    width = Some(image.width());
                    height = Some(image.height());
                }
            }
        }
    }

    // Apply wallpaper if requested (defaults to true)
    let mut applied = false;
    if should_apply {
        if let Some(id) = wallpaper_id {
            let apply_cmd = Command::ApplyWallpaper {
                wallpaper_id: id,
                monitor: monitor.clone(),
            };
            match dispatch_command(tx, apply_cmd).await {
                Ok(Response::Accepted) => applied = true,
                Ok(Response::Error { message, .. }) => {
                    let json = serde_json::json!({
                        "error": "Wallpaper Apply Failed",
                        "message": format!("Downloaded and added to the library, but could not apply it: {message}"),
                        "downloaded": true,
                        "wallpaper_id": id.to_string(),
                        "media_type": media_type,
                        "width": width,
                        "height": height
                    });
                    send_json_response(stream, 422, "Unprocessable Entity", &json, allowed_origin)
                        .await?;
                    return Ok(());
                }
                Err(error) => {
                    let json = serde_json::json!({
                        "error": "Wallpaper Apply Failed",
                        "message": format!("Downloaded and added to the library, but the app could not apply it: {error}"),
                        "downloaded": true,
                        "wallpaper_id": id.to_string(),
                        "media_type": media_type,
                        "width": width,
                        "height": height
                    });
                    send_json_response(stream, 502, "Bad Gateway", &json, allowed_origin).await?;
                    return Ok(());
                }
                _ => {}
            }
        }
    }

    let payload = serde_json::json!({
        "success": true,
        "message": if applied { "Wallpaper imported and applied successfully" } else { "Wallpaper imported and added to library" },
        "applied": applied,
        "from_zip": from_zip,
        "wallpaper_id": wallpaper_id.map(|id| id.to_string()),
        "title": resolved_title,
        "media_type": media_type,
        "width": width,
        "height": height,
        "resolution": match (width, height) {
            (Some(width), Some(height)) => format!("{width} Ã— {height}"),
            _ => "Resolution unavailable".to_string()
        },
        "source": final_dest.to_string_lossy(),
        "monitor": monitor.unwrap_or_else(|| "all".into())
    });

    send_json_response(stream, 200, "OK", &payload, allowed_origin).await
}

#[derive(Debug, serde::Deserialize)]
struct ActionRequest {
    action: String,
    monitor: Option<String>,
    profile: Option<String>,
    volume: Option<u32>,
}

async fn handle_action(
    stream: &mut TcpStream,
    tx: &SyncSender<PendingRequest>,
    body: &str,
    allowed_origin: Option<&str>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let req: ActionRequest = match serde_json::from_str(body) {
        Ok(r) => r,
        Err(e) => {
            let json = serde_json::json!({
                "error": "Bad Request",
                "message": format!("Invalid JSON body: {e}")
            });
            send_json_response(stream, 400, "Bad Request", &json, allowed_origin).await?;
            return Ok(());
        }
    };

    let cmd = match req.action.to_lowercase().as_str() {
        "pause" => Command::Pause {
            monitor: req.monitor,
        },
        "resume" => Command::Resume {
            monitor: req.monitor,
        },
        "mute" => Command::SetMute {
            monitor: req.monitor,
            muted: true,
        },
        "unmute" => Command::SetMute {
            monitor: req.monitor,
            muted: false,
        },
        "volume" => Command::SetVolume {
            monitor: req.monitor,
            volume: req.volume.unwrap_or(50).min(100),
        },
        "next" => {
            let list = match dispatch_command(tx, Command::ListWallpapers).await {
                Ok(Response::WallpaperList(list)) if !list.is_empty() => list,
                Ok(Response::WallpaperList(_)) => {
                    let json = serde_json::json!({
                        "error": "No Wallpapers",
                        "message": "No wallpapers in library to cycle"
                    });
                    send_json_response(stream, 404, "Not Found", &json, allowed_origin).await?;
                    return Ok(());
                }
                Ok(Response::Error { message, .. }) => {
                    let json = serde_json::json!({ "error": message });
                    send_json_response(stream, 500, "Internal Server Error", &json, allowed_origin)
                        .await?;
                    return Ok(());
                }
                Err(e) => {
                    let json = serde_json::json!({ "error": e });
                    send_json_response(stream, 500, "Internal Server Error", &json, allowed_origin)
                        .await?;
                    return Ok(());
                }
                _ => {
                    let json = serde_json::json!({
                        "error": "No Wallpapers",
                        "message": "Unexpected response listing wallpapers"
                    });
                    send_json_response(stream, 500, "Internal Server Error", &json, allowed_origin)
                        .await?;
                    return Ok(());
                }
            };

            let active_source = match dispatch_command(
                tx,
                Command::GetStatus {
                    monitor: req.monitor.clone(),
                },
            )
            .await
            {
                Ok(Response::PlayerStatus(players)) => players
                    .into_iter()
                    .find(|p| p.source.is_some())
                    .and_then(|p| p.source),
                _ => None,
            };

            let next_idx = active_source
                .as_deref()
                .and_then(|src| list.iter().position(|wp| wp.source() == src))
                .map(|idx| (idx + 1) % list.len())
                .unwrap_or(0);

            Command::ApplyWallpaper {
                wallpaper_id: list[next_idx].id,
                monitor: req.monitor,
            }
        }
        "profile" => {
            if let Some(p) = req
                .profile
                .and_then(|s| wallpaper_core::PerformanceProfile::parse(&s))
            {
                Command::SetProfile { profile: p }
            } else {
                let json = serde_json::json!({
                    "error": "Bad Request",
                    "message": "Expected profile: eco, balanced, or performance"
                });
                send_json_response(stream, 400, "Bad Request", &json, allowed_origin).await?;
                return Ok(());
            }
        }
        act => {
            let json = serde_json::json!({
                "error": "Unknown Action",
                "message": format!("Action '{act}' is not supported")
            });
            send_json_response(stream, 400, "Bad Request", &json, allowed_origin).await?;
            return Ok(());
        }
    };

    match dispatch_command(tx, cmd).await {
        Ok(Response::Accepted)
        | Ok(Response::PlaybackChanged { .. })
        | Ok(Response::Profile(..)) => {
            let json = serde_json::json!({ "success": true });
            send_json_response(stream, 200, "OK", &json, allowed_origin).await
        }
        Ok(Response::Error { message, .. }) => {
            let json = serde_json::json!({ "error": message });
            send_json_response(stream, 500, "Internal Server Error", &json, allowed_origin).await
        }
        Err(e) => {
            let json = serde_json::json!({ "error": e });
            send_json_response(stream, 500, "Internal Server Error", &json, allowed_origin).await
        }
        _ => {
            let json = serde_json::json!({ "success": true });
            send_json_response(stream, 200, "OK", &json, allowed_origin).await
        }
    }
}

async fn handle_extension_update_manifest(
    stream: &mut TcpStream,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let xml = format!(
        "<?xml version='1.0' encoding='UTF-8'?>\n\
<gupdate xmlns='http://www.google.com/update2/response' protocol='2.0'>\n  \
  <app appid='{}'>\n    \
    <updatecheck codebase='http://127.0.0.1:24242/extension/rust-wallpaper.crx' version='{}' />\n  \
  </app>\n\
</gupdate>\n",
        wallpaper_windows::EXTENSION_ID,
        wallpaper_windows::EXTENSION_VERSION
    );

    let response = format!(
        "HTTP/1.1 200 OK\r\n\
Content-Type: application/xml; charset=utf-8\r\n\
Content-Length: {}\r\n\
Connection: close\r\n\r\n\
{}",
        xml.len(),
        xml
    );
    stream.write_all(response.as_bytes()).await?;
    stream.flush().await?;
    Ok(())
}

async fn handle_extension_crx_download(
    stream: &mut TcpStream,
    allowed_origin: Option<&str>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let crx_path = match wallpaper_windows::find_crx_candidate() {
        Some(p) => p,
        None => {
            let json = serde_json::json!({
                "error": "Not Found",
                "message": "Packaged chrome.crx file not found on disk"
            });
            send_json_response(stream, 404, "Not Found", &json, allowed_origin).await?;
            return Ok(());
        }
    };

    let bytes = match tokio::fs::read(&crx_path).await {
        Ok(b) => b,
        Err(e) => {
            let json = serde_json::json!({
                "error": "Read Error",
                "message": format!("Failed to read CRX file: {e}")
            });
            send_json_response(stream, 500, "Internal Server Error", &json, allowed_origin).await?;
            return Ok(());
        }
    };

    let header = format!(
        "HTTP/1.1 200 OK\r\n\
Content-Type: application/x-chrome-extension\r\n\
Content-Disposition: attachment; filename=\"rust-wallpaper.crx\"\r\n\
Content-Length: {}\r\n\
Connection: close\r\n\r\n",
        bytes.len()
    );
    stream.write_all(header.as_bytes()).await?;
    stream.write_all(&bytes).await?;
    stream.flush().await?;
    Ok(())
}

async fn handle_extension_register(
    stream: &mut TcpStream,
    allowed_origin: Option<&str>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    match wallpaper_windows::register_browser_extension(None) {
        Ok(()) => {
            let json = serde_json::json!({
                "success": true,
                "registered": true,
                "extension_id": wallpaper_windows::EXTENSION_ID,
                "message": "Browser extension registered in Windows Registry"
            });
            send_json_response(stream, 200, "OK", &json, allowed_origin).await?;
        }
        Err(e) => {
            let json = serde_json::json!({
                "success": false,
                "error": e
            });
            send_json_response(stream, 500, "Internal Server Error", &json, allowed_origin).await?;
        }
    }
    Ok(())
}

async fn handle_extension_install_page(
    stream: &mut TcpStream,
    state: &WebApiState,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let register_nonce = state.issue_register_nonce();
    let is_reg = wallpaper_windows::is_browser_extension_registered();
    let status_html = if is_reg {
        r#"<span class="pill pill-ok">Active &amp; Registered</span>"#
    } else {
        r#"<span class="pill pill-warn">Not Registered</span>"#
    };
    let unpacked_path = wallpaper_windows::copy_extension_path_hint();
    let unpacked_display = unpacked_path
        .to_string_lossy()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");

    let html = format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>RustWallpaper Companion â€” Setup &amp; Test</title>
  <style>
    :root {{
      --bg: #0A0B0E;
      --surface: #12141C;
      --border: #1D212D;
      --accent: #7C7CFF;
      --accent-hover: #6A6AE6;
      --text: #F1F5F9;
      --muted: #94A3B8;
      --ok: #22C55E;
      --warn: #F59E0B;
      --err: #EF4444;
    }}
    * {{ box-sizing: border-box; }}
    body {{
      font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
      background: var(--bg);
      color: var(--text);
      display: flex;
      align-items: center;
      justify-content: center;
      min-height: 100vh;
      margin: 0;
      padding: 24px;
    }}
    .card {{
      background: var(--surface);
      border: 1px solid var(--border);
      border-radius: 12px;
      padding: 28px;
      max-width: 600px;
      width: 100%;
    }}
    .header {{
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 12px;
      margin-bottom: 12px;
    }}
    h1 {{ font-size: 18px; margin: 0; font-weight: 600; letter-spacing: -0.01em; }}
    p {{ font-size: 13px; line-height: 1.55; color: var(--muted); margin: 0 0 14px; }}
    .pill {{
      display: inline-flex;
      align-items: center;
      gap: 6px;
      padding: 3px 9px;
      border-radius: 999px;
      font-size: 11px;
      font-weight: 600;
      background: rgba(255,255,255,0.05);
      border: 1px solid var(--border);
    }}
    .pill-ok {{ color: var(--ok); border-color: rgba(34,197,94,0.3); }}
    .pill-warn {{ color: var(--warn); border-color: rgba(245,158,11,0.3); }}
    .pill-err {{ color: var(--err); border-color: rgba(239,68,68,0.3); }}
    .section {{
      background: var(--bg);
      border: 1px solid var(--border);
      border-radius: 8px;
      padding: 14px 16px;
      margin-bottom: 14px;
      font-size: 13px;
    }}
    .section h2 {{
      font-size: 12px;
      text-transform: uppercase;
      letter-spacing: 0.06em;
      color: var(--muted);
      margin: 0 0 8px;
    }}
    .kv {{ display: flex; justify-content: space-between; gap: 8px; margin: 4px 0; font-size: 12px; }}
    .kv span:first-child {{ color: var(--muted); }}
    code {{
      background: rgba(124,124,255,0.1);
      color: #C7C7FF;
      padding: 2px 6px;
      border-radius: 4px;
      font-size: 11.5px;
      word-break: break-all;
    }}
    ol {{ margin: 6px 0 0; padding-left: 18px; color: var(--muted); font-size: 12.5px; line-height: 1.65; }}
    ol strong {{ color: var(--text); }}
    .actions {{ display: flex; flex-wrap: wrap; gap: 8px; margin-top: 16px; }}
    .btn {{
      display: inline-flex;
      align-items: center;
      padding: 8px 14px;
      background: var(--accent);
      color: #fff;
      text-decoration: none;
      border-radius: 6px;
      font-weight: 600;
      font-size: 12.5px;
      cursor: pointer;
      border: 1px solid transparent;
    }}
    .btn:hover {{ background: var(--accent-hover); }}
    .btn-ghost {{
      background: transparent;
      border-color: var(--border);
      color: var(--text);
    }}
    .btn-ghost:hover {{ background: rgba(255,255,255,0.04); }}
    .links {{ display: flex; flex-wrap: wrap; gap: 12px; margin-top: 8px; font-size: 12px; }}
    .links a {{ color: var(--accent); text-decoration: none; }}
    .links a:hover {{ text-decoration: underline; }}
  </style>
</head>
<body>
  <div class="card">
    <div class="header">
      <h1>RustWallpaper Companion</h1>
      <span id="daemon-badge" class="pill pill-warn">Checking daemon...</span>
    </div>
    <p>Send live videos, GIFs, and wallpapers from Chrome, Edge, or Brave directly to your desktop wallpaper engine.</p>

    <div class="section">
      <h2>Status</h2>
      <div class="kv"><span>Registry</span><span>{}</span></div>
      <div class="kv"><span>Local Extension ID</span><code>{}</code></div>
      <div class="kv"><span>Version</span><code>v{}</code></div>
      <div class="kv"><span>Unpacked Path</span><code>{}</code></div>
    </div>

    <div class="section">
      <h2>2-Step Load Unpacked (Local / Dev)</h2>
      <ol>
        <li>Open <code>chrome://extensions</code> (or <code>brave://extensions</code> / <code>edge://extensions</code>) and enable <strong>Developer mode</strong>.</li>
        <li>Click <strong>Load unpacked</strong> and select the unpacked path above (or paste it with <code>Ctrl+V</code> &amp; <code>Enter</code>).</li>
      </ol>
    </div>

    <div class="section">
      <h2>Chrome Web Store &amp; Quick Tests</h2>
      <p style="margin-bottom:6px;">Both local unpacked builds and Chrome Web Store installs connect automatically to <code>127.0.0.1:24242</code> via Bearer token auth.</p>
      <div class="links">
        <a href="/api/status" target="_blank">Test /api/status</a>
        <a href="/api/system-stats" target="_blank">Test /api/system-stats</a>
        <a href="https://chrome.google.com/webstore/devconsole" target="_blank">Chrome Developer Console</a>
      </div>
    </div>

    <div class="actions">
      <a href="/extension/rust-wallpaper.crx" class="btn">Download .CRX</a>
      <button onclick="register()" class="btn btn-ghost">Re-register Registry</button>
    </div>
  </div>
  <script>
    async function checkDaemon() {{
      const badge = document.getElementById('daemon-badge');
      try {{
        const res = await fetch('/api/status');
        if (!res.ok) throw new Error('HTTP ' + res.status);
        const data = await res.json();
        const count = Array.isArray(data.monitors) ? data.monitors.length : 0;
        badge.className = 'pill pill-ok';
        badge.textContent = 'Daemon Online Â· v' + (data.version || '?') + ' Â· ' + count + ' monitor(s)';
      }} catch (e) {{
        badge.className = 'pill pill-err';
        badge.textContent = 'Daemon Offline';
      }}
    }}
    async function register() {{
      const res = await fetch('/extension/register', {{
        method: 'POST',
        headers: {{
          'X-RustWallpaper-Register-Nonce': '{}'
        }}
      }});
      const data = await res.json().catch(() => ({{}}));
      if (res.ok && data.success) {{
        location.reload();
      }} else {{
        alert('Registration failed: ' + (data.error || data.message || ('HTTP ' + res.status)));
      }}
    }}
    checkDaemon();
  </script>
</body>
</html>"#,
        status_html,
        wallpaper_windows::EXTENSION_ID,
        env!("CARGO_PKG_VERSION"),
        unpacked_display,
        register_nonce,
    );

    let response = format!(
        "HTTP/1.1 200 OK\r\n\
Content-Type: text/html; charset=utf-8\r\n\
Content-Length: {}\r\n\
Connection: close\r\n\r\n\
{}",
        html.len(),
        html
    );
    stream.write_all(response.as_bytes()).await?;
    stream.flush().await?;
    Ok(())
}

async fn dispatch_command(
    tx: &SyncSender<PendingRequest>,
    command: Command,
) -> Result<Response, String> {
    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
    let request = RequestEnvelope::new(command);
    tx.send(PendingRequest {
        request,
        reply: reply_tx,
    })
    .map_err(|e| format!("Daemon IPC queue disconnected: {e}"))?;

    match tokio::time::timeout(Duration::from_secs(10), reply_rx).await {
        Ok(Ok(response_env)) => Ok(response_env.result),
        Ok(Err(_)) => Err("Daemon dropped the response channel".into()),
        Err(_) => Err("Timed out waiting for daemon response".into()),
    }
}

fn expected_extension_origin() -> String {
    format!("chrome-extension://{}", wallpaper_windows::EXTENSION_ID)
}

fn is_allowed_origin_for_port(origin: &str, port: u16) -> bool {
    origin == expected_extension_origin()
        || origin == format!("http://127.0.0.1:{port}")
        || origin == format!("http://localhost:{port}")
}

#[cfg(test)]
fn is_allowed_origin(origin: &str) -> bool {
    is_allowed_origin_for_port(origin, DEFAULT_PORT)
}

fn resolve_cors_origin(_allowed_origin: Option<&str>) -> String {
    expected_extension_origin()
}

async fn send_cors_preflight(
    stream: &mut TcpStream,
    allowed_origin: Option<&str>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let cors_origin = resolve_cors_origin(allowed_origin);
    let response = format!(
        "HTTP/1.1 204 No Content\r\n\
Access-Control-Allow-Origin: {cors_origin}\r\n\
Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
Access-Control-Allow-Headers: Content-Type, Authorization, X-RustWallpaper-Token, X-RustWallpaper-Register-Nonce\r\n\
Access-Control-Allow-Private-Network: true\r\n\
Access-Control-Max-Age: 86400\r\n\
Vary: Origin\r\n\
Content-Length: 0\r\n\
Connection: close\r\n\r\n"
    );
    stream.write_all(response.as_bytes()).await?;
    stream.flush().await?;
    Ok(())
}

async fn send_json_response(
    stream: &mut TcpStream,
    status_code: u16,
    status_text: &str,
    payload: &serde_json::Value,
    allowed_origin: Option<&str>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    send_json_response_with_headers(
        stream,
        status_code,
        status_text,
        payload,
        allowed_origin,
        &[],
    )
    .await
}

async fn send_json_response_with_headers(
    stream: &mut TcpStream,
    status_code: u16,
    status_text: &str,
    payload: &serde_json::Value,
    allowed_origin: Option<&str>,
    extra_headers: &[(&str, &str)],
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let body = serde_json::to_string_pretty(payload)?;
    let cors_origin = resolve_cors_origin(allowed_origin);
    let mut extra = String::new();
    for (name, value) in extra_headers {
        extra.push_str(name);
        extra.push_str(": ");
        extra.push_str(value);
        extra.push_str("\r\n");
    }
    let response = format!(
        "HTTP/1.1 {status_code} {status_text}\r\n\
Content-Type: application/json; charset=utf-8\r\n\
Access-Control-Allow-Origin: {cors_origin}\r\n\
Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
Access-Control-Allow-Headers: Content-Type, Authorization, X-RustWallpaper-Token, X-RustWallpaper-Register-Nonce\r\n\
Access-Control-Allow-Private-Network: true\r\n\
Vary: Origin\r\n\
{extra}\
Content-Length: {}\r\n\
Connection: close\r\n\r\n\
{}",
        body.len(),
        body
    );
    stream.write_all(response.as_bytes()).await?;
    stream.flush().await?;
    Ok(())
}

async fn send_response(
    stream: &mut TcpStream,
    status_code: u16,
    status_text: &str,
    message: &str,
    allowed_origin: Option<&str>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let json = serde_json::json!({
        "status": status_code,
        "message": message
    });
    send_json_response(stream, status_code, status_text, &json, allowed_origin).await
}

#[cfg(test)]
mod security_tests {
    use super::*;

    #[test]
    fn only_companion_extension_and_loopback_origins_are_allowed() {
        assert!(is_allowed_origin(&format!(
            "chrome-extension://{}",
            wallpaper_windows::EXTENSION_ID
        )));
        assert!(is_allowed_origin("http://127.0.0.1:24242"));
        assert!(is_allowed_origin("http://localhost:24242"));
        for origin in [
            "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "https://evil.example",
            "null",
            "http://127.0.0.1.evil.example:24242",
            "chrome-extension://",
            "chrome-extension://bad/path",
        ] {
            assert!(!is_allowed_origin(origin), "allowed {origin}");
        }
    }

    #[test]
    fn web_asset_filename_sanitization_blocks_traversal() {
        assert_eq!(
            sanitize_web_asset_filename("stream-tokyo.html"),
            Some("stream-tokyo.html")
        );
        assert_eq!(
            sanitize_web_asset_filename("widget_1.htm"),
            Some("widget_1.htm")
        );
        for bad in [
            "",
            "..",
            "../secret.html",
            "sub/file.html",
            "sub\\file.html",
            "%2e%2e/file.html",
            ".hidden.html",
            "file\0.html",
        ] {
            assert_eq!(sanitize_web_asset_filename(bad), None, "accepted {bad}");
        }
    }

    #[test]
    fn resolve_cors_origin_is_strictly_pinned_to_companion_extension() {
        let local = format!("chrome-extension://{}", wallpaper_windows::EXTENSION_ID);
        assert_eq!(resolve_cors_origin(Some(&local)), local);

        let cws = "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        assert_eq!(resolve_cors_origin(Some(cws)), local);

        let loopback = "http://127.0.0.1:24242";
        assert_eq!(resolve_cors_origin(Some(loopback)), local);

        assert_eq!(resolve_cors_origin(Some("https://evil.example")), local);
        assert_eq!(resolve_cors_origin(None), local);
    }

    #[test]
    fn constant_time_eq_checks_exact_bytes() {
        assert!(constant_time_eq(b"abcdef123456", b"abcdef123456"));
        assert!(!constant_time_eq(b"abcdef123456", b"abcdef123457"));
        assert!(!constant_time_eq(b"abcdef123456", b"abcdef12345"));
        assert!(!constant_time_eq(b"", b"a"));
        assert!(constant_time_eq(b"", b""));
    }

    async fn spawn_test_server(
        max_connections: usize,
        header_timeout: Duration,
    ) -> (
        std::net::SocketAddr,
        WebApiState,
        PathBuf,
        tokio::task::JoinHandle<()>,
    ) {
        let temp_dir =
            std::env::temp_dir().join(format!("rw_web_api_test_{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let state = WebApiState {
            api_token: "0123456789abcdef0123456789abcdef".to_string(),
            data_dir: temp_dir.clone(),
            pairing_state: Arc::new(Mutex::new(PairingThrottleState::default())),
            pairing_max_failures: PAIRING_MAX_FAILURES,
            pairing_base_backoff: Duration::ZERO,
            pairing_lockout: PAIRING_LOCKOUT_DURATION,
            register_nonces: Arc::new(Mutex::new(HashMap::new())),
            register_nonce_ttl: REGISTER_NONCE_TTL,
            max_connections,
            header_timeout,
            body_timeout: Duration::from_secs(5),
            body_idle_timeout: Duration::from_secs(2),
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, _rx) = std::sync::mpsc::sync_channel(8);
        let stats = std::sync::Arc::new(std::sync::RwLock::new(
            wallpaper_core::SystemStats::default(),
        ));
        let server_state = state.clone();
        let handle = tokio::spawn(async move {
            server_loop_with_listener(listener, tx, stats, server_state).await;
        });
        (addr, state, temp_dir, handle)
    }

    async fn send_raw_http(addr: std::net::SocketAddr, req: &str) -> String {
        let mut stream = TcpStream::connect(addr).await.unwrap();
        stream.write_all(req.as_bytes()).await.unwrap();
        stream.flush().await.unwrap();
        let mut resp = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(3), stream.read_to_end(&mut resp)).await;
        String::from_utf8_lossy(&resp).to_string()
    }

    fn run_async<F: std::future::Future>(fut: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(fut)
    }

    #[test]
    fn mutating_routes_reject_unauthenticated_and_forged_origin_and_query_token() {
        run_async(async {
            let (addr, state, temp_dir, handle) =
                spawn_test_server(16, Duration::from_secs(5)).await;
            let expected_ext = expected_extension_origin();

            // GET /api/auth/token must be removed (404)
            let res = send_raw_http(
                addr,
                &format!(
                    "GET /api/auth/token HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
                ),
            )
            .await;
            assert!(res.starts_with("HTTP/1.1 404 "), "got: {res}");

            // Forged chrome-extension:// Origin (arbitrary ID) must be rejected with 403 and never reflected
            let res = send_raw_http(
            addr,
            &format!(
                "OPTIONS /api/status HTTP/1.1\r\nHost: {addr}\r\nOrigin: chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\r\nConnection: close\r\n\r\n"
            ),
        )
        .await;
            assert!(res.starts_with("HTTP/1.1 403 "), "got: {res}");
            assert!(!res.contains("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"));

            // Exact companion extension Origin must NOT bypass token auth on mutating routes
            for (method, path) in [
                ("POST", "/api/wallpaper"),
                ("POST", "/api/action"),
                ("POST", "/api/import-local"),
                ("POST", "/api/icon-pack"),
                ("POST", "/api/icon-pack/import-local"),
                ("GET", "/api/icon-packs"),
                ("POST", "/api/widget-pack"),
                ("POST", "/api/widget-pack/import-local"),
                ("POST", "/api/widget-pack/delete"),
                ("GET", "/api/widget-packs"),
                ("POST", "/extension/register"),
            ] {
                let req = format!(
                "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nOrigin: {expected_ext}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
            );
                let res = send_raw_http(addr, &req).await;
                assert!(
                    res.starts_with("HTTP/1.1 401 "),
                    "expected 401 for {method} {path} with forged/origin-only auth, got: {res}"
                );
            }

            // Query parameter ?token=... must NOT authenticate
            let req = format!(
            "POST /api/action?token={} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}",
            state.api_token
        );
            let res = send_raw_http(addr, &req).await;
            assert!(res.starts_with("HTTP/1.1 401 "), "got: {res}");

            // Valid X-RustWallpaper-Token header passes auth (reaches JSON/action validation -> 400 Bad Request on `{}`)
            let req = format!(
            "POST /api/action HTTP/1.1\r\nHost: {addr}\r\nX-RustWallpaper-Token: {}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}",
            state.api_token
        );
            let res = send_raw_http(addr, &req).await;
            assert!(res.starts_with("HTTP/1.1 400 "), "got: {res}");

            // Valid Authorization: Bearer header passes auth
            let req = format!(
            "POST /api/action HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}",
            state.api_token
        );
            let res = send_raw_http(addr, &req).await;
            assert!(res.starts_with("HTTP/1.1 400 "), "got: {res}");

            handle.abort();
            let _ = std::fs::remove_dir_all(&temp_dir);
        });
    }

    #[test]
    fn pairing_code_bootstrap_valid_invalid_single_use_and_expired() {
        run_async(async {
            let (addr, state, temp_dir, handle) =
                spawn_test_server(16, Duration::from_secs(5)).await;

            // Invalid code -> 401
            let body = r#"{"code":"WRONG-CODE-0000"}"#;
            let res = send_raw_http(
            addr,
            &format!(
                "POST /api/auth/pair HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            ),
        )
        .await;
            assert!(res.starts_with("HTTP/1.1 401 "), "got: {res}");

            // Valid code -> 200 with bearer token, then single-use -> second attempt 401
            let info = create_pairing_code_in_dir(&temp_dir, 60).unwrap();
            let body = format!(r#"{{"code":"{}"}}"#, info.code);
            let req = format!(
            "POST /api/auth/pair HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
            let res1 = send_raw_http(addr, &req).await;
            assert!(res1.starts_with("HTTP/1.1 200 "), "got: {res1}");
            assert!(res1.contains(&state.api_token), "missing token in {res1}");

            let res2 = send_raw_http(addr, &req).await;
            assert!(
                res2.starts_with("HTTP/1.1 401 "),
                "expected single-use rejection, got: {res2}"
            );

            // Expired code -> 401
            let expired_info = PairingCodeInfo {
                code: "EXPI-RED0-0001".to_string(),
                expires_at_unix: unix_now_secs().saturating_sub(10),
            };
            std::fs::write(
                pairing_code_path(&temp_dir),
                serde_json::to_string(&expired_info).unwrap(),
            )
            .unwrap();
            let body = r#"{"code":"EXPI-RED0-0001"}"#;
            let res3 = send_raw_http(
            addr,
            &format!(
                "POST /api/auth/pair HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            ),
        )
        .await;
            assert!(res3.starts_with("HTTP/1.1 401 "), "got: {res3}");

            handle.abort();
            let _ = std::fs::remove_dir_all(&temp_dir);
        });
    }

    #[test]
    fn connection_cap_and_slow_header_absolute_deadline() {
        run_async(async {
            // Cap = 2, header_timeout = 250ms
            let (addr, _state, temp_dir, handle) =
                spawn_test_server(2, Duration::from_millis(250)).await;

            // Hold 2 connections open without finishing headers
            let mut s1 = TcpStream::connect(addr).await.unwrap();
            s1.write_all(b"GET /api/status HTTP/1.1\r\n").await.unwrap();
            let mut s2 = TcpStream::connect(addr).await.unwrap();
            s2.write_all(b"GET /api/status HTTP/1.1\r\n").await.unwrap();

            // Yield briefly so server accepts both and acquires permits
            tokio::time::sleep(Duration::from_millis(30)).await;

            // 3rd connection should hit cap -> 503 or immediate close
            let res3 = send_raw_http(
                addr,
                &format!("GET /api/status HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"),
            )
            .await;
            assert!(
                res3.starts_with("HTTP/1.1 503 ") || res3.is_empty(),
                "expected 503 or clean drop when saturated, got: {res3}"
            );

            // Now test slowloris absolute deadline: trickle bytes every 80ms (> 250ms total)
            tokio::time::sleep(Duration::from_millis(300)).await;
            let mut slow = TcpStream::connect(addr).await.unwrap();
            let start = tokio::time::Instant::now();
            slow.write_all(b"GET /api/status HTTP/1.1\r\n")
                .await
                .unwrap();
            let mut got_timeout = false;
            for _ in 0..8 {
                tokio::time::sleep(Duration::from_millis(80)).await;
                if slow.write_all(b"X-Slow: 1\r\n").await.is_err() {
                    got_timeout = true;
                    break;
                }
                let mut buf = [0u8; 256];
                if let Ok(Ok(n)) =
                    tokio::time::timeout(Duration::from_millis(20), slow.read(&mut buf)).await
                {
                    if n == 0 || String::from_utf8_lossy(&buf[..n]).contains("408 Request Timeout")
                    {
                        got_timeout = true;
                        break;
                    }
                }
            }
            assert!(
                got_timeout && start.elapsed() < Duration::from_secs(2),
                "slowloris connection was not terminated by absolute deadline"
            );

            drop(s1);
            drop(s2);
            handle.abort();
            let _ = std::fs::remove_dir_all(&temp_dir);
        });
    }

    #[test]
    fn web_asset_csp_disables_connect_and_same_origin() {
        assert!(WEB_ASSET_CSP.contains("sandbox allow-scripts"));
        assert!(!WEB_ASSET_CSP.contains("allow-same-origin"));
        assert!(WEB_ASSET_CSP.contains("connect-src 'none'"));
        assert!(WEB_ASSET_CSP.contains("form-action 'none'"));
    }

    #[test]
    fn action_request_deserializes_media_and_navigation_actions() {
        let mute: ActionRequest = serde_json::from_str(r#"{"action":"mute"}"#).unwrap();
        assert_eq!(mute.action, "mute");
        assert_eq!(mute.monitor, None);
        assert_eq!(mute.volume, None);

        let unmute: ActionRequest =
            serde_json::from_str(r#"{"action":"unmute","monitor":"DISPLAY1"}"#).unwrap();
        assert_eq!(unmute.action, "unmute");
        assert_eq!(unmute.monitor.as_deref(), Some("DISPLAY1"));

        let vol: ActionRequest =
            serde_json::from_str(r#"{"action":"volume","volume":75}"#).unwrap();
        assert_eq!(vol.action, "volume");
        assert_eq!(vol.volume, Some(75));

        let next: ActionRequest = serde_json::from_str(r#"{"action":"next"}"#).unwrap();
        assert_eq!(next.action, "next");
    }

    #[test]
    fn import_local_request_deserializes_zip_flags() {
        let req: ImportLocalRequest = serde_json::from_str(
            r#"{"path":"C:\\Downloads\\scene.zip","apply":true,"only_if_wallpaper_zip":true}"#,
        )
        .unwrap();
        assert_eq!(req.path, r"C:\Downloads\scene.zip");
        assert_eq!(req.apply, Some(true));
        assert_eq!(req.only_if_wallpaper_zip, Some(true));
        assert!(req.title.is_none());
    }

    #[test]
    fn sanitize_scene_rel_path_allows_nested_assets_and_blocks_traversal() {
        assert_eq!(
            sanitize_scene_rel_path("scene_porsche_1234/index.html"),
            Some(PathBuf::from("scene_porsche_1234").join("index.html"))
        );
        assert_eq!(
            sanitize_scene_rel_path("scene_porsche_1234/assets/tex_0.png?v=1"),
            Some(
                PathBuf::from("scene_porsche_1234")
                    .join("assets")
                    .join("tex_0.png")
            )
        );
        for bad in [
            "",
            "../secret.txt",
            "scene/../../secret.txt",
            "scene/.hidden",
            "scene\\assets\\tex.png",
            "scene/%2e%2e/a.png",
        ] {
            assert_eq!(sanitize_scene_rel_path(bad), None, "accepted {bad}");
        }
    }

    #[test]
    fn extract_archive_url_from_html_finds_direct_and_relative_links() {
        let html = r#"
            <html><body>
                <a href="/files/glass-icons.zip">Download</a>
            </body></html>
        "#;
        assert_eq!(
            extract_archive_url_from_html(html, "https://vsthemes.org/icons/123-glass.html"),
            Some("https://vsthemes.org/files/glass-icons.zip".to_string())
        );

        let html_7z = r#"<a data-url="https://cdn.example.com/packs/neon.7z?dl=1">Get</a>"#;
        assert_eq!(
            extract_archive_url_from_html(html_7z, "https://vsthemes.org/icons/123"),
            Some("https://cdn.example.com/packs/neon.7z?dl=1".to_string())
        );
    }

    #[test]
    fn icon_pack_requests_deserialize_correctly() {
        let local: ImportLocalIconPackRequest =
            serde_json::from_str(r#"{"path":"C:\\Downloads\\icons.rar","only_if_icon_pack":true}"#)
                .unwrap();
        assert_eq!(local.path, r"C:\Downloads\icons.rar");
        assert_eq!(local.only_if_icon_pack, Some(true));

        let remote: DownloadIconPackRequest = serde_json::from_str(
            r#"{"url":"https://vsthemes.org/icons/pack.zip","title":"Glass"}"#,
        )
        .unwrap();
        assert_eq!(
            remote.url.as_deref(),
            Some("https://vsthemes.org/icons/pack.zip")
        );
        assert_eq!(remote.title.as_deref(), Some("Glass"));
    }

    #[test]
    fn widget_pack_requests_deserialize_correctly() {
        let local: ImportLocalWidgetPackRequest = serde_json::from_str(
            r#"{"path":"C:\\Downloads\\mond.rmskin","title":"Mond","source_url":"https://visualskins.com/skin/mond"}"#,
        )
        .unwrap();
        assert_eq!(local.path, r"C:\Downloads\mond.rmskin");
        assert_eq!(local.title.as_deref(), Some("Mond"));
        assert_eq!(
            local.source_url.as_deref(),
            Some("https://visualskins.com/skin/mond")
        );

        let remote: DownloadWidgetPackRequest =
            serde_json::from_str(r#"{"url":"https://github.com/glzr-io/zebar","title":"Zebar"}"#)
                .unwrap();
        assert_eq!(remote.url, "https://github.com/glzr-io/zebar");
        assert_eq!(remote.title.as_deref(), Some("Zebar"));

        let del: DeleteWidgetPackRequest = serde_json::from_str(r#"{"id":"mond_123"}"#).unwrap();
        assert_eq!(del.id, "mond_123");
    }

    #[test]
    fn github_repo_url_normalization_and_release_asset_selection() {
        assert_eq!(
            parse_github_repo_root("https://github.com/owner/repo"),
            Some(("owner".to_string(), "repo".to_string()))
        );
        assert_eq!(
            parse_github_repo_root("https://github.com/owner/repo/"),
            Some(("owner".to_string(), "repo".to_string()))
        );
        assert_eq!(
            parse_github_repo_root("https://github.com/owner/repo.git?ref=1#readme"),
            Some(("owner".to_string(), "repo".to_string()))
        );
        assert_eq!(
            parse_github_repo_root("https://www.github.com/my-org/my_skin"),
            Some(("my-org".to_string(), "my_skin".to_string()))
        );
        for non_root in [
            "https://github.com/owner/repo/releases",
            "https://github.com/owner/repo/releases/download/v1.0/skin.rmskin",
            "https://github.com/owner/repo/archive/refs/heads/main.zip",
            "https://github.com/owner",
            "https://github.com/",
            "https://visualskins.com/skin/mond",
            "https://github.com.evil.com/owner/repo",
            "ftp://github.com/owner/repo",
            "https://github.com/../repo",
            "https://github.com/owner/..",
        ] {
            assert_eq!(parse_github_repo_root(non_root), None, "matched {non_root}");
        }

        assert_eq!(
            github_latest_release_api_url("owner", "repo"),
            "https://api.github.com/repos/owner/repo/releases/latest"
        );
        assert_eq!(
            github_main_archive_url("owner", "repo"),
            "https://github.com/owner/repo/archive/refs/heads/main.zip"
        );

        let release_json = r#"{
            "assets": [
                { "browser_download_url": "https://example.com/notes.txt" },
                { "browser_download_url": "https://github.com/owner/repo/releases/download/v1/widget.zip" },
                { "browser_download_url": "https://github.com/owner/repo/releases/download/v1/skin.rmskin" }
            ]
        }"#;
        assert_eq!(
            pick_github_release_asset_url(release_json),
            Some("https://github.com/owner/repo/releases/download/v1/skin.rmskin".to_string())
        );

        let zip_only_json = r#"{
            "assets": [
                { "browser_download_url": "https://github.com/owner/repo/releases/download/v1/widget.zip" }
            ]
        }"#;
        assert_eq!(
            pick_github_release_asset_url(zip_only_json),
            Some("https://github.com/owner/repo/releases/download/v1/widget.zip".to_string())
        );

        let bad_scheme_json = r#"{
            "assets": [
                { "browser_download_url": "file:///C:/evil.rmskin" }
            ]
        }"#;
        assert_eq!(pick_github_release_asset_url(bad_scheme_json), None);
    }

    #[test]
    fn widget_pack_id_validation_and_auth_guard() {
        assert!(is_safe_widget_pack_id("mond_abc123"));
        assert!(is_safe_widget_pack_id("zebar-pack-1"));
        for bad in [
            "", ".", "..", "a/../b", "a/b", "a\\b", "C:evil", "a\0b", " id ",
        ] {
            assert!(!is_safe_widget_pack_id(bad), "accepted {bad:?}");
        }

        for (method, path) in [
            ("GET", "/api/widget-packs"),
            ("GET", "/api/widget-packs/"),
            ("POST", "/api/widget-pack"),
            ("POST", "/api/widget-pack/"),
            ("POST", "/api/widget-pack/import-local"),
            ("POST", "/api/widget-pack/import-local/"),
            ("POST", "/api/widget-pack/delete"),
            ("POST", "/api/widget-pack/delete/"),
        ] {
            assert!(
                requires_auth(method, path),
                "missing auth for {method} {path}"
            );
        }
    }

    fn test_state(data_dir: PathBuf) -> WebApiState {
        WebApiState {
            api_token: "test-secret-api-token-0123456789abcdef".to_string(),
            data_dir,
            pairing_state: Arc::new(Mutex::new(PairingThrottleState::default())),
            pairing_max_failures: 3,
            pairing_base_backoff: Duration::from_millis(200),
            pairing_lockout: Duration::from_secs(2),
            register_nonces: Arc::new(Mutex::new(HashMap::new())),
            register_nonce_ttl: Duration::from_secs(60),
            max_connections: 64,
            header_timeout: Duration::from_secs(2),
            body_timeout: Duration::from_secs(5),
            body_idle_timeout: Duration::from_secs(2),
        }
    }

    async fn spawn_test_server_with_state(
        state: WebApiState,
    ) -> (
        std::net::SocketAddr,
        tokio::task::JoinHandle<()>,
        std::sync::mpsc::Receiver<PendingRequest>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = std::sync::mpsc::sync_channel::<PendingRequest>(8);
        let stats = Arc::new(std::sync::RwLock::new(
            wallpaper_core::SystemStats::default(),
        ));
        let handle = tokio::spawn(async move {
            server_loop_with_listener(listener, tx, stats, state).await;
        });
        (addr, handle, rx)
    }

    #[test]
    fn extension_install_page_issues_single_use_route_scoped_nonce() {
        run_async(async {
            let temp_dir =
                std::env::temp_dir().join(format!("rw_webapi_nonce_{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&temp_dir).unwrap();
            let state = test_state(temp_dir.clone());
            let expected_token = state.api_token.clone();
            let (addr, handle, _rx) = spawn_test_server_with_state(state).await;
            let port = addr.port();

            let page_resp = send_raw_http(
                addr,
                &format!("GET /extension/install HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"),
            )
            .await;
            assert!(page_resp.starts_with("HTTP/1.1 200 OK"), "{page_resp}");
            assert!(
                !page_resp.contains(&expected_token),
                "install page must never embed the long-lived API token"
            );
            let marker = "'X-RustWallpaper-Register-Nonce': '";
            let start = page_resp
                .find(marker)
                .expect("nonce header missing in page")
                + marker.len();
            let end = start + page_resp[start..].find('\'').unwrap();
            let nonce = &page_resp[start..end];
            assert_eq!(nonce.len(), 32);

            // Unauthenticated POST /extension/register is rejected
            let unauthed = send_raw_http(
                addr,
                &format!("POST /extension/register HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
            )
            .await;
            assert!(
                unauthed.starts_with("HTTP/1.1 401 Unauthorized"),
                "{unauthed}"
            );

            // The install-page nonce must NOT authenticate other routes
            let wrong_route = send_raw_http(
                addr,
                &format!(
                    "POST /api/action HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-RustWallpaper-Register-Nonce: {nonce}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
                ),
            )
            .await;
            assert!(
                wrong_route.starts_with("HTTP/1.1 401 Unauthorized"),
                "{wrong_route}"
            );

            // Valid nonce on POST /extension/register passes auth (reaches handler, not 401)
            let first_reg = send_raw_http(
                addr,
                &format!(
                    "POST /extension/register HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-RustWallpaper-Register-Nonce: {nonce}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                ),
            )
            .await;
            assert!(
                !first_reg.starts_with("HTTP/1.1 401"),
                "valid install-page nonce was rejected: {first_reg}"
            );

            // Replay of the same nonce is rejected
            let replay = send_raw_http(
                addr,
                &format!(
                    "POST /extension/register HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-RustWallpaper-Register-Nonce: {nonce}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                ),
            )
            .await;
            assert!(replay.starts_with("HTTP/1.1 401 Unauthorized"), "{replay}");

            handle.abort();
            let _ = std::fs::remove_dir_all(&temp_dir);
        });
    }

    #[test]
    fn pairing_rate_limit_throttles_and_invalidates_after_max_failures() {
        run_async(async {
            let temp_dir =
                std::env::temp_dir().join(format!("rw_webapi_pair_{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&temp_dir).unwrap();
            let info = create_pairing_code_in_dir(&temp_dir, 300).unwrap();
            let state = test_state(temp_dir.clone());
            let (addr, handle, _rx) = spawn_test_server_with_state(state).await;
            let port = addr.port();

            let bad_body = r#"{"code":"0000-0000-0000"}"#;
            let bad_req = format!(
                "POST /api/auth/pair HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                bad_body.len(),
                bad_body
            );

            // 1st failure -> 401 Unauthorized + sets backoff
            let r1 = send_raw_http(addr, &bad_req).await;
            assert!(r1.starts_with("HTTP/1.1 401 Unauthorized"), "{r1}");

            // Immediate retry during backoff -> 429 Too Many Requests + Retry-After
            let r_throttled = send_raw_http(addr, &bad_req).await;
            assert!(
                r_throttled.starts_with("HTTP/1.1 429 Too Many Requests"),
                "{r_throttled}"
            );
            assert!(r_throttled.contains("Retry-After:"), "{r_throttled}");

            // Wait out backoff twice to hit max_failures=3 and invalidate the active pairing code
            tokio::time::sleep(Duration::from_millis(250)).await;
            let r2 = send_raw_http(addr, &bad_req).await;
            assert!(r2.starts_with("HTTP/1.1 401 Unauthorized"), "{r2}");

            tokio::time::sleep(Duration::from_millis(450)).await;
            let r3 = send_raw_http(addr, &bad_req).await;
            assert!(r3.starts_with("HTTP/1.1 401 Unauthorized"), "{r3}");
            assert!(r3.contains("\"code_invalidated\": true"), "{r3}");

            // Wait out lockout, then even the previously valid code must be rejected because it was invalidated
            tokio::time::sleep(Duration::from_millis(2100)).await;
            let good_body = format!(r#"{{"code":"{}"}}"#, info.code);
            let good_req = format!(
                "POST /api/auth/pair HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                good_body.len(),
                good_body
            );
            let r_after_invalidation = send_raw_http(addr, &good_req).await;
            assert!(
                r_after_invalidation.starts_with("HTTP/1.1 401 Unauthorized"),
                "{r_after_invalidation}"
            );

            handle.abort();
            let _ = std::fs::remove_dir_all(&temp_dir);
        });
    }

    #[test]
    fn web_api_active_path_guards_protect_downloads_and_icon_packs_from_concurrent_cleanup() {
        let temp_dir =
            std::env::temp_dir().join(format!("rw_webapi_cleanup_{}", uuid::Uuid::new_v4()));
        let downloads_dir = temp_dir.join("downloads");
        std::fs::create_dir_all(&downloads_dir).unwrap();

        let active_dl = downloads_dir.join("slow_wallpaper.mp4");
        let active_part = downloads_dir.join(".slow_wallpaper.mp4.testuuid.part");
        let active_pack = downloads_dir.join("icon_pack_123.zip");
        let stale_part = downloads_dir.join("abandoned.mp4.part");

        std::fs::write(&active_dl, b"partial-video").unwrap();
        std::fs::write(&active_part, b"part-bytes").unwrap();
        std::fs::write(&active_pack, b"pack-bytes").unwrap();
        std::fs::write(&stale_part, b"stale-bytes").unwrap();

        // Hold guards just as handle_wallpaper and handle_download_icon_pack do.
        let _g1 = ActivePathGuard::global(&active_dl);
        let _g2 = ActivePathGuard::global(&active_pack);

        let db_path = temp_dir.join("library.db");
        let lib = wallpaper_core::WallpaperLibrary::open(&db_path).unwrap();

        // Simulate zero-grace cleanup running concurrently during slow transfer/import.
        let report = wallpaper_core::storage_cleanup::inspect_and_clean_storage_with_grace(
            &lib,
            &temp_dir,
            &[],
            false,
            Duration::ZERO,
        );

        assert!(
            active_dl.exists(),
            "guarded download destination was deleted"
        );
        assert!(active_part.exists(), "guarded .part sibling was deleted");
        assert!(
            active_pack.exists(),
            "guarded icon pack archive was deleted"
        );
        assert!(
            !stale_part.exists(),
            "unguarded stale .part file should be cleaned"
        );
        assert_eq!(report.files_removed, 1);

        drop(lib);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }
}
