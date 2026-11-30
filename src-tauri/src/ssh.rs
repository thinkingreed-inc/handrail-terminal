//! `.ssh/config` からログイン先を一覧にする（仕様書 §8）。
//! 読むのは config（と Include 先）だけ。秘密鍵は読まない。

use std::path::{Path, PathBuf};

use handrail_core::ssh_config::{self, SshHost};
use serde::Serialize;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SshEntry {
    /// `windows` / `local` / `wsl:<ディストリ>`
    pub source: String,
    pub source_label: String,
    #[serde(flatten)]
    pub host: SshHost,
}

/// `*` と `?` だけのワイルドカード
fn wildcard(pattern: &str, name: &str) -> bool {
    fn rec(p: &[char], n: &[char]) -> bool {
        match (p.first(), n.first()) {
            (None, None) => true,
            (Some('*'), _) => rec(&p[1..], n) || (!n.is_empty() && rec(p, &n[1..])),
            (Some('?'), Some(_)) => rec(&p[1..], &n[1..]),
            (Some(a), Some(b)) if a == b => rec(&p[1..], &n[1..]),
            _ => false,
        }
    }
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    rec(&p, &n)
}

/// PC 上の Include の解決。相対パスは `~/.ssh` から。ファイル名の部分だけワイルドカードに対応する
fn local_include(ssh_dir: &Path, home: &Path, pattern: &str) -> Vec<String> {
    let path = if let Some(rest) = pattern.strip_prefix("~/") {
        home.join(rest)
    } else if Path::new(pattern).is_absolute() {
        PathBuf::from(pattern)
    } else {
        ssh_dir.join(pattern)
    };
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !name.contains(['*', '?']) {
        return std::fs::read_to_string(&path)
            .map(|s| vec![s])
            .unwrap_or_default();
    }
    let Some(dir) = path.parent() else {
        return Vec::new();
    };
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = rd
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .map(|n| wildcard(&name, &n.to_string_lossy()))
                    .unwrap_or(false)
        })
        .collect();
    files.sort();
    files
        .iter()
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .collect()
}

fn local_hosts() -> Vec<SshHost> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let ssh_dir = home.join(".ssh");
    let Ok(content) = std::fs::read_to_string(ssh_dir.join("config")) else {
        return Vec::new();
    };
    ssh_config::parse(&content, &mut |p| local_include(&ssh_dir, &home, p))
}

#[cfg(windows)]
fn wsl_run(distro: &str, script: &str, arg: Option<&str>) -> Option<String> {
    use std::os::windows::process::CommandExt;
    let mut c = std::process::Command::new(crate::shells::wsl_exe());
    c.args(["-d", distro, "-e", "sh", "-c", script, "sh"]);
    if let Some(a) = arg {
        c.arg(a);
    }
    let out = c
        .creation_flags(0x0800_0000)
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// WSL の `~/.ssh/config` を WSL の中で読む（`\\wsl$` は使わない。ホームの解決が要らないため）
#[cfg(windows)]
fn wsl_hosts(distro: &str) -> Vec<SshHost> {
    let Some(content) = wsl_run(distro, "cat \"$HOME/.ssh/config\" 2>/dev/null", None) else {
        return Vec::new();
    };
    if content.trim().is_empty() {
        return Vec::new();
    }
    let mut include = |pattern: &str| -> Vec<String> {
        // ~/ は ~/.ssh からの相対パスに直す（$1 の展開ではチルダが展開されないため）
        let p = match pattern.strip_prefix("~/") {
            Some(rest) => format!("../{rest}"),
            None => pattern.to_string(),
        };
        let script = "cd \"$HOME/.ssh\" 2>/dev/null || exit 0; for f in $1; do [ -f \"$f\" ] && { cat \"$f\"; printf '\\n\\036\\n'; }; done";
        wsl_run(distro, script, Some(&p))
            .map(|s| {
                s.split("\n\x1e\n")
                    .filter(|x| !x.trim().is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    ssh_config::parse(&content, &mut include)
}

#[tauri::command]
pub async fn list_ssh_hosts() -> Vec<SshEntry> {
    tauri::async_runtime::spawn_blocking(|| {
        let mut out = Vec::new();
        #[cfg(windows)]
        {
            for h in local_hosts() {
                out.push(SshEntry {
                    source: "windows".into(),
                    source_label: "Windows の .ssh".into(),
                    host: h,
                });
            }
            // ディストリごとに並行して読む（初回は WSL の起動に時間がかかる）
            let distros: Vec<String> = crate::shells::all()
                .iter()
                .filter_map(|s| s.distro.clone())
                .collect();
            let handles: Vec<_> = distros
                .into_iter()
                .map(|d| std::thread::spawn(move || (d.clone(), wsl_hosts(&d))))
                .collect();
            for h in handles {
                if let Ok((d, hosts)) = h.join() {
                    for host in hosts {
                        out.push(SshEntry {
                            source: format!("wsl:{d}"),
                            source_label: format!("WSL: {d} の .ssh"),
                            host,
                        });
                    }
                }
            }
        }
        #[cfg(not(windows))]
        {
            for h in local_hosts() {
                out.push(SshEntry {
                    source: "local".into(),
                    source_label: "~/.ssh".into(),
                    host: h,
                });
            }
        }
        out
    })
    .await
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcard_matching() {
        assert!(wildcard("*", "abc"));
        assert!(wildcard("*.conf", "a.conf"));
        assert!(!wildcard("*.conf", "a.conf.bak"));
        assert!(wildcard("h?st", "host"));
        assert!(!wildcard("h?st", "hst"));
    }

    #[test]
    fn local_include_resolves_relative_and_wildcards() {
        let dir = std::env::temp_dir().join(format!("hrt-ssh-{}", uuid::Uuid::new_v4()));
        let ssh = dir.join(".ssh");
        std::fs::create_dir_all(ssh.join("conf.d")).unwrap();
        std::fs::write(ssh.join("conf.d/b.conf"), "Host b").unwrap();
        std::fs::write(ssh.join("conf.d/a.conf"), "Host a").unwrap();
        std::fs::write(ssh.join("conf.d/skip.txt"), "Host x").unwrap();
        std::fs::write(ssh.join("single"), "Host s").unwrap();
        assert_eq!(
            local_include(&ssh, &dir, "conf.d/*.conf"),
            vec!["Host a", "Host b"]
        );
        assert_eq!(local_include(&ssh, &dir, "single"), vec!["Host s"]);
        assert_eq!(local_include(&ssh, &dir, "~/.ssh/single"), vec!["Host s"]);
        assert!(local_include(&ssh, &dir, "missing").is_empty());
        std::fs::remove_dir_all(dir).ok();
    }
}
