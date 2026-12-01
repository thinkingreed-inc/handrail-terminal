//! 疑似端末。シェル・WSL・ssh を起動し、出力を画面へ中継しながら、
//! 常にローカルログ（asciicast）に書き、コマンドの区切りを検出する。

use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use handrail_core::asciicast::{self, Header};
use handrail_core::segment::{Segment, Segmenter};
use handrail_core::ssh_config::is_safe_destination;
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::integration;
use crate::shells::{self, Integration};
use crate::state::AppState;

#[derive(Serialize, Clone)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PtyEvent {
    Data {
        data: String,
    },
    Exit {
        code: Option<u32>,
    },
    Segment {
        segment: Segment,
    },
    /// シェル統合が働き始めた
    Integration,
}

struct Core {
    log: Option<asciicast::Writer<BufWriter<File>>>,
    start: Instant,
    seg: Segmenter,
    /// シェルがブラケットペーストを有効にしているか
    bracketed: bool,
    /// ブラケットペーストの切り替えを、チャンクの境目をまたいで見つけるための末尾
    tail: String,
    integration_notified: bool,
    exited: bool,
}

impl Core {
    fn t(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }
    fn write_log(
        &mut self,
        f: impl FnOnce(&mut asciicast::Writer<BufWriter<File>>, f64) -> std::io::Result<()>,
    ) {
        let t = self.t();
        if let Some(w) = self.log.as_mut() {
            if f(w, t).and_then(|_| w.flush()).is_err() {
                // 書けなくなったら（ディスクがいっぱいなど）それ以上は書かない
                self.log = None;
            }
        }
    }
}

pub struct PtySession {
    writer: Mutex<Box<dyn Write + Send>>,
    master: Mutex<Box<dyn MasterPty + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    core: Arc<Mutex<Core>>,
    channel: Channel<PtyEvent>,
    pub log_id: String,
}

