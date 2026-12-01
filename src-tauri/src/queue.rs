//! 本体への送信キュー（仕様書 §9.4）。
//!
//! 送るものは先に `queue/` へ JSON として書き、送れたら消す（少なくとも 1 回は届く。重複は本体の冪等キーで除く）。
//! 本体に届かない間（オフライン・IP 制限の外・未承認）も作業は続けられ、つながったら順に送る。
//! 送る前にマスキングし、出力は 64KB に切り詰める（仕様書 §5.4・§9.5）。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::api::{check_id, ApiError, Body};
use crate::state::AppState;

/// 本体が受け付ける出力・結果の上限
pub const MAX_TEXT_BYTES: usize = 64 * 1024;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Job {
    CreateSession {
        client_session_id: String,
        procedure_id: String,
        kind: String,
        target: String,
        os: String,
        started_at: String,
    },
    CloseSession {
        client_session_id: String,
        ended_at: String,
    },
    Records {
        client_session_id: String,
        records: Vec<Value>,
    },
    AssignRecord {
        client_session_id: String,
        idempotency_key: String,
        step_id: Option<String>,
    },
    StepUpdate {
        client_session_id: String,
        step_id: String,
        body: Value,
    },
    UploadLog {
        client_session_id: String,
        log_id: String,
    },
}

impl Job {
    fn client_session_id(&self) -> &str {
        match self {
            Job::CreateSession {
                client_session_id, ..
            }
            | Job::CloseSession {
                client_session_id, ..
            }
            | Job::Records {
                client_session_id, ..
            }
            | Job::AssignRecord {
                client_session_id, ..
            }
            | Job::StepUpdate {
                client_session_id, ..
            }
            | Job::UploadLog {
                client_session_id, ..
            } => client_session_id,
        }
    }
    fn name(&self) -> &'static str {
        match self {
            Job::CreateSession { .. } => "createSession",
            Job::CloseSession { .. } => "closeSession",
            Job::Records { .. } => "records",
            Job::AssignRecord { .. } => "assignRecord",
            Job::StepUpdate { .. } => "stepUpdate",
            Job::UploadLog { .. } => "uploadLog",
        }
    }
}

#[derive(Serialize, Deserialize)]
struct JobFile {
    id: String,
    created_at: String,
    job: Job,
}

/// アプリ側の ID → 本体の ID
#[derive(Serialize, Deserialize, Default)]
struct IdMap {
    sessions: HashMap<String, String>,
    records: HashMap<String, String>,
}

#[derive(Serialize, Clone, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct QueueStatus {
    pub pending: usize,
    pub failed: usize,
    /// 送れずに待っている理由（`network` / `ip_forbidden` / `not_logged_in` / `not_configured` / `disabled` / `rate_limited` / `server`）
    pub blocked: Option<String>,
    pub message: Option<String>,
}

pub struct Queue {
    dir: PathBuf,
    wake: Mutex<bool>,
    cv: Condvar,
    status: Mutex<QueueStatus>,
}

enum Outcome {
    Done(Value),
    Retry(String, String),
    Fatal(String),
}

const TRUNCATED_NOTE: &str =
    "\n…（64KB を超えたため途中を省略しました。全文は Handrail-Terminal のログを参照してください）…\n";

/// 文字境界を保って、先頭 1/4 と末尾を残し、間に `note` を入れて `max` バイト以下にする。
/// 長い出力は終わりのほうに結果があることが多いため、末尾を多めに残す
pub fn truncate_head_tail(s: &str, max: usize, note: &str) -> (String, bool) {
    if s.len() <= max {
        return (s.to_string(), false);
    }
    let budget = max.saturating_sub(note.len());
    let mut head = budget / 4;
    while head > 0 && !s.is_char_boundary(head) {
        head -= 1;
    }
    let mut tail = s.len() - (budget - head);
    while tail < s.len() && !s.is_char_boundary(tail) {
        tail += 1;
    }
    (format!("{}{note}{}", &s[..head], &s[tail..]), true)
}

