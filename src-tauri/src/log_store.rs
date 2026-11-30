//! ローカルログ（仕様書 §7）。
//!
//! - 端末ごとに `logs/YYYY/MM/DD/<日時>_<接続先>_<ID>.cast.part` に追記する（未圧縮の asciicast）
//! - 端末を閉じたら gzip して `.cast.gz` にし、展開して行数が一致することを確かめてから `.part` を消す
//! - 起動時に残っている `.part`（異常終了の残骸）は末尾の壊れた行を落として圧縮する
//! - メタデータは `index.sqlite` に持つ

use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use tauri::State;

use crate::state::AppState;

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LogEntry {
    pub id: String,
    /// logs フォルダからの相対パス（終了後のファイル名。記録中は `.part` が付く）
    pub path: String,
    pub kind: String,
    pub target: String,
    /// UNIX ミリ秒
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub size_bytes: i64,
    pub procedure_id: Option<String>,
    pub procedure_title: Option<String>,
    pub recorded: bool,
    pub uploaded: bool,
    pub abnormal: bool,
    pub note: Option<String>,
    /// `open`（書き込み中）/ `closed`
    pub status: String,
    /// 本体の作業セッション（アプリ側の ID）
    pub client_sessions: Vec<String>,
}

pub struct LogStore {
    root: Mutex<PathBuf>,
    db: Mutex<Connection>,
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn sanitize(s: &str) -> String {
    let t: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let t = t.trim_matches('_').to_string();
    if t.is_empty() {
        "term".into()
    } else {
        t.chars().take(40).collect()
    }
}

fn part_path(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".part");
    PathBuf::from(s)
}

/// 未圧縮のログを gzip にする。展開して同じ内容か確かめてから置き換える
pub fn compress(content: &str, dest: &Path) -> std::io::Result<u64> {
    let tmp = dest.with_extension("gz.tmp");
    {
        let f = File::create(&tmp)?;
        let mut enc = GzEncoder::new(BufWriter::new(f), Compression::default());
        enc.write_all(content.as_bytes())?;
        enc.finish()?.flush()?;
    }
    let mut back = String::new();
    GzDecoder::new(File::open(&tmp)?).read_to_string(&mut back)?;
    if back.lines().count() != content.lines().count() {
        let _ = std::fs::remove_file(&tmp);
        return Err(std::io::Error::other("圧縮したログを検証できませんでした"));
    }
    std::fs::rename(&tmp, dest)?;
    Ok(std::fs::metadata(dest)?.len())
}

pub fn decompress(path: &Path) -> std::io::Result<String> {
    let mut s = String::new();
    GzDecoder::new(File::open(path)?).read_to_string(&mut s)?;
    Ok(s)
}