#[derive(Deserialize, Clone)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Target {
    /// ローカルのシェル（WSL を含む）
    Shell { shell_id: Option<String> },
    /// ssh。source は `windows` / `local` / `wsl:<ディストリ>`
    Ssh { source: String, host: String },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpawnRequest {
    pub target: Target,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpawnResult {
    id: u32,
    log_id: String,
    title: String,
    kind: String,
    target: String,
    integration: bool,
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

#[cfg(windows)]
fn ssh_program() -> std::path::PathBuf {
    which::which("ssh").unwrap_or_else(|_| {
        std::path::PathBuf::from(
            std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()),
        )
        .join(r"System32\OpenSSH\ssh.exe")
    })
}

#[cfg(not(windows))]
fn ssh_program() -> std::path::PathBuf {
    which::which("ssh").unwrap_or_else(|_| "/usr/bin/ssh".into())
}

/// 起動するコマンドと、（表示名, 種類, 接続先, シェル統合を入れたか）
fn build_command(
    target: &Target,
    use_integration: bool,
) -> Result<(CommandBuilder, String, String, String, bool), String> {
    match target {
        Target::Shell { shell_id } => {
            let sh = shells::find(shell_id.as_deref()).ok_or("使えるシェルが見つかりません")?;
            let kind = if sh.distro.is_some() {
                "wsl".to_string()
            } else {
                sh.id.clone()
            };
            let target = sh.distro.clone().unwrap_or_else(|| sh.id.clone());
            let integ = if use_integration {
                sh.integration
            } else {
                Integration::None
            };
            let mut c;
            match integ {
                Integration::PowerShell => {
                    c = CommandBuilder::new(&sh.program);
                    c.args([
                        "-NoLogo",
                        "-NoExit",
                        "-EncodedCommand",
                        &integration::powershell_encoded(),
                    ]);
                }
                Integration::Posix => {
                    c = CommandBuilder::new("/bin/sh");
                    c.args(["-c", "eval \"$HRT_SETUP\""]);
                    c.env("HRT_SETUP", integration::setup_script());
                    c.env("HRT_SHELL", sh.program.to_string_lossy().as_ref());
                }
                Integration::Wsl => {
                    let distro = sh.distro.as_deref().unwrap_or_default();
                    c = CommandBuilder::new(&sh.program);
                    c.args([
                        "-d",
                        distro,
                        "--cd",
                        "~",
                        "-e",
                        "sh",
                        "-c",
                        "eval \"$HRT_SETUP\"",
                    ]);
                    c.env("HRT_SETUP", integration::setup_script());
                    let prev = std::env::var("WSLENV").unwrap_or_default();
                    c.env(
                        "WSLENV",
                        if prev.is_empty() {
                            "HRT_SETUP".to_string()
                        } else {
                            format!("{prev}:HRT_SETUP")
                        },
                    );
                }
                Integration::None => {
                    c = CommandBuilder::new(&sh.program);
                    c.args(&sh.args);
                }
            }
            Ok((c, sh.name.clone(), kind, target, integ != Integration::None))
        }
        Target::Ssh { source, host } => {
            if !is_safe_destination(host) {
                return Err(format!("接続先の形式が正しくありません: {host}"));
            }
            let (c, label) = if let Some(distro) = source.strip_prefix("wsl:") {
                #[cfg(windows)]
                {
                    let mut c = CommandBuilder::new(shells::wsl_exe());
                    c.args(["-d", distro, "--cd", "~", "-e", "ssh", host.as_str()]);
                    (c, format!("{host} (WSL: {distro})"))
                }
                #[cfg(not(windows))]
                {
                    let _ = distro;
                    return Err("WSL は Windows でのみ使えます".into());
                }
            } else {
                let mut c = CommandBuilder::new(ssh_program());
                c.arg(host.as_str());
                (c, host.clone())
            };
            Ok((c, label, "ssh".into(), host.clone(), false))
        }
    }
}

#[tauri::command]
pub fn pty_spawn(
    app: AppHandle,
    state: State<'_, AppState>,
    req: SpawnRequest,
    on_event: Channel<PtyEvent>,
) -> Result<SpawnResult, String> {
    let settings = state.settings.get();
    let (mut cmd, title, kind, target, integ) =
        build_command(&req.target, settings.integration_local)?;
    if let Some(home) = dirs::home_dir() {
        cmd.cwd(home);
    }
    cmd.env("COLORTERM", "truecolor");
    cmd.env("TERM_PROGRAM", "Handrail-Terminal");
    #[cfg(not(windows))]
    {
        cmd.env("TERM", "xterm-256color");
        let lang = std::env::var("LANG").unwrap_or_default().to_uppercase();
        if !lang.contains("UTF-8") && !lang.contains("UTF8") {
            cmd.env("LANG", "ja_JP.UTF-8");
        }
    }

    let (log_id, part) = state.logs.create(&kind, &target)?;
    let header = Header {
        width: req.cols.max(10),
        height: req.rows.max(2),
        timestamp: chrono::Utc::now().timestamp(),
        shell: title.clone(),
        extra: json!({
            "sessionId": log_id,
            "os": os_name(),
            "kind": kind,
            "target": target,
            "appVersion": app.package_info().version.to_string(),
        }),
    };
    let file = File::create(&part).map_err(|e| format!("ログを作れません: {e}"))?;
    let log = asciicast::Writer::new(BufWriter::new(file), &header).map_err(|e| e.to_string())?;

    let pair = native_pty_system()
        .openpty(PtySize {
            rows: req.rows.max(2),
            cols: req.cols.max(10),
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| e.to_string())?;
    let mut child = match pair.slave.spawn_command(cmd) {
        Ok(c) => c,
        Err(e) => {
            let _ = state.logs.finalize(&log_id, false);
            return Err(format!("起動できません: {e}"));
        }
    };
    drop(pair.slave);
    let killer = child.clone_killer();
    let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
    let writer = pair.master.take_writer().map_err(|e| e.to_string())?;

    let core = Arc::new(Mutex::new(Core {
        log: Some(log),
        start: Instant::now(),
        seg: Segmenter::with_size(req.rows.max(2), req.cols.max(10)),
        bracketed: false,
        tail: String::new(),
        integration_notified: false,
        exited: false,
    }));
    let id = state.next_pty.fetch_add(1, Ordering::SeqCst);
    let session = Arc::new(PtySession {
        writer: Mutex::new(writer),
        master: Mutex::new(pair.master),
        killer: Mutex::new(killer),
        core: core.clone(),
        channel: on_event.clone(),
        log_id: log_id.clone(),
    });
    state.ptys.lock().unwrap().insert(id, session);

    // 出力: 画面へ送り、ログに書き、区切りを検出する。UTF-8 の途中で切れたバイトは持ち越す
    let ch = on_event.clone();
    let core_r = core.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 16 * 1024];
        let mut pending: Vec<u8> = Vec::new();
        loop {
            let n = match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            pending.extend_from_slice(&buf[..n]);
            let valid = match std::str::from_utf8(&pending) {
                Ok(_) => pending.len(),
                Err(e) if e.error_len().is_none() => e.valid_up_to(),
                Err(_) => pending.len(),
            };
            if valid == 0 {
                continue;
            }
            let bytes: Vec<u8> = pending.drain(..valid).collect();
            let text = String::from_utf8_lossy(&bytes).into_owned();
            let (segments, newly_integrated) = {
                let mut c = core_r.lock().unwrap();
                c.write_log(|w, t| w.output(t, &text));
                let scan = format!("{}{}", c.tail, text);
                let on = scan.rfind("\x1b[?2004h");
                let off = scan.rfind("\x1b[?2004l");
                match (on, off) {
                    (Some(a), Some(b)) => c.bracketed = a > b,
                    (Some(_), None) => c.bracketed = true,
                    (None, Some(_)) => c.bracketed = false,
                    _ => {}
                }
                let keep = scan
                    .char_indices()
                    .rev()
                    .nth(7)
                    .map(|(i, _)| i)
                    .unwrap_or(0);
                c.tail = scan[keep..].to_string();
                let t = c.t();
                let segs = c.seg.feed(t, &text);
                let newly = c.seg.integration_active() && !c.integration_notified;
                if newly {
                    c.integration_notified = true;
                }
                (segs, newly)
            };
            if ch.send(PtyEvent::Data { data: text }).is_err() {
                break;
            }
            if newly_integrated {
                let _ = ch.send(PtyEvent::Integration);
            }
            for s in segments {
                let _ = ch.send(PtyEvent::Segment { segment: s });
            }
        }
    });

    // フォールバックの区切り: 一定時間出力がなくプロンプトが見えたら閉じる
    let ch = on_event.clone();
    let core_i = core.clone();
    let prompt = regex::Regex::new(&settings.prompt_regex)
        .unwrap_or_else(|_| regex::Regex::new(r"[$#>%]\s*$").unwrap());
    let idle = settings.idle_seconds;
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(500));
        let seg = {
            let mut c = core_i.lock().unwrap();
            if c.exited {
                break;
            }
            let t = c.t();
            c.seg.finish_if_idle(t, idle, &prompt)
        };
        if let Some(s) = seg {
            let _ = ch.send(PtyEvent::Segment { segment: s });
        }
    });

    // 終了待ち。ログを閉じて圧縮する
    let core_e = core.clone();
    let log_id_e = log_id.clone();
    std::thread::spawn(move || {
        let code = child.wait().ok().map(|s| s.exit_code());
        let state = app.state::<AppState>();
        state.ptys.lock().unwrap().remove(&id);
        let last = {
            let mut c = core_e.lock().unwrap();
            c.exited = true;
            let t = c.t();
            let seg = c.seg.close_all(t);
            c.write_log(|w, t| w.marker(t, &json!({"type": "exit", "code": code})));
            c.log = None;
            seg
        };
        if let Some(s) = last {
            let _ = on_event.send(PtyEvent::Segment { segment: s });
        }
        let _ = on_event.send(PtyEvent::Exit { code });
        let _ = state.logs.finalize(&log_id_e, false);
        let _ = app.emit("logs-changed", &log_id_e);
    });

    Ok(SpawnResult {
        id,
        log_id,
        title,
        kind,
        target,
        integration: integ,
    })
}

