//! 本体（作業履歴アプリ）との通信と、端末の承認（仕様書 §9.1、docs/handrail-terminal-api.md）。
//!
//! - 承認はループバック + PKCE。ブラウザで本体の承認画面を開き、`127.0.0.1` で戻りを受ける
//! - アクセストークン（1 時間）はメモリだけに持つ。リフレッシュトークンは OS の資格情報ストアに置く
//! - トークンは承認を受けたオリジンにだけ送る。リダイレクトは追わない

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::RngCore;
use reqwest::blocking::Client;
use reqwest::{Method, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_opener::OpenerExt;

use crate::state::AppState;

const KEYRING_SERVICE: &str = "Handrail-Terminal";
const LOGIN_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ApiError {
    /// 本体の URL が未設定
    NotConfigured,
    /// 承認されていない（トークンがない・失効した）
    NotLoggedIn { reason: Option<String> },
    /// 通信できない
    Network { message: String },
    /// 本体がエラーを返した
    Http {
        status: u16,
        code: Option<String>,
        message: String,
    },
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApiError::NotConfigured => write!(f, "本体の URL が設定されていません"),
            ApiError::NotLoggedIn { .. } => write!(f, "この端末は本体に承認されていません"),
            ApiError::Network { message } => write!(f, "本体に接続できません: {message}"),
            ApiError::Http { message, .. } => write!(f, "{message}"),
        }
    }
}

/// 本体 URL を検査してオリジン（`https://host[:port]`）にする。
/// https のみ。開発用に http の localhost / 127.0.0.1 だけ許す
pub fn normalize_origin(url: &str) -> Result<String, String> {
    let u = Url::parse(url.trim()).map_err(|_| format!("URL の形式が正しくありません: {url}"))?;
    let host = u.host_str().ok_or("URL にホストがありません")?;
    let local = matches!(host, "localhost" | "127.0.0.1" | "[::1]");
    match u.scheme() {
        "https" => {}
        "http" if local => {}
        _ => return Err("本体の URL は https:// で始まる必要があります".into()),
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err("URL に利用者名やパスワードを含めないでください".into());
    }
    Ok(u.origin().ascii_serialization())
}

