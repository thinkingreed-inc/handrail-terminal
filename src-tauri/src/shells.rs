//! PC 上のシェルの検出（mark-shell の shells.rs をもとにしている）

use std::path::PathBuf;
use std::sync::OnceLock;

use serde::Serialize;

/// シェル統合の入れ方
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)] // OS によって使わない種類がある
pub enum Integration {
    /// PowerShell の prompt 関数を包む
    PowerShell,
    /// POSIX sh 経由で bash / zsh の設定を差し込む（Mac のローカルシェル）
    Posix,
    /// WSL の中で Posix と同じことをする
    Wsl,
    /// 入れない（cmd・Git Bash など）
    None,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ShellInfo {
    pub id: String,
    pub name: String,
    #[serde(skip)]
    pub program: PathBuf,
    #[serde(skip)]
    pub args: Vec<String>,
    pub integration: Integration,
    /// WSL のディストリビューション名
    pub distro: Option<String>,
}

static SHELLS: OnceLock<Vec<ShellInfo>> = OnceLock::new();

/// PowerShell の出力を UTF-8 にしてから対話モードに入る
pub const PS_UTF8: &str =
    "[Console]::OutputEncoding=[Console]::InputEncoding=[System.Text.Encoding]::UTF8";

fn shell(
    id: &str,
    name: &str,
    program: PathBuf,
    args: &[&str],
    integration: Integration,
) -> ShellInfo {
    ShellInfo {
        id: id.into(),
        name: name.into(),
        program,
        args: args.iter().map(|s| s.to_string()).collect(),
        integration,
        distro: None,
    }
}

#[cfg(windows)]
fn sys_root() -> PathBuf {
    PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()))
}

#[cfg(windows)]
pub fn wsl_exe() -> PathBuf {
    sys_root().join(r"System32\wsl.exe")
}

/// WSL のディストリビューション一覧
#[cfg(windows)]
pub fn wsl_distros() -> Vec<String> {
    use std::os::windows::process::CommandExt;
    let wsl = wsl_exe();
    if !wsl.exists() {
        return Vec::new();
    }
    let Ok(o) = std::process::Command::new(&wsl)
        .args(["-l", "-q"])
        .creation_flags(0x0800_0000)
        .output()
    else {
        return Vec::new();
    };
    // wsl.exe -l は UTF-16LE で出力する
    let units: Vec<u16> = o
        .stdout
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    String::from_utf16_lossy(&units)
        .lines()
        .map(|l| l.trim().trim_matches('\0').to_string())
        .filter(|l| !l.is_empty() && !l.starts_with("docker-desktop"))
        .collect()
}

#[cfg(windows)]
fn detect() -> Vec<ShellInfo> {
    let mut out = Vec::new();
    if let Ok(p) = which::which("pwsh") {
        out.push(shell(
            "pwsh",
            "PowerShell 7",
            p,
            &["-NoLogo", "-NoExit", "-Command", PS_UTF8],
            Integration::PowerShell,
        ));
    }
    let ps = sys_root().join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    if ps.exists() {
        out.push(shell(
            "powershell",
            "Windows PowerShell",
            ps,
            &["-NoLogo", "-NoExit", "-Command", PS_UTF8],
            Integration::PowerShell,
        ));
    }
    let cmd = std::env::var("ComSpec")
        .map(PathBuf::from)
        .unwrap_or_else(|_| sys_root().join(r"System32\cmd.exe"));
    if cmd.exists() {
        out.push(shell(
            "cmd",
            "コマンドプロンプト",
            cmd,
            &["/k", "chcp 65001 >nul"],
            Integration::None,
        ));
    }
    let mut bash_candidates = vec![];
    if let Ok(git) = which::which("git") {
        if let Some(base) = git.parent().and_then(|p| p.parent()) {
            bash_candidates.push(base.join(r"bin\bash.exe"));
        }
    }
    for env in ["ProgramFiles", "ProgramW6432", "LOCALAPPDATA"] {
        if let Ok(pf) = std::env::var(env) {
            bash_candidates.push(PathBuf::from(&pf).join(r"Git\bin\bash.exe"));
            bash_candidates.push(PathBuf::from(&pf).join(r"Programs\Git\bin\bash.exe"));
        }
    }
    if let Some(bash) = bash_candidates.into_iter().find(|p| p.exists()) {
        out.push(shell(
            "gitbash",
            "Git Bash",
            bash,
            &["--login", "-i"],
            Integration::None,
        ));
    }
    let wsl = wsl_exe();
    for name in wsl_distros() {
        let mut s = shell(
            &format!("wsl:{name}"),
            &format!("WSL: {name}"),
            wsl.clone(),
            &["-d", &name, "--cd", "~"],
            Integration::Wsl,
        );
        s.distro = Some(name);
        out.push(s);
    }
    out
}

#[cfg(not(windows))]
fn detect() -> Vec<ShellInfo> {
    let mut out = Vec::new();
    let find_bin = |cmd: &str, fallbacks: &[&str]| -> Option<PathBuf> {
        which::which(cmd)
            .ok()
            .or_else(|| fallbacks.iter().map(PathBuf::from).find(|p| p.is_file()))
    };
    if let Some(p) = find_bin("zsh", &["/bin/zsh", "/usr/bin/zsh"]) {
        out.push(shell("zsh", "zsh", p, &["-l"], Integration::Posix));
    }
    if let Some(p) = find_bin("bash", &["/bin/bash", "/usr/bin/bash"]) {
        out.push(shell("bash", "bash", p, &["-l"], Integration::Posix));
    }
    if let Some(p) = find_bin("pwsh", &["/opt/homebrew/bin/pwsh", "/usr/local/bin/pwsh"]) {
        out.push(shell(
            "pwsh",
            "PowerShell 7",
            p,
            &["-NoLogo", "-NoExit", "-Command", PS_UTF8],
            Integration::PowerShell,
        ));
    }
    // ログインシェル（$SHELL）を先頭に置く
    if let Ok(login) = std::env::var("SHELL") {
        let login_name = std::path::Path::new(&login)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        if let Some(pos) = out.iter().position(|s| s.id == login_name) {
            let s = out.remove(pos);
            out.insert(0, s);
        }
    }
    out
}

pub fn all() -> &'static [ShellInfo] {
    SHELLS.get_or_init(detect)
}

/// 指定のシェル。なければ既定（Windows は PowerShell、Mac はログインシェル）
pub fn find(id: Option<&str>) -> Option<&'static ShellInfo> {
    let shells = all();
    let requested = id
        .filter(|s| !s.is_empty())
        .and_then(|id| shells.iter().find(|s| s.id == id));
    requested
        .or_else(|| shells.iter().find(|s| s.id == "pwsh" && cfg!(windows)))
        .or_else(|| shells.iter().find(|s| s.id == "powershell"))
        .or_else(|| shells.first())
}

#[tauri::command]
pub async fn list_shells() -> Vec<ShellInfo> {
    tauri::async_runtime::spawn_blocking(|| all().to_vec())
        .await
        .unwrap_or_default()
}
