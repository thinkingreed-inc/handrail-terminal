mod api;
mod integration;
mod log_store;
mod pty;
mod queue;
mod settings;
mod shells;
mod ssh;
mod state;

use tauri::{Emitter, Manager};
use tauri_plugin_deep_link::DeepLinkExt;

use state::AppState;

/// 記録中であることを、ウィンドウの外（タスクバー / Dock）にも出す（仕様書 §6.2）
#[tauri::command]
fn set_recording_indicator(window: tauri::WebviewWindow, on: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        let icon = if on {
            // 16x16 の赤い丸
            let size = 16u32;
            let mut rgba = vec![0u8; (size * size * 4) as usize];
            for y in 0..size {
                for x in 0..size {
                    let (dx, dy) = (x as f32 - 7.5, y as f32 - 7.5);
                    if dx * dx + dy * dy <= 56.0 {
                        let i = ((y * size + x) * 4) as usize;
                        rgba[i..i + 4].copy_from_slice(&[0xdc, 0x26, 0x26, 0xff]);
                    }
                }
            }
            Some(tauri::image::Image::new_owned(rgba, size, size))
        } else {
            None
        };
        window.set_overlay_icon(icon).map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        window
            .set_badge_label(if on { Some("REC".into()) } else { None })
            .map_err(|e| e.to_string())?;
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        let _ = (window, on);
    }
    Ok(())
}

/// インストールして使っているか（単体実行版の exe は自分を更新できない）
#[tauri::command]
fn is_installed() -> bool {
    #[cfg(windows)]
    {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("uninstall.exe").exists()))
            .unwrap_or(false)
    }
    #[cfg(target_os = "macos")]
    {
        std::env::current_exe()
            .ok()
            .map(|p| p.to_string_lossy().contains(".app/Contents/MacOS/"))
            .unwrap_or(false)
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        false
    }
}

/// アップデートの前に、すべての端末を止めてログを確定させる
#[tauri::command]
fn prepare_for_update(state: tauri::State<'_, AppState>) {
    pty::shutdown_all(&state);
}

/// 起動時に渡された URL（handrail-terminal://…）。画面の準備ができてから取りに来る
#[tauri::command]
fn take_launch_urls(app: tauri::AppHandle) -> Vec<String> {
    app.deep_link()
        .get_current()
        .ok()
        .flatten()
        .unwrap_or_default()
        .into_iter()
        .map(|u| u.to_string())
        .collect()
}

/// Mac で Finder / Dock から起動したときは PATH が最小限なので、ログインシェルから補う（ssh などを見つけるため）
#[cfg(not(windows))]
fn enrich_path() {
    let mut dirs: Vec<String> = std::env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    if let Ok(out) = std::process::Command::new(&shell)
        .args(["-ilc", "printf '%s' \"$PATH\""])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
    {
        if out.status.success() {
            for p in String::from_utf8_lossy(&out.stdout)
                .split(':')
                .filter(|s| !s.is_empty())
            {
                if !dirs.iter().any(|d| d == p) {
                    dirs.push(p.to_string());
                }
            }
        }
    }
    for p in ["/opt/homebrew/bin", "/usr/local/bin"] {
        if !dirs.iter().any(|d| d == p) {
            dirs.push(p.to_string());
        }
    }
    std::env::set_var("PATH", dirs.join(":"));
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(not(windows))]
    enrich_path();

    let state = match AppState::new() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Handrail-Terminal を起動できません: {e}");
            std::process::exit(1);
        }
    };

    tauri::Builder::default()
        // 2 つ目の起動（URL スキームからの起動を含む）は、起動中のウィンドウに渡す
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .manage(state)
        .setup(|app| {
            #[cfg(any(windows, target_os = "linux"))]
            {
                // 開発中（インストーラーを通していない）でも URL スキームで起動できるようにする
                if cfg!(debug_assertions) {
                    let _ = app.deep_link().register_all();
                }
            }
            let handle = app.handle().clone();
            app.deep_link().on_open_url(move |event| {
                let urls: Vec<String> = event.urls().iter().map(|u| u.to_string()).collect();
                let _ = handle.emit("deep-link", urls);
            });
            // 前回の書きかけのログを閉じ、保持期間を過ぎたものを消す
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let state = handle.state::<AppState>();
                let recovered = state.logs.recover();
                let removed = state.logs.cleanup(state.settings.get().retention_days);
                let _ = handle.emit(
                    "logs-maintenance",
                    serde_json::json!({ "recovered": recovered, "removed": removed }),
                );
            });
            let state = app.state::<AppState>();
            state.queue.spawn_worker(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            set_recording_indicator,
            is_installed,
            prepare_for_update,
            take_launch_urls,
            settings::get_settings,
            settings::set_settings,
            shells::list_shells,
            ssh::list_ssh_hosts,
            pty::pty_spawn,
            pty::pty_write,
            pty::pty_send,
            pty::pty_mark,
            pty::pty_end_manual,
            pty::pty_resize,
            pty::pty_kill,
            pty::pty_count,
            log_store::logs_list,
            log_store::logs_read,
            log_store::logs_delete,
            log_store::logs_search,
            log_store::logs_set_note,
            log_store::logs_mark_recorded,
            log_store::logs_usage,
            log_store::logs_path,
            api::auth_status,
            api::auth_login,
            api::auth_cancel,
            api::auth_logout,
            api::exec_client_version,
            api::exec_list_procedures,
            api::exec_get_procedure,
            queue::queue_push,
            queue::queue_status,
            queue::queue_retry_failed,
            queue::queue_discard_failed,
            queue::set_mask_context,
        ])
        .build(tauri::generate_context!())
        .expect("Handrail-Terminal の起動に失敗しました")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                pty::shutdown_all(&app.state::<AppState>());
            }
        });
}