/// マスキングと切り詰めをする
pub fn sanitize_job(job: &mut Job, mask: &dyn Fn(&str) -> String) {
    let mask_field = |v: &mut Value, key: &str| {
        if let Some(s) = v.get(key).and_then(Value::as_str) {
            let m = mask(s);
            v[key] = Value::String(m);
        }
    };
    match job {
        Job::Records { records, .. } => {
            for r in records.iter_mut() {
                mask_field(r, "command");
                mask_field(r, "output");
                if let Some(out) = r.get("output").and_then(Value::as_str) {
                    let (t, cut) = truncate_head_tail(out, MAX_TEXT_BYTES, TRUNCATED_NOTE);
                    if cut {
                        r["output"] = Value::String(t);
                        r["outputTruncated"] = Value::Bool(true);
                    }
                }
            }
        }
        Job::StepUpdate { body, .. } => {
            mask_field(body, "result");
            if let Some(res) = body.get("result").and_then(Value::as_str) {
                let (t, cut) = truncate_head_tail(res, MAX_TEXT_BYTES, TRUNCATED_NOTE);
                if cut {
                    body["result"] = Value::String(t);
                }
            }
            if let Some(irr) = body.get_mut("irregular") {
                mask_field(irr, "irregularNote");
                mask_field(irr, "executedCommand");
            }
        }
        _ => {}
    }
}

impl Queue {
    pub fn new(dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(dir.join("failed"));
        Self {
            dir,
            wake: Mutex::new(false),
            cv: Condvar::new(),
            status: Mutex::new(QueueStatus::default()),
        }
    }

    pub fn notify(&self) {
        *self.wake.lock().unwrap() = true;
        self.cv.notify_all();
    }

    fn wait(&self, timeout: Duration) {
        let mut w = self.wake.lock().unwrap();
        if !*w {
            w = self.cv.wait_timeout(w, timeout).unwrap().0;
        }
        *w = false;
    }

    pub fn push(&self, job: Job) -> Result<(), String> {
        let ts = chrono::Utc::now();
        let id = format!(
            "{:020}-{}",
            ts.timestamp_nanos_opt().unwrap_or(0),
            uuid::Uuid::new_v4()
        );
        let file = JobFile {
            id: id.clone(),
            created_at: ts.to_rfc3339(),
            job,
        };
        let tmp = self.dir.join(format!("{id}.json.tmp"));
        std::fs::write(&tmp, serde_json::to_vec(&file).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, self.dir.join(format!("{id}.json"))).map_err(|e| e.to_string())?;
        self.notify();
        Ok(())
    }