fn session(state: &State<'_, AppState>, id: u32) -> Result<Arc<PtySession>, String> {
    state
        .ptys
        .lock()
        .unwrap()
        .get(&id)
        .cloned()
        .ok_or_else(|| "端末は終了しています".to_string())
}

#[tauri::command]
pub fn pty_write(state: State<'_, AppState>, id: u32, data: String) -> Result<(), String> {
    let s = session(&state, id)?;
    let mut w = s.writer.lock().unwrap();
    w.write_all(data.as_bytes()).map_err(|e| e.to_string())?;
    w.flush().map_err(|e| e.to_string())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendResult {
    /// シェル統合で区切られる（false なら手動の区間を始めた）
    integration: bool,
    /// 送った時刻（ログの先頭からの秒数）
    t: f64,
}

/// 手順のコマンドを端末に送る（「▶実行」「⎘貼付のみ」）。
/// ブラケットペーストが有効なら囲み、複数行でも途中で実行されないようにする
#[tauri::command]
pub fn pty_send(
    state: State<'_, AppState>,
    id: u32,
    text: String,
    enter: bool,
    marker: Option<Value>,
) -> Result<SendResult, String> {
    let s = session(&state, id)?;
    let (bracketed, integration, prev, t) = {
        let mut c = s.core.lock().unwrap();
        if let Some(m) = &marker {
            c.write_log(|w, t| w.marker(t, m));
        }
        let t = c.t();
        // 手順のコマンドを送るとき（マーカーつき）は、貼り付けのみでも区間を始める（Enter は作業者が押す）
        let prev = if marker.is_some() {
            c.seg.begin_manual(t, &text)
        } else {
            None
        };
        (c.bracketed, c.seg.integration_active(), prev, t)
    };
    if let Some(p) = prev {
        let _ = s.channel.send(PtyEvent::Segment { segment: p });
    }
    let normalized = text.replace("\r\n", "\n");
    let mut payload = String::new();
    if bracketed {
        payload.push_str("\x1b[200~");
        payload.push_str(&normalized.replace('\n', "\r"));
        payload.push_str("\x1b[201~");
    } else {
        // ブラケットペーストに対応していないシェルには 1 行ずつ送る
        payload.push_str(&normalized.replace('\n', "\r"));
    }
    if enter {
        payload.push('\r');
    }
    let mut w = s.writer.lock().unwrap();
    w.write_all(payload.as_bytes()).map_err(|e| e.to_string())?;
    w.flush().map_err(|e| e.to_string())?;
    Ok(SendResult { integration, t })
}

/// ログにマーカーを書く（記録の開始・終了、割当の変更など）
#[tauri::command]
pub fn pty_mark(state: State<'_, AppState>, id: u32, marker: Value) -> Result<(), String> {
    let s = session(&state, id)?;
    s.core
        .lock()
        .unwrap()
        .write_log(|w, t| w.marker(t, &marker));
    Ok(())
}

/// 開いている区間を、ここまでの内容で切り出す（「✔完了」・記録の終了）。
/// 手動の区間は閉じ、実行中のコマンド（claude など）はここまでの出力を切り出して続きを次の区間にする。
/// 切り出した区間は返り値で返す（イベントでは送らない）
#[tauri::command]
pub fn pty_cut(state: State<'_, AppState>, id: u32) -> Result<Option<Segment>, String> {
    let s = session(&state, id)?;
    let mut c = s.core.lock().unwrap();
    let t = c.t();
    Ok(c.seg.cut(t))
}

#[tauri::command]
pub fn pty_resize(state: State<'_, AppState>, id: u32, cols: u16, rows: u16) -> Result<(), String> {
    let s = session(&state, id)?;
    let (cols, rows) = (cols.max(10), rows.max(2));
    s.master
        .lock()
        .unwrap()
        .resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| e.to_string())?;
    let mut c = s.core.lock().unwrap();
    c.seg.resize(rows, cols);
    c.write_log(|w, t| w.resize(t, cols, rows));
    Ok(())
}

#[tauri::command]
pub fn pty_kill(state: State<'_, AppState>, id: u32) -> Result<(), String> {
    if let Ok(s) = session(&state, id) {
        let _ = s.killer.lock().unwrap().kill();
    }
    Ok(())
}

/// アプリの終了時: すべての端末を止め、ログを確定させる（待たずに終了すると圧縮されないため）
pub fn shutdown_all(state: &AppState) {
    let sessions: Vec<Arc<PtySession>> =
        state.ptys.lock().unwrap().drain().map(|(_, s)| s).collect();
    for s in sessions {
        {
            let mut c = s.core.lock().unwrap();
            c.exited = true;
            c.write_log(|w, t| w.marker(t, &json!({"type": "app-exit"})));
            c.log = None;
        }
        let _ = s.killer.lock().unwrap().kill();
        let _ = state.logs.finalize(&s.log_id, false);
    }
}

/// 開いている端末の数（アップデートの可否の判断に使う）
#[tauri::command]
pub fn pty_count(state: State<'_, AppState>) -> usize {
    state.ptys.lock().unwrap().len()
}