impl LogStore {
    pub fn open(root: PathBuf, index: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        if let Some(d) = index.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let db = Connection::open(index).map_err(|e| e.to_string())?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS sessions (
                id TEXT PRIMARY KEY,
                path TEXT NOT NULL,
                kind TEXT NOT NULL,
                target TEXT NOT NULL,
                started_at INTEGER NOT NULL,
                ended_at INTEGER,
                size_bytes INTEGER NOT NULL DEFAULT 0,
                procedure_id TEXT,
                procedure_title TEXT,
                recorded INTEGER NOT NULL DEFAULT 0,
                uploaded INTEGER NOT NULL DEFAULT 0,
                abnormal INTEGER NOT NULL DEFAULT 0,
                note TEXT,
                status TEXT NOT NULL DEFAULT 'open',
                client_sessions TEXT NOT NULL DEFAULT '[]'
            );
            CREATE INDEX IF NOT EXISTS sessions_started ON sessions(started_at);",
        )
        .map_err(|e| e.to_string())?;
        Ok(Self {
            root: Mutex::new(root),
            db: Mutex::new(db),
        })
    }

    pub fn root(&self) -> PathBuf {
        self.root.lock().unwrap().clone()
    }

    /// 保存先を変える（設定の変更）。既存のログは移さない
    pub fn set_root(&self, root: PathBuf) {
        *self.root.lock().unwrap() = root;
    }

    fn abs(&self, rel: &str) -> PathBuf {
        // 以前の保存先のログも読めるよう、絶対パスで保存されたものはそのまま使う
        let p = PathBuf::from(rel);
        if p.is_absolute() {
            p
        } else {
            self.root().join(rel)
        }
    }

    /// 新しいログを作る。（ID, 書き込む .part のパス）
    pub fn create(&self, kind: &str, target: &str) -> Result<(String, PathBuf), String> {
        let id = uuid::Uuid::new_v4().to_string();
        let now = chrono::Local::now();
        let rel_dir = now.format("%Y/%m/%d").to_string();
        let name = format!(
            "{}_{}_{}.cast.gz",
            now.format("%Y%m%d-%H%M%S"),
            sanitize(target),
            &id[..8]
        );
        let root = self.root();
        std::fs::create_dir_all(root.join(&rel_dir)).map_err(|e| e.to_string())?;
        let final_path = root.join(&rel_dir).join(&name);
        // 保存先を後から変えても辿れるよう、絶対パスで記録する
        let stored = final_path.to_string_lossy().into_owned();
        self.db
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO sessions (id, path, kind, target, started_at, status) VALUES (?1, ?2, ?3, ?4, ?5, 'open')",
                params![id, stored, kind, target, now_ms()],
            )
            .map_err(|e| e.to_string())?;
        Ok((id, part_path(&final_path)))
    }

    fn row(&self, id: &str) -> Option<LogEntry> {
        let db = self.db.lock().unwrap();
        db.query_row(
            &format!("SELECT {COLS} FROM sessions WHERE id = ?1"),
            params![id],
            map_row,
        )
        .optional()
        .ok()
        .flatten()
    }

    /// 書き込みの終わったログを圧縮して閉じる。すでに閉じていれば何もしない
    pub fn finalize(&self, id: &str, abnormal: bool) -> Result<(), String> {
        let Some(entry) = self.row(id) else {
            return Ok(());
        };
        if entry.status != "open" {
            return Ok(());
        }
        let final_path = self.abs(&entry.path);
        let part = part_path(&final_path);
        let (size, abnormal) = match std::fs::read_to_string(&part) {
            Ok(raw) => {
                let (content, broken) = match handrail_core::asciicast::repair(&raw) {
                    Some((fixed, _)) => {
                        // 書いたとおりに読めれば直したものと元は一致する
                        let broken = fixed != raw;
                        (fixed, broken)
                    }
                    None => (raw.clone(), true),
                };
                let size = compress(&content, &final_path).map_err(|e| e.to_string())?;
                std::fs::remove_file(&part).map_err(|e| e.to_string())?;
                (size as i64, abnormal || broken)
            }
            Err(_) => (0, true),
        };
        self.db
            .lock()
            .unwrap()
            .execute(
                "UPDATE sessions SET status = 'closed', ended_at = ?2, size_bytes = ?3, abnormal = ?4 WHERE id = ?1 AND status = 'open'",
                params![id, now_ms(), size, abnormal as i64],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// 起動時: 前回の書きかけのログを閉じる（異常終了として扱う）
    pub fn recover(&self) -> usize {
        let ids: Vec<String> = {
            let db = self.db.lock().unwrap();
            let mut st = db
                .prepare("SELECT id FROM sessions WHERE status = 'open'")
                .unwrap();
            st.query_map([], |r| r.get(0))
                .unwrap()
                .filter_map(Result::ok)
                .collect()
        };
        ids.iter()
            .filter(|id| self.finalize(id, true).is_ok())
            .count()
    }

    pub fn list(&self) -> Vec<LogEntry> {
        let db = self.db.lock().unwrap();
        let mut st = db
            .prepare(&format!(
                "SELECT {COLS} FROM sessions ORDER BY started_at DESC"
            ))
            .unwrap();
        st.query_map([], map_row)
            .unwrap()
            .filter_map(Result::ok)
            .collect()
    }

    /// 記録（本体への送信）の対象になったことを残す
    pub fn mark_recorded(
        &self,
        id: &str,
        procedure_id: &str,
        procedure_title: &str,
        client_session: &str,
    ) -> Result<(), String> {
        let Some(e) = self.row(id) else {
            return Err("ログが見つかりません".into());
        };
        let mut cs = e.client_sessions;
        if !cs.iter().any(|c| c == client_session) {
            cs.push(client_session.to_string());
        }
        self.db
            .lock()
            .unwrap()
            .execute(
                "UPDATE sessions SET recorded = 1, procedure_id = ?2, procedure_title = ?3, client_sessions = ?4 WHERE id = ?1",
                params![id, procedure_id, procedure_title, serde_json::to_string(&cs).unwrap()],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn mark_uploaded(&self, id: &str) {
        let _ = self.db.lock().unwrap().execute(
            "UPDATE sessions SET uploaded = 1 WHERE id = ?1",
            params![id],
        );
    }

    pub fn set_note(&self, id: &str, note: &str) -> Result<(), String> {
        self.db
            .lock()
            .unwrap()
            .execute(
                "UPDATE sessions SET note = ?2 WHERE id = ?1",
                params![id, note],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// ログの中身（未圧縮の asciicast）
    pub fn read(&self, id: &str) -> Result<String, String> {
        let e = self.row(id).ok_or("ログが見つかりません")?;
        let p = self.abs(&e.path);
        if e.status == "open" {
            std::fs::read_to_string(part_path(&p)).map_err(|e| e.to_string())
        } else {
            decompress(&p).map_err(|e| e.to_string())
        }
    }

    /// 削除する（OS のごみ箱へ）。書き込み中のものは消せない
    pub fn delete(&self, ids: &[String]) -> Result<usize, String> {
        let mut n = 0;
        for id in ids {
            let Some(e) = self.row(id) else { continue };
            if e.status == "open" {
                return Err("記録中（書き込み中）のログは削除できません".into());
            }
            let p = self.abs(&e.path);
            if p.exists() && trash::delete(&p).is_err() {
                std::fs::remove_file(&p).map_err(|e| e.to_string())?;
            }
            self.db
                .lock()
                .unwrap()
                .execute("DELETE FROM sessions WHERE id = ?1", params![id])
                .map_err(|e| e.to_string())?;
            n += 1;
        }
        Ok(n)
    }

    /// 出力の文字列で検索する（制御シーケンスを除いて、大文字小文字を区別しない）
    pub fn search(&self, query: &str) -> Vec<String> {
        let q = query.to_lowercase();
        if q.trim().is_empty() {
            return Vec::new();
        }
        self.list()
            .into_iter()
            .filter(|e| {
                let Ok(text) = self.read(&e.id) else {
                    return false;
                };
                let Some((_, events)) = handrail_core::asciicast::parse(&text) else {
                    return false;
                };
                let out: String = events
                    .iter()
                    .filter_map(|ev| match ev {
                        handrail_core::asciicast::Event::Output { data, .. } => Some(data.as_str()),
                        _ => None,
                    })
                    .collect();
                handrail_core::ansi::strip(&out).to_lowercase().contains(&q)
            })
            .map(|e| e.id)
            .collect()
    }

    /// 保持期間を過ぎた、記録の対象にならなかったログを消す
    pub fn cleanup(&self, retention_days: u32) -> usize {
        if retention_days == 0 {
            return 0;
        }
        let limit = now_ms() - retention_days as i64 * 86_400_000;
        let ids: Vec<String> = self
            .list()
            .into_iter()
            .filter(|e| e.status == "closed" && !e.recorded && e.started_at < limit)
            .map(|e| e.id)
            .collect();
        self.delete(&ids).unwrap_or(0)
    }

    pub fn total_size(&self) -> i64 {
        self.db
            .lock()
            .unwrap()
            .query_row(
                "SELECT COALESCE(SUM(size_bytes), 0) FROM sessions",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0)
    }
}

const COLS: &str = "id, path, kind, target, started_at, ended_at, size_bytes, procedure_id, procedure_title, recorded, uploaded, abnormal, note, status, client_sessions";

fn map_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<LogEntry> {
    let cs: String = r.get(14)?;
    Ok(LogEntry {
        id: r.get(0)?,
        path: r.get(1)?,
        kind: r.get(2)?,
        target: r.get(3)?,
        started_at: r.get(4)?,
        ended_at: r.get(5)?,
        size_bytes: r.get(6)?,
        procedure_id: r.get(7)?,
        procedure_title: r.get(8)?,
        recorded: r.get::<_, i64>(9)? != 0,
        uploaded: r.get::<_, i64>(10)? != 0,
        abnormal: r.get::<_, i64>(11)? != 0,
        note: r.get(12)?,
        status: r.get(13)?,
        client_sessions: serde_json::from_str(&cs).unwrap_or_default(),
    })
}

// ---------------- コマンド ----------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogUsage {
    total_bytes: i64,
    warn_bytes: i64,
    dir: String,
}

#[tauri::command]
pub async fn logs_list(state: State<'_, AppState>) -> Result<Vec<LogEntry>, String> {
    Ok(state.logs.list())
}

#[tauri::command]
pub async fn logs_read(state: State<'_, AppState>, id: String) -> Result<String, String> {
    state.logs.read(&id)
}

#[tauri::command]
pub async fn logs_delete(state: State<'_, AppState>, ids: Vec<String>) -> Result<usize, String> {
    state.logs.delete(&ids)
}

#[tauri::command]
pub async fn logs_search(state: State<'_, AppState>, query: String) -> Result<Vec<String>, String> {
    Ok(state.logs.search(&query))
}

#[tauri::command]
pub async fn logs_set_note(
    state: State<'_, AppState>,
    id: String,
    note: String,
) -> Result<(), String> {
    state.logs.set_note(&id, &note)
}

#[tauri::command]
pub async fn logs_mark_recorded(
    state: State<'_, AppState>,
    id: String,
    procedure_id: String,
    procedure_title: String,
    client_session_id: String,
) -> Result<(), String> {
    state
        .logs
        .mark_recorded(&id, &procedure_id, &procedure_title, &client_session_id)
}

#[tauri::command]
pub async fn logs_usage(state: State<'_, AppState>) -> Result<LogUsage, String> {
    let s = state.settings.get();
    Ok(LogUsage {
        total_bytes: state.logs.total_size(),
        warn_bytes: s.disk_warn_gb as i64 * 1024 * 1024 * 1024,
        dir: state.logs.root().to_string_lossy().into_owned(),
    })
}

/// ログのファイルの場所（エクスプローラー / Finder で表示する用）
#[tauri::command]
pub async fn logs_path(state: State<'_, AppState>, id: String) -> Result<String, String> {
    let e = state
        .logs
        .list()
        .into_iter()
        .find(|e| e.id == id)
        .ok_or("ログが見つかりません")?;
    let p = state.logs.abs(&e.path);
    Ok(if e.status == "open" { part_path(&p) } else { p }
        .to_string_lossy()
        .into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (LogStore, PathBuf) {
        let dir = std::env::temp_dir().join(format!("hrt-test-{}", uuid::Uuid::new_v4()));
        let s = LogStore::open(dir.join("logs"), &dir.join("index.sqlite")).unwrap();
        (s, dir)
    }

    fn write_part(path: &Path, content: &str) {
        std::fs::write(path, content).unwrap();
    }

    const SAMPLE: &str = "{\"version\":2,\"width\":80,\"height\":24}\n[0.1,\"o\",\"hello \\u001b[31mworld\\u001b[0m\"]\n[0.2,\"o\",\"bye\"]\n";

    #[test]
    fn create_finalize_read() {
        let (s, dir) = store();
        let (id, part) = s.create("ssh", "web 01/x").unwrap();
        assert!(part.to_string_lossy().ends_with(".cast.gz.part"));
        assert!(part
            .file_name()
            .unwrap()
            .to_string_lossy()
            .contains("web_01_x"));
        write_part(&part, SAMPLE);
        assert_eq!(s.list()[0].status, "open");
        assert_eq!(s.read(&id).unwrap(), SAMPLE);
        s.finalize(&id, false).unwrap();
        let e = &s.list()[0];
        assert_eq!(e.status, "closed");
        assert!(!e.abnormal);
        assert!(e.size_bytes > 0);
        assert!(!part.exists());
        assert_eq!(s.read(&id).unwrap(), SAMPLE);
        // 2 回目は何もしない
        s.finalize(&id, false).unwrap();
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn recover_repairs_truncated_log() {
        let (s, dir) = store();
        let (id, part) = s.create("pwsh", "pwsh").unwrap();
        write_part(&part, &format!("{SAMPLE}[0.3,\"o\",\"trunc"));
        assert_eq!(s.recover(), 1);
        let e = &s.list()[0];
        assert!(e.abnormal);
        assert_eq!(e.status, "closed");
        assert_eq!(s.read(&id).unwrap(), SAMPLE);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn recover_without_part_file_marks_abnormal() {
        let (s, dir) = store();
        s.create("pwsh", "pwsh").unwrap();
        s.recover();
        let e = &s.list()[0];
        assert_eq!(e.status, "closed");
        assert!(e.abnormal);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn cannot_delete_open_log() {
        let (s, dir) = store();
        let (id, part) = s.create("pwsh", "pwsh").unwrap();
        write_part(&part, SAMPLE);
        assert!(s.delete(std::slice::from_ref(&id)).is_err());
        s.finalize(&id, false).unwrap();
        assert_eq!(s.delete(&[id]).unwrap(), 1);
        assert!(s.list().is_empty());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn search_ignores_escape_sequences_and_case() {
        let (s, dir) = store();
        let (id, part) = s.create("pwsh", "pwsh").unwrap();
        write_part(&part, SAMPLE);
        s.finalize(&id, false).unwrap();
        assert_eq!(s.search("HELLO WORLD"), vec![id.clone()]);
        assert!(s.search("31m").is_empty());
        assert!(s.search("").is_empty());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn mark_recorded_accumulates_sessions() {
        let (s, dir) = store();
        let (id, _) = s.create("ssh", "web01").unwrap();
        s.mark_recorded(&id, "p1", "手順", "c1").unwrap();
        s.mark_recorded(&id, "p1", "手順", "c1").unwrap();
        s.mark_recorded(&id, "p1", "手順", "c2").unwrap();
        let e = &s.list()[0];
        assert!(e.recorded);
        assert_eq!(e.client_sessions, vec!["c1", "c2"]);
        assert_eq!(e.procedure_title.as_deref(), Some("手順"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn cleanup_keeps_recorded_and_recent() {
        let (s, dir) = store();
        let mut ids = Vec::new();
        for _ in 0..3 {
            let (id, part) = s.create("pwsh", "pwsh").unwrap();
            write_part(&part, SAMPLE);
            s.finalize(&id, false).unwrap();
            ids.push(id);
        }
        let old = now_ms() - 100 * 86_400_000;
        {
            let db = s.db.lock().unwrap();
            db.execute(
                "UPDATE sessions SET started_at = ?1 WHERE id IN (?2, ?3)",
                params![old, ids[0], ids[1]],
            )
            .unwrap();
        }
        s.mark_recorded(&ids[1], "p", "t", "c").unwrap();
        assert_eq!(s.cleanup(90), 1);
        let left: Vec<_> = s.list().into_iter().map(|e| e.id).collect();
        assert!(!left.contains(&ids[0]));
        assert!(left.contains(&ids[1]));
        assert!(left.contains(&ids[2]));
        assert_eq!(s.cleanup(0), 0);
        std::fs::remove_dir_all(dir).ok();
    }
}