fn client() -> &'static Client {
    static C: OnceLock<Client> = OnceLock::new();
    C.get_or_init(|| {
        Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(60))
            .user_agent(concat!("Handrail-Terminal/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("HTTP クライアント")
    })
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Stored {
    refresh_token: String,
    refresh_token_expires_at: String,
    user: Value,
    device: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TokenResponse {
    access_token: String,
    access_token_expires_at: String,
    refresh_token: String,
    refresh_token_expires_at: String,
    device: Value,
    user: Value,
}

struct Access {
    token: String,
    expires: Instant,
}

#[derive(Default)]
struct Inner {
    access: Option<Access>,
}

pub struct Api {
    inner: Mutex<Inner>,
    /// リフレッシュを同時に 2 回しない（使い捨てのトークンを無駄にし、再利用とみなされるのを防ぐ）
    refresh_lock: Mutex<()>,
    cancel_login: AtomicBool,
    origin: Mutex<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatus {
    configured: bool,
    origin: String,
    logged_in: bool,
    user: Option<Value>,
    device: Option<Value>,
    refresh_token_expires_at: Option<String>,
}

pub enum Body {
    None,
    Json(Value),
    Gzip(Vec<u8>),
}

fn random_b64(n: usize) -> String {
    let mut buf = vec![0u8; n];
    rand::thread_rng().fill_bytes(&mut buf);
    URL_SAFE_NO_PAD.encode(buf)
}

pub fn pkce_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

fn os_name() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

fn until(rfc3339: &str) -> Duration {
    chrono::DateTime::parse_from_rfc3339(rfc3339)
        .ok()
        .and_then(|t| {
            (t.with_timezone(&chrono::Utc) - chrono::Utc::now())
                .to_std()
                .ok()
        })
        .unwrap_or(Duration::ZERO)
}

fn error_from_response(status: u16, body: &str) -> ApiError {
    match serde_json::from_str::<Value>(body) {
        Ok(v) => ApiError::Http {
            status,
            code: v.get("code").and_then(Value::as_str).map(str::to_string),
            message: v.get("error").and_then(Value::as_str).unwrap_or("本体がエラーを返しました").to_string(),
        },
        // 入口の IP 制限は JSON でなく `Forbidden` を返す
        Err(_) if status == 403 => ApiError::Http {
            status,
            code: Some("ip_forbidden".into()),
            message: "この場所からは本体に接続できません（社内ネットワークまたは VPN に接続してください）".into(),
        },
        Err(_) => ApiError::Http { status, code: None, message: format!("本体がエラーを返しました（HTTP {status}）") },
    }
}

impl Api {
    pub fn new(origin: &str) -> Self {
        Self {
            inner: Mutex::new(Inner::default()),
            refresh_lock: Mutex::new(()),
            cancel_login: AtomicBool::new(false),
            origin: Mutex::new(origin.to_string()),
        }
    }

    pub fn origin(&self) -> String {
        self.origin.lock().unwrap().clone()
    }

    fn entry(origin: &str) -> Option<keyring::Entry> {
        keyring::Entry::new(KEYRING_SERVICE, origin).ok()
    }

    fn load_stored(origin: &str) -> Option<Stored> {
        let s = Self::entry(origin)?.get_password().ok()?;
        serde_json::from_str(&s).ok()
    }

    fn save_stored(origin: &str, s: &Stored) -> Result<(), ApiError> {
        let e = Self::entry(origin).ok_or(ApiError::Network {
            message: "資格情報ストアを開けません".into(),
        })?;
        e.set_password(&serde_json::to_string(s).unwrap())
            .map_err(|e| ApiError::Network {
                message: format!("資格情報ストアに保存できません: {e}"),
            })
    }

    fn clear_stored(origin: &str) {
        if let Some(e) = Self::entry(origin) {
            let _ = e.delete_credential();
        }
    }

    /// 本体 URL を変えた。前の本体のトークンは消す
    pub fn switch_origin(&self, old: &str, new: &str) {
        if !old.is_empty() {
            Self::clear_stored(old);
        }
        self.inner.lock().unwrap().access = None;
        *self.origin.lock().unwrap() = new.to_string();
    }

    pub fn status(&self) -> AuthStatus {
        let origin = self.origin();
        let stored = if origin.is_empty() {
            None
        } else {
            Self::load_stored(&origin)
        };
        let logged_in = stored
            .as_ref()
            .map(|s| until(&s.refresh_token_expires_at) > Duration::ZERO)
            .unwrap_or(false);
        AuthStatus {
            configured: !origin.is_empty(),
            origin,
            logged_in,
            user: stored.as_ref().map(|s| s.user.clone()),
            device: stored.as_ref().map(|s| s.device.clone()),
            refresh_token_expires_at: stored.map(|s| s.refresh_token_expires_at),
        }
    }

    pub fn logout(&self) {
        let origin = self.origin();
        Self::clear_stored(&origin);
        self.inner.lock().unwrap().access = None;
    }

    fn token_request(origin: &str, body: Value) -> Result<TokenResponse, ApiError> {
        let resp = client()
            .post(format!("{origin}/api/devices/token"))
            .json(&body)
            .send()
            .map_err(|e| ApiError::Network {
                message: e.to_string(),
            })?;
        let status = resp.status().as_u16();
        let text = resp.text().unwrap_or_default();
        if !(200..300).contains(&status) {
            return Err(error_from_response(status, &text));
        }
        serde_json::from_str(&text).map_err(|e| ApiError::Network {
            message: format!("本体の応答を読めません: {e}"),
        })
    }

    fn apply_tokens(&self, origin: &str, t: TokenResponse) -> Result<(), ApiError> {
        Self::save_stored(
            origin,
            &Stored {
                refresh_token: t.refresh_token,
                refresh_token_expires_at: t.refresh_token_expires_at,
                user: t.user,
                device: t.device,
            },
        )?;
        self.inner.lock().unwrap().access = Some(Access {
            token: t.access_token,
            // 期限の 1 分前には更新する
            expires: Instant::now()
                + until(&t.access_token_expires_at).saturating_sub(Duration::from_secs(60)),
        });
        Ok(())
    }

    /// 有効なアクセストークン。なければリフレッシュする
    fn access_token(&self, origin: &str) -> Result<String, ApiError> {
        if let Some(a) = self.inner.lock().unwrap().access.as_ref() {
            if a.expires > Instant::now() {
                return Ok(a.token.clone());
            }
        }
        let _guard = self.refresh_lock.lock().unwrap();
        // 待っている間にほかのスレッドが更新したかもしれない
        if let Some(a) = self.inner.lock().unwrap().access.as_ref() {
            if a.expires > Instant::now() {
                return Ok(a.token.clone());
            }
        }
        let stored = Self::load_stored(origin).ok_or(ApiError::NotLoggedIn { reason: None })?;
        match Self::token_request(
            origin,
            json!({ "grantType": "refresh_token", "refreshToken": stored.refresh_token }),
        ) {
            Ok(t) => {
                let token = t.access_token.clone();
                self.apply_tokens(origin, t)?;
                Ok(token)
            }
            Err(ApiError::Http { status, code, .. }) if status == 400 || status == 401 => {
                // 失効・期限切れ・再利用の検知。保存したトークンは使えないので消す
                Self::clear_stored(origin);
                Err(ApiError::NotLoggedIn { reason: code })
            }
            Err(e) => Err(e),
        }
    }

    /// `/api/exec/*` を呼ぶ。401 ならリフレッシュして 1 回だけやり直す
    pub fn call(&self, method: Method, path: &str, body: &Body) -> Result<Value, ApiError> {
        let origin = self.origin();
        if origin.is_empty() {
            return Err(ApiError::NotConfigured);
        }
        for attempt in 0..2 {
            let token = self.access_token(&origin)?;
            let mut req = client()
                .request(method.clone(), format!("{origin}{path}"))
                .bearer_auth(&token);
            req = match body {
                Body::None => req,
                Body::Json(v) => req.json(v),
                Body::Gzip(b) => req
                    .header("Content-Type", "application/gzip")
                    .body(b.clone()),
            };
            let resp = req.send().map_err(|e| ApiError::Network {
                message: e.to_string(),
            })?;
            let status = resp.status().as_u16();
            let text = resp.text().unwrap_or_default();
            if status == 401 && attempt == 0 {
                self.inner.lock().unwrap().access = None;
                continue;
            }
            if status == 401 {
                return Err(ApiError::NotLoggedIn {
                    reason: Some("unauthorized".into()),
                });
            }
            if !(200..300).contains(&status) {
                return Err(error_from_response(status, &text));
            }
            if text.trim().is_empty() {
                return Ok(Value::Null);
            }
            return serde_json::from_str(&text).map_err(|e| ApiError::Network {
                message: format!("本体の応答を読めません: {e}"),
            });
        }
        unreachable!()
    }

    /// 認証の要らない GET（client-version）
    pub fn get_public(&self, path: &str) -> Result<Value, ApiError> {
        let origin = self.origin();
        if origin.is_empty() {
            return Err(ApiError::NotConfigured);
        }
        let resp = client()
            .get(format!("{origin}{path}"))
            .send()
            .map_err(|e| ApiError::Network {
                message: e.to_string(),
            })?;
        let status = resp.status().as_u16();
        let text = resp.text().unwrap_or_default();
        if !(200..300).contains(&status) {
            return Err(error_from_response(status, &text));
        }
        serde_json::from_str(&text).map_err(|e| ApiError::Network {
            message: e.to_string(),
        })
    }

    /// ブラウザで承認してもらい、トークンを受け取る
    pub fn login(&self, app: &AppHandle) -> Result<AuthStatus, ApiError> {
        let origin = self.origin();
        if origin.is_empty() {
            return Err(ApiError::NotConfigured);
        }
        self.cancel_login.store(false, Ordering::SeqCst);
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| ApiError::Network {
            message: format!("待ち受けを開けません: {e}"),
        })?;
        listener
            .set_nonblocking(true)
            .map_err(|e| ApiError::Network {
                message: e.to_string(),
            })?;
        let port = listener
            .local_addr()
            .map_err(|e| ApiError::Network {
                message: e.to_string(),
            })?
            .port();

        let verifier = random_b64(32);
        let state = random_b64(16);
        let device_name: String = gethostname::gethostname()
            .to_string_lossy()
            .chars()
            .take(100)
            .collect();
        let url = Url::parse_with_params(
            &format!("{origin}/devices/approve"),
            &[
                ("code_challenge", pkce_challenge(&verifier)),
                ("code_challenge_method", "S256".to_string()),
                ("state", state.clone()),
                ("redirect_port", port.to_string()),
                (
                    "device_name",
                    if device_name.is_empty() {
                        "PC".into()
                    } else {
                        device_name
                    },
                ),
                ("os", os_name().to_string()),
                ("app_version", app.package_info().version.to_string()),
            ],
        )
        .map_err(|e| ApiError::Network {
            message: e.to_string(),
        })?;
        app.opener()
            .open_url(url.as_str(), None::<&str>)
            .map_err(|e| ApiError::Network {
                message: format!("ブラウザを開けません: {e}"),
            })?;

        let deadline = Instant::now() + LOGIN_TIMEOUT;
        let code = loop {
            if self.cancel_login.load(Ordering::SeqCst) {
                return Err(ApiError::NotLoggedIn {
                    reason: Some("cancelled".into()),
                });
            }
            if Instant::now() > deadline {
                return Err(ApiError::NotLoggedIn {
                    reason: Some("timeout".into()),
                });
            }
            match listener.accept() {
                Ok((stream, _)) => {
                    if let Some(c) = handle_callback(stream, &state) {
                        break c;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(200))
                }
                Err(e) => {
                    return Err(ApiError::Network {
                        message: e.to_string(),
                    })
                }
            }
        };
        drop(listener);
        let t = Self::token_request(
            &origin,
            json!({ "grantType": "authorization_code", "code": code, "codeVerifier": verifier }),
        )?;
        self.apply_tokens(&origin, t)?;
        Ok(self.status())
    }

    pub fn cancel_login(&self) {
        self.cancel_login.store(true, Ordering::SeqCst);
    }
}

/// `GET /callback?code=…&state=…` を受けたらコードを返す。それ以外の要求には 404 を返して待ち続ける
fn handle_callback(mut stream: TcpStream, expected_state: &str) -> Option<String> {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf = Vec::new();
    let mut chunk = [0u8; 2048];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < 16 * 1024 {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    let req = String::from_utf8_lossy(&buf);
    let target = req.lines().next().and_then(|l| {
        let mut p = l.split_whitespace();
        (p.next() == Some("GET")).then(|| p.next()).flatten()
    });
    let parsed = target
        .and_then(|t| Url::parse(&format!("http://127.0.0.1{t}")).ok())
        .filter(|u| u.path() == "/callback");
    let Some(u) = parsed else {
        let _ = stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return None;
    };
    let q = |k: &str| {
        u.query_pairs()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.into_owned())
    };
    let ok = q("state").as_deref() == Some(expected_state) && q("code").is_some();
    let body = if ok {
        "<!doctype html><meta charset=utf-8><title>Handrail-Terminal</title><body style=\"font-family:sans-serif;padding:2em\"><h2>承認しました</h2><p>Handrail-Terminal に戻ってください。このタブは閉じてかまいません。</p>"
    } else {
        "<!doctype html><meta charset=utf-8><title>Handrail-Terminal</title><body style=\"font-family:sans-serif;padding:2em\"><h2>承認できませんでした</h2><p>Handrail-Terminal からもう一度やり直してください。</p>"
    };
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    if ok {
        q("code")
    } else {
        None
    }
}

// ---------------- コマンド ----------------

fn api(state: &State<'_, AppState>) -> Arc<Api> {
    state.api.clone()
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::Network {
            message: e.to_string(),
        })?
}

#[tauri::command]
pub async fn auth_status(state: State<'_, AppState>) -> Result<AuthStatus, ApiError> {
    let a = api(&state);
    blocking(move || Ok(a.status())).await
}

#[tauri::command]
pub async fn auth_login(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AuthStatus, ApiError> {
    let a = api(&state);
    let q = state.queue.clone();
    let app2 = app.clone();
    let r = blocking(move || a.login(&app2)).await;
    if r.is_ok() {
        q.notify();
        let _ = app.emit("auth-changed", ());
    }
    r
}

#[tauri::command]
pub fn auth_cancel(state: State<'_, AppState>) {
    state.api.cancel_login();
}

#[tauri::command]
pub async fn auth_logout(app: AppHandle, state: State<'_, AppState>) -> Result<(), ApiError> {
    let a = api(&state);
    blocking(move || {
        a.logout();
        Ok(())
    })
    .await?;
    let _ = app.emit("auth-changed", ());
    Ok(())
}

#[tauri::command]
pub async fn exec_client_version(state: State<'_, AppState>) -> Result<Value, ApiError> {
    let a = api(&state);
    blocking(move || a.get_public("/api/exec/client-version")).await
}

#[tauri::command]
pub async fn exec_list_procedures(
    state: State<'_, AppState>,
    q: Option<String>,
) -> Result<Value, ApiError> {
    let a = api(&state);
    blocking(move || {
        let mut path = "/api/exec/procedures".to_string();
        if let Some(q) = q.filter(|s| !s.trim().is_empty()) {
            let u = Url::parse_with_params("http://x/", &[("q", q.trim())]).unwrap();
            path.push('?');
            path.push_str(u.query().unwrap_or_default());
        }
        a.call(Method::GET, &path, &Body::None)
    })
    .await
}

fn safe_id(id: &str) -> Result<&str, ApiError> {
    if !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        Ok(id)
    } else {
        Err(ApiError::Http {
            status: 400,
            code: Some("bad_id".into()),
            message: "ID の形式が正しくありません".into(),
        })
    }
}

#[tauri::command]
pub async fn exec_get_procedure(state: State<'_, AppState>, id: String) -> Result<Value, ApiError> {
    let a = api(&state);
    blocking(move || {
        let id = safe_id(&id)?;
        a.call(
            Method::GET,
            &format!("/api/exec/procedures/{id}"),
            &Body::None,
        )
    })
    .await
}

pub(crate) fn check_id(id: &str) -> Result<&str, ApiError> {
    safe_id(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_validation() {
        assert_eq!(
            normalize_origin("https://handrail.example.com/foo?x=1").unwrap(),
            "https://handrail.example.com"
        );
        assert_eq!(
            normalize_origin("https://h.example.com:8443/").unwrap(),
            "https://h.example.com:8443"
        );
        assert_eq!(
            normalize_origin("http://localhost:5173").unwrap(),
            "http://localhost:5173"
        );
        assert_eq!(
            normalize_origin("http://127.0.0.1:8787").unwrap(),
            "http://127.0.0.1:8787"
        );
        assert!(normalize_origin("http://handrail.example.com").is_err());
        assert!(normalize_origin("ftp://x").is_err());
        assert!(normalize_origin("https://user:pw@h.example.com").is_err());
        assert!(normalize_origin("not a url").is_err());
    }

    #[test]
    fn pkce_matches_rfc7636_example() {
        // RFC 7636 Appendix B
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn random_values_are_urlsafe_and_unique() {
        let a = random_b64(32);
        let b = random_b64(32);
        assert_ne!(a, b);
        assert_eq!(a.len(), 43);
        assert!(a
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
    }

    #[test]
    fn error_parsing() {
        match error_from_response(
            409,
            r#"{"error":"作業中ではありません","code":"invalid_state"}"#,
        ) {
            ApiError::Http {
                status,
                code,
                message,
            } => {
                assert_eq!(status, 409);
                assert_eq!(code.as_deref(), Some("invalid_state"));
                assert_eq!(message, "作業中ではありません");
            }
            e => panic!("{e:?}"),
        }
        match error_from_response(403, "Forbidden") {
            ApiError::Http { code, .. } => assert_eq!(code.as_deref(), Some("ip_forbidden")),
            e => panic!("{e:?}"),
        }
    }

    #[test]
    fn callback_accepts_only_matching_state() {
        fn run(path: &str, state: &str) -> (Option<String>, String) {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = l.local_addr().unwrap();
            let p = path.to_string();
            let t = std::thread::spawn(move || {
                let mut s = TcpStream::connect(addr).unwrap();
                s.write_all(format!("GET {p} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes())
                    .unwrap();
                let mut out = String::new();
                s.read_to_string(&mut out).ok();
                out
            });
            let (stream, _) = l.accept().unwrap();
            let r = handle_callback(stream, state);
            (r, t.join().unwrap())
        }
        let (code, resp) = run("/callback?code=abc&state=s1", "s1");
        assert_eq!(code.as_deref(), Some("abc"));
        assert!(resp.contains("承認しました"));
        let (code, resp) = run("/callback?code=abc&state=evil", "s1");
        assert!(code.is_none());
        assert!(resp.contains("承認できませんでした"));
        let (code, resp) = run("/favicon.ico", "s1");
        assert!(code.is_none());
        assert!(resp.starts_with("HTTP/1.1 404"));
    }

    #[test]
    fn id_validation() {
        assert!(safe_id("abc-123_X").is_ok());
        assert!(safe_id("../etc").is_err());
        assert!(safe_id("a/b").is_err());
        assert!(safe_id("").is_err());
    }
}