    fn files(dir: &Path) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
            .map(|rd| {
                rd.filter_map(Result::ok)
                    .map(|e| e.path())
                    .filter(|p| p.extension().map(|e| e == "json").unwrap_or(false))
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v.retain(|p| p.file_name().map(|n| n != "ids.json").unwrap_or(true));
        v
    }

    fn load_ids(&self) -> IdMap {
        std::fs::read_to_string(self.dir.join("ids.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    fn save_ids(&self, ids: &IdMap) {
        let tmp = self.dir.join("ids.json.tmp");
        if std::fs::write(&tmp, serde_json::to_vec(ids).unwrap_or_default()).is_ok() {
            let _ = std::fs::rename(&tmp, self.dir.join("ids.json"));
        }
    }

    pub fn status(&self) -> QueueStatus {
        let mut s = self.status.lock().unwrap().clone();
        s.pending = Self::files(&self.dir).len();
        s.failed = Self::files(&self.dir.join("failed")).len();
        s
    }

    fn set_status(&self, app: &AppHandle, blocked: Option<String>, message: Option<String>) {
        {
            let mut s = self.status.lock().unwrap();
            s.blocked = blocked;
            s.message = message;
        }
        let _ = app.emit("queue-status", self.status());
    }

    pub fn retry_failed(&self) -> usize {
        let mut n = 0;
        for f in Self::files(&self.dir.join("failed")) {
            if let Some(name) = f.file_name() {
                if std::fs::rename(&f, self.dir.join(name)).is_ok() {
                    n += 1;
                }
            }
        }
        self.notify();
        n
    }

    pub fn discard_failed(&self) -> usize {
        let files = Self::files(&self.dir.join("failed"));
        files
            .iter()
            .filter(|f| std::fs::remove_file(f).is_ok())
            .count()
    }

    pub fn spawn_worker(self: &Arc<Self>, app: AppHandle) {
        let q = self.clone();
        std::thread::spawn(move || {
            let mut backoff = Duration::from_secs(5);
            loop {
                let files = Self::files(&q.dir);
                let Some(path) = files.first().cloned() else {
                    q.set_status(&app, None, None);
                    q.wait(Duration::from_secs(60));
                    continue;
                };
                let jf: JobFile = match std::fs::read(&path)
                    .ok()
                    .and_then(|b| serde_json::from_slice(&b).ok())
                {
                    Some(j) => j,
                    None => {
                        let _ = std::fs::rename(
                            &path,
                            q.dir.join("failed").join(path.file_name().unwrap()),
                        );
                        continue;
                    }
                };
                let mut ids = q.load_ids();
                match execute(&app, &jf.job, &mut ids) {
                    Outcome::Done(resp) => {
                        q.save_ids(&ids);
                        let _ = std::fs::remove_file(&path);
                        backoff = Duration::from_secs(5);
                        q.set_status(&app, None, None);
                        let _ = app.emit(
                            "queue-job-done",
                            json!({ "kind": jf.job.name(), "clientSessionId": jf.job.client_session_id(), "response": resp }),
                        );
                    }
                    Outcome::Retry(reason, message) => {
                        q.set_status(&app, Some(reason.clone()), Some(message));
                        // 未承認・未設定は承認されるまで待つ（notify で起きる）
                        let wait = if reason == "not_logged_in" || reason == "not_configured" {
                            Duration::from_secs(300)
                        } else {
                            backoff
                        };
                        q.wait(wait);
                        backoff = (backoff * 2).min(Duration::from_secs(60));
                    }
                    Outcome::Fatal(message) => {
                        let _ = std::fs::rename(
                            &path,
                            q.dir.join("failed").join(path.file_name().unwrap()),
                        );
                        q.set_status(&app, None, None);
                        let _ = app.emit(
                            "queue-error",
                            json!({ "kind": jf.job.name(), "message": message }),
                        );
                    }
                }
            }
        });
    }
}

fn classify(e: ApiError, job: &Job) -> Outcome {
    match e {
        ApiError::NotConfigured => Outcome::Retry("not_configured".into(), e.to_string()),
        ApiError::NotLoggedIn { .. } => Outcome::Retry("not_logged_in".into(), e.to_string()),
        ApiError::Network { .. } => Outcome::Retry("network".into(), e.to_string()),
        ApiError::Http {
            status,
            ref code,
            ref message,
        } => {
            let code = code.as_deref().unwrap_or("");
            match (status, code) {
                (403, "ip_forbidden") => Outcome::Retry("ip_forbidden".into(), message.clone()),
                (403, "device_tokens_disabled") => {
                    Outcome::Retry("disabled".into(), message.clone())
                }
                (429, _) => Outcome::Retry("rate_limited".into(), message.clone()),
                (s, _) if s >= 500 => Outcome::Retry("server".into(), message.clone()),
                // 既に閉じていた
                (409, "invalid_state") if matches!(job, Job::CloseSession { .. }) => {
                    Outcome::Done(Value::Null)
                }
                _ => Outcome::Fatal(format!("{}（{}）", message, job.name())),
            }
        }
    }
}

fn execute(app: &AppHandle, job: &Job, ids: &mut IdMap) -> Outcome {
    let state = app.state::<AppState>();
    let api = state.api.clone();
    let session_id = |ids: &IdMap, c: &str| -> Result<String, Outcome> {
        ids.sessions.get(c).cloned().ok_or_else(|| {
            Outcome::Fatal("作業セッションが本体に作られていないため送れません".into())
        })
    };
    let r: Result<Value, Outcome> = (|| match job {
        Job::CreateSession {
            client_session_id,
            procedure_id,
            kind,
            target,
            os,
            started_at,
        } => {
            check_id(procedure_id).map_err(|e| classify(e, job))?;
            let v = api
                .call(
                    Method::POST,
                    "/api/exec/sessions",
                    &Body::Json(json!({
                        "clientSessionId": client_session_id, "procedureId": procedure_id,
                        "kind": kind, "target": target, "os": os, "startedAt": started_at,
                    })),
                )
                .map_err(|e| classify(e, job))?;
            let sid = v["session"]["id"].as_str().ok_or_else(|| {
                Outcome::Fatal("本体の応答に作業セッションの ID がありません".into())
            })?;
            ids.sessions
                .insert(client_session_id.clone(), sid.to_string());
            Ok(v)
        }
        Job::CloseSession {
            client_session_id,
            ended_at,
        } => {
            let sid = session_id(ids, client_session_id)?;
            api.call(
                Method::PATCH,
                &format!("/api/exec/sessions/{sid}"),
                &Body::Json(json!({ "endedAt": ended_at })),
            )
            .map_err(|e| classify(e, job))
        }
        Job::Records {
            client_session_id,
            records,
        } => {
            let sid = session_id(ids, client_session_id)?;
            let v = api
                .call(
                    Method::POST,
                    &format!("/api/exec/sessions/{sid}/records"),
                    &Body::Json(json!({ "records": records })),
                )
                .map_err(|e| classify(e, job))?;
            if let Some(arr) = v["records"].as_array() {
                for r in arr {
                    if let (Some(k), Some(id)) = (r["idempotencyKey"].as_str(), r["id"].as_str()) {
                        ids.records.insert(k.to_string(), id.to_string());
                    }
                }
            }
            Ok(v)
        }
        Job::AssignRecord {
            idempotency_key,
            step_id,
            ..
        } => {
            let rid = ids.records.get(idempotency_key).cloned().ok_or_else(|| {
                Outcome::Fatal("実行記録が本体に登録されていないため割り当てを送れません".into())
            })?;
            api.call(
                Method::PATCH,
                &format!("/api/exec/records/{rid}"),
                &Body::Json(json!({ "stepId": step_id })),
            )
            .map_err(|e| classify(e, job))
        }
        Job::StepUpdate {
            client_session_id,
            step_id,
            body,
        } => {
            let sid = session_id(ids, client_session_id)?;
            check_id(step_id).map_err(|e| classify(e, job))?;
            api.call(
                Method::PATCH,
                &format!("/api/exec/sessions/{sid}/steps/{step_id}"),
                &Body::Json(body.clone()),
            )
            .map_err(|e| classify(e, job))
        }
        Job::UploadLog {
            client_session_id,
            log_id,
        } => {
            let sid = session_id(ids, client_session_id)?;
            let text = state.logs.read(log_id).map_err(Outcome::Fatal)?;
            let masked = {
                let m = state.masker.lock().unwrap();
                handrail_core::asciicast::map_output(&text, |s| m.mask(s))
            };
            let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            std::io::Write::write_all(&mut enc, masked.as_bytes())
                .map_err(|e| Outcome::Fatal(e.to_string()))?;
            let gz = enc.finish().map_err(|e| Outcome::Fatal(e.to_string()))?;
            if gz.len() > 50 * 1024 * 1024 {
                return Err(Outcome::Fatal(
                    "ログが 50MB を超えるため本体に送れません（ローカルには残っています）".into(),
                ));
            }
            let v = api
                .call(
                    Method::PUT,
                    &format!("/api/exec/sessions/{sid}/log"),
                    &Body::Gzip(gz),
                )
                .map_err(|e| classify(e, job))?;
            state.logs.mark_uploaded(log_id);
            Ok(v)
        }
    })();
    match r {
        Ok(v) => Outcome::Done(v),
        Err(o) => o,
    }
}

// ---------------- コマンド ----------------

#[tauri::command]
pub fn queue_push(state: State<'_, AppState>, mut job: Job) -> Result<(), String> {
    {
        let m = state.masker.lock().unwrap();
        sanitize_job(&mut job, &|s| m.mask(s));
    }
    state.queue.push(job)
}

#[tauri::command]
pub fn queue_status(state: State<'_, AppState>) -> QueueStatus {
    state.queue.status()
}

#[tauri::command]
pub fn queue_retry_failed(state: State<'_, AppState>) -> usize {
    state.queue.retry_failed()
}

#[tauri::command]
pub fn queue_discard_failed(state: State<'_, AppState>) -> usize {
    state.queue.discard_failed()
}

/// マスキングに使う秘密の値（今開いている手順の秘密扱いの変数）を設定する
#[tauri::command]
pub fn set_mask_context(
    state: State<'_, AppState>,
    secret_values: Vec<String>,
) -> Result<(), String> {
    let s = state.settings.get();
    let m = handrail_core::mask::Masker::new(&secret_values, &s.mask_patterns)
        .map_err(|p| format!("マスキングの正規表現が正しくありません: {p}"))?;
    *state.masker.lock().unwrap() = m;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_head_tail_keeps_both_ends() {
        let s = format!("HEAD{}TAIL", "あ".repeat(1000));
        let (t, cut) = truncate_head_tail(&s, 200, "[略]");
        assert!(cut);
        assert!(t.len() <= 200);
        assert!(t.starts_with("HEAD"));
        assert!(t.ends_with("TAIL"));
        assert!(t.contains("[略]"));
        // 末尾のほうを多く残す
        let (h, r) = t.split_once("[略]").unwrap();
        assert!(r.len() > h.len());
        let (t, cut) = truncate_head_tail("short", 200, "[略]");
        assert_eq!((t.as_str(), cut), ("short", false));
    }

    #[test]
    fn sanitize_records_masks_and_truncates() {
        let mut job = Job::Records {
            client_session_id: "c".into(),
            records: vec![
                json!({"command": "echo SECRET1", "output": format!("SECRET1 {}", "x".repeat(MAX_TEXT_BYTES)), "outputTruncated": false}),
            ],
        };
        sanitize_job(&mut job, &|s| s.replace("SECRET1", "***"));
        let Job::Records { records, .. } = job else {
            panic!()
        };
        assert_eq!(records[0]["command"], "echo ***");
        let out = records[0]["output"].as_str().unwrap();
        assert!(out.starts_with("*** "));
        assert!(out.contains("途中を省略"));
        assert!(out.len() <= MAX_TEXT_BYTES);
        assert_eq!(records[0]["outputTruncated"], true);
    }

    #[test]
    fn sanitize_step_update_masks_result_and_irregular() {
        let mut job = Job::StepUpdate {
            client_session_id: "c".into(),
            step_id: "s".into(),
            body: json!({"isCompleted": true, "result": "pw=SECRET1", "irregular": {"isIrregular": true, "irregularNote": "SECRET1", "executedCommand": "x SECRET1"}}),
        };
        sanitize_job(&mut job, &|s| s.replace("SECRET1", "***"));
        let Job::StepUpdate { body, .. } = job else {
            panic!()
        };
        assert_eq!(body["result"], "pw=***");
        assert_eq!(body["irregular"]["irregularNote"], "***");
        assert_eq!(body["irregular"]["executedCommand"], "x ***");
        assert_eq!(body["isCompleted"], true);
    }

    #[test]
    fn long_result_gets_note() {
        let mut job = Job::StepUpdate {
            client_session_id: "c".into(),
            step_id: "s".into(),
            body: json!({"result": format!("START{}END", "y".repeat(MAX_TEXT_BYTES + 10))}),
        };
        sanitize_job(&mut job, &|s| s.to_string());
        let Job::StepUpdate { body, .. } = job else {
            panic!()
        };
        let r = body["result"].as_str().unwrap();
        assert!(r.len() <= MAX_TEXT_BYTES);
        // 先頭と末尾を残し、間に省略の注記を入れる
        assert!(r.starts_with("START"));
        assert!(r.ends_with("END"));
        assert!(r.contains("参照してください）"));
    }

    #[test]
    fn job_json_shape() {
        let j = Job::AssignRecord {
            client_session_id: "c".into(),
            idempotency_key: "k".into(),
            step_id: None,
        };
        let v = serde_json::to_value(&j).unwrap();
        assert_eq!(
            v,
            json!({"type": "assignRecord", "clientSessionId": "c", "idempotencyKey": "k", "stepId": null})
        );
        let back: Job = serde_json::from_value(v).unwrap();
        assert_eq!(back.name(), "assignRecord");
    }

    #[test]
    fn queue_files_are_ordered_and_failed_can_be_retried() {
        let dir = std::env::temp_dir().join(format!("hrt-q-{}", uuid::Uuid::new_v4()));
        let q = Queue::new(dir.clone());
        for i in 0..3 {
            q.push(Job::CloseSession {
                client_session_id: format!("c{i}"),
                ended_at: "t".into(),
            })
            .unwrap();
        }
        let files = Queue::files(&dir);
        assert_eq!(files.len(), 3);
        let first: JobFile = serde_json::from_slice(&std::fs::read(&files[0]).unwrap()).unwrap();
        assert_eq!(first.job.client_session_id(), "c0");
        std::fs::rename(
            &files[0],
            dir.join("failed").join(files[0].file_name().unwrap()),
        )
        .unwrap();
        assert_eq!(q.status().pending, 2);
        assert_eq!(q.status().failed, 1);
        assert_eq!(q.retry_failed(), 1);
        assert_eq!(q.status().pending, 3);
        // ids.json はジョブとして数えない
        q.save_ids(&IdMap::default());
        assert_eq!(q.status().pending, 3);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn classify_errors() {
        let job = Job::CloseSession {
            client_session_id: "c".into(),
            ended_at: "t".into(),
        };
        let http = |status, code: &str| ApiError::Http {
            status,
            code: Some(code.into()),
            message: "m".into(),
        };
        assert!(
            matches!(classify(http(403, "ip_forbidden"), &job), Outcome::Retry(r, _) if r == "ip_forbidden")
        );
        assert!(matches!(classify(http(503, "x"), &job), Outcome::Retry(r, _) if r == "server"));
        assert!(matches!(
            classify(http(409, "invalid_state"), &job),
            Outcome::Done(_)
        ));
        let other = Job::StepUpdate {
            client_session_id: "c".into(),
            step_id: "s".into(),
            body: json!({}),
        };
        assert!(matches!(
            classify(http(409, "invalid_state"), &other),
            Outcome::Fatal(_)
        ));
        assert!(matches!(
            classify(http(404, "not_found"), &other),
            Outcome::Fatal(_)
        ));
        assert!(
            matches!(classify(ApiError::NotLoggedIn { reason: None }, &other), Outcome::Retry(r, _) if r == "not_logged_in")
        );
    }
}
