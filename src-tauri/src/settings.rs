//! 設定（settings.json）とデータフォルダ

use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::state::AppState;

/// データフォルダ。Windows: `%LOCALAPPDATA%\Handrail-Terminal`、Mac: `~/Library/Application Support/Handrail-Terminal`
pub fn data_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("Handrail-Terminal")
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// 本体の URL（オリジン）。空なら未設定
    pub server_url: String,
    /// ログの保存先。None ならデータフォルダの logs
    pub log_dir: Option<String>,
    pub retention_days: u32,
    pub disk_warn_gb: u32,
    /// ローカルのシェルにシェル統合（OSC 133）を入れる
    pub integration_local: bool,
    /// フォールバックでプロンプトとみなす行の正規表現
    pub prompt_regex: String,
    /// フォールバックで、この秒数出力がなくプロンプトが見えたら区切る
    pub idle_seconds: f64,
    pub confirm_dangerous: bool,
    /// 送信前のマスキングに足す正規表現
    pub mask_patterns: Vec<String>,
    /// 記録した端末の全文ログを本体にもアップロードする
    pub upload_full_log: bool,
    pub auto_update: bool,
    pub last_update_check: Option<String>,
    pub font_size: u16,
    /// 端末の配色。既定は `dark`。`auto` は OS の表示に合わせる。中身は画面側（terminalThemes.ts）で持つ
    pub terminal_theme: String,
    /// ピン留めした接続先（"source|host"）
    pub pinned_hosts: Vec<String>,
    pub default_shell: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            server_url: String::new(),
            log_dir: None,
            retention_days: 90,
            disk_warn_gb: 5,
            integration_local: true,
            prompt_regex: r"[$#>%]\s*$".into(),
            idle_seconds: 2.0,
            confirm_dangerous: true,
            mask_patterns: Vec::new(),
            upload_full_log: false,
            auto_update: true,
            last_update_check: None,
            font_size: 14,
            terminal_theme: "dark".into(),
            pinned_hosts: Vec::new(),
            default_shell: None,
        }
    }
}

impl Settings {
    pub fn log_dir(&self) -> PathBuf {
        self.log_dir
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| data_dir().join("logs"))
    }
}

fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

pub fn load() -> Settings {
    std::fs::read_to_string(settings_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save(s: &Settings) -> Result<(), String> {
    std::fs::create_dir_all(data_dir()).map_err(|e| e.to_string())?;
    let tmp = settings_path().with_extension("json.tmp");
    std::fs::write(
        &tmp,
        serde_json::to_string_pretty(s).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, settings_path()).map_err(|e| e.to_string())
}

pub struct SettingsStore(pub Mutex<Settings>);

impl SettingsStore {
    pub fn get(&self) -> Settings {
        self.0.lock().unwrap().clone()
    }
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Settings {
    state.settings.get()
}

#[tauri::command]
pub fn set_settings(
    state: State<'_, AppState>,
    mut settings: Settings,
) -> Result<Settings, String> {
    let current = state.settings.get();
    if !settings.server_url.trim().is_empty() {
        settings.server_url = crate::api::normalize_origin(&settings.server_url)?;
    } else {
        settings.server_url.clear();
    }
    regex::Regex::new(&settings.prompt_regex).map_err(|_| {
        format!(
            "プロンプトの正規表現が正しくありません: {}",
            settings.prompt_regex
        )
    })?;
    handrail_core::mask::Masker::new(&[], &settings.mask_patterns)
        .map_err(|p| format!("マスキングの正規表現が正しくありません: {p}"))?;
    settings.idle_seconds = settings.idle_seconds.clamp(0.5, 30.0);
    settings.font_size = settings.font_size.clamp(9, 32);
    let theme = settings.terminal_theme.trim();
    settings.terminal_theme = if theme.is_empty() || theme.len() > 64 {
        "dark".into()
    } else {
        theme.to_string()
    };
    // 本体を変えたら、前の本体のトークンは使わない（仕様書 §9.1.6）
    if current.server_url != settings.server_url {
        state
            .api
            .switch_origin(&current.server_url, &settings.server_url);
    }
    if current.log_dir() != settings.log_dir() {
        std::fs::create_dir_all(settings.log_dir())
            .map_err(|e| format!("ログの保存先を作れません: {e}"))?;
        state.logs.set_root(settings.log_dir());
    }
    save(&settings)?;
    *state.settings.0.lock().unwrap() = settings.clone();
    state.queue.notify();
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_settings_file_gets_dark_terminal_theme() {
        let s: Settings = serde_json::from_str(r#"{"fontSize":16}"#).unwrap();
        assert_eq!(s.terminal_theme, "dark");
        assert_eq!(s.font_size, 16);
    }

    #[test]
    fn terminal_theme_round_trips_as_camel_case() {
        let s = Settings {
            terminal_theme: "dracula".into(),
            ..Settings::default()
        };
        let json = serde_json::to_value(&s).unwrap();
        assert_eq!(json["terminalTheme"], "dracula");
    }
}
