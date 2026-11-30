//! `~/.ssh/config` から接続先（Host）の一覧を作る軽量パーサ。
//!
//! 一覧表示に使う項目（HostName / User / Port / ProxyJump）だけを読む。
//! 接続時の解釈は ssh 自身に任せるので、Match などの条件は評価しない。

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SshHost {
    pub alias: String,
    pub host_name: Option<String>,
    pub user: Option<String>,
    pub port: Option<String>,
    pub proxy_jump: Option<String>,
}

const MAX_INCLUDE_DEPTH: usize = 8;

/// 1 行をキーと値に分ける。`Key Value`・`Key=Value`・`Key = Value` の形がある
fn split_kv(line: &str) -> Option<(String, String)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let idx = line.find(|c: char| c.is_whitespace() || c == '=')?;
    let key = line[..idx].to_ascii_lowercase();
    let value = line[idx..]
        .trim_start_matches(|c: char| c.is_whitespace() || c == '=')
        .trim();
    let value = value
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .unwrap_or(value);
    Some((key, value.to_string()))
}

/// 値を空白区切りの語に分ける（引用符で囲んだ語は 1 つ）
fn words(value: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in value.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn is_pattern(alias: &str) -> bool {
    alias.contains(['*', '?', '!'])
}

/// ssh_config を読み、ワイルドカードでない Host の一覧を返す。
/// `include` は Include の引数（パターン）を受け取り、該当するファイルの中身を返す
pub fn parse(content: &str, include: &mut dyn FnMut(&str) -> Vec<String>) -> Vec<SshHost> {
    let mut hosts: Vec<SshHost> = Vec::new();
    parse_into(content, include, &mut hosts, 0);
    // 同じ別名は最初のものを残す（ssh も最初に一致した値を使う）
    let mut seen = std::collections::HashSet::new();
    hosts.retain(|h| seen.insert(h.alias.clone()));
    hosts
}

fn parse_into(
    content: &str,
    include: &mut dyn FnMut(&str) -> Vec<String>,
    hosts: &mut Vec<SshHost>,
    depth: usize,
) {
    // 今の Host ブロックが対象にしている hosts の添字
    let mut current: Vec<usize> = Vec::new();
    for line in content.lines() {
        let Some((key, value)) = split_kv(line) else {
            continue;
        };
        match key.as_str() {
            "host" => {
                current.clear();
                for alias in words(&value) {
                    if is_pattern(&alias) {
                        continue;
                    }
                    hosts.push(SshHost {
                        alias,
                        ..Default::default()
                    });
                    current.push(hosts.len() - 1);
                }
            }
            "match" => current.clear(),
            "include" => {
                if depth >= MAX_INCLUDE_DEPTH {
                    continue;
                }
                for pattern in words(&value) {
                    for text in include(&pattern) {
                        parse_into(&text, include, hosts, depth + 1);
                    }
                }
            }
            _ => {
                for &i in &current {
                    let h = &mut hosts[i];
                    let slot = match key.as_str() {
                        "hostname" => &mut h.host_name,
                        "user" => &mut h.user,
                        "port" => &mut h.port,
                        "proxyjump" => &mut h.proxy_jump,
                        _ => continue,
                    };
                    // 最初に現れた値が有効
                    if slot.is_none() {
                        *slot = Some(value.clone());
                    }
                }
            }
        }
    }
}

/// ssh に渡す接続先として安全か（オプションと解釈される `-` 始まりや空白・制御文字を拒否する）
pub fn is_safe_destination(dest: &str) -> bool {
    !dest.is_empty()
        && dest.len() <= 255
        && !dest.starts_with('-')
        && dest.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '@' | ':' | '[' | ']' | '%')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_include(_: &str) -> Vec<String> {
        Vec::new()
    }

    #[test]
    fn parses_basic_hosts() {
        let cfg = "\
# comment
Host web01
  HostName 10.0.1.11
  User deploy

Host db01 db01-alt
    hostname=10.0.2.5
    Port = 2222
    ProxyJump bastion
";
        let hosts = parse(cfg, &mut no_include);
        assert_eq!(hosts.len(), 3);
        assert_eq!(
            hosts[0],
            SshHost {
                alias: "web01".into(),
                host_name: Some("10.0.1.11".into()),
                user: Some("deploy".into()),
                port: None,
                proxy_jump: None
            }
        );
        assert_eq!(hosts[1].alias, "db01");
        assert_eq!(hosts[1].port.as_deref(), Some("2222"));
        assert_eq!(hosts[1].proxy_jump.as_deref(), Some("bastion"));
        assert_eq!(hosts[2].alias, "db01-alt");
        assert_eq!(hosts[2].host_name.as_deref(), Some("10.0.2.5"));
    }

    #[test]
    fn skips_wildcards_and_match_blocks() {
        let cfg = "\
Host *
  User everyone
Host *.example.com !secret
  User x
Host a
  User ua
Match host a
  User from-match
";
        let hosts = parse(cfg, &mut no_include);
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].user.as_deref(), Some("ua"));
    }

    #[test]
    fn first_value_wins() {
        let hosts = parse("Host a\n User one\n User two\n", &mut no_include);
        assert_eq!(hosts[0].user.as_deref(), Some("one"));
    }

    #[test]
    fn duplicate_alias_keeps_first() {
        let hosts = parse("Host a\n User one\nHost a\n User two\n", &mut no_include);
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].user.as_deref(), Some("one"));
    }

    #[test]
    fn follows_include() {
        let mut asked = Vec::new();
        let mut inc = |p: &str| {
            asked.push(p.to_string());
            vec![
                "Host inc1\n  HostName 1.2.3.4\n".to_string(),
                "Host inc2\n".to_string(),
            ]
        };
        let hosts = parse("Include config.d/*\nHost main\n", &mut inc);
        assert_eq!(asked, vec!["config.d/*"]);
        let names: Vec<_> = hosts.iter().map(|h| h.alias.as_str()).collect();
        assert_eq!(names, vec!["inc1", "inc2", "main"]);
    }

    #[test]
    fn include_recursion_is_bounded() {
        let mut calls = 0;
        let mut inc = |_: &str| {
            calls += 1;
            vec!["Include self\nHost loop\n".to_string()]
        };
        let hosts = parse("Include self\n", &mut inc);
        assert_eq!(calls, MAX_INCLUDE_DEPTH);
        assert_eq!(hosts.len(), 1);
    }

    #[test]
    fn quoted_values() {
        let hosts = parse("Host \"my host\" b\n User \"a b\"\n", &mut no_include);
        assert_eq!(hosts[0].alias, "my host");
        assert_eq!(hosts[0].user.as_deref(), Some("a b"));
    }

    #[test]
    fn crlf_lines() {
        let hosts = parse("Host a\r\n  User u\r\n", &mut no_include);
        assert_eq!(hosts[0].user.as_deref(), Some("u"));
    }

    #[test]
    fn destination_safety() {
        assert!(is_safe_destination("web01"));
        assert!(is_safe_destination("deploy@10.0.1.11"));
        assert!(is_safe_destination("user@[fe80::1%eth0]"));
        assert!(!is_safe_destination("-oProxyCommand=calc"));
        assert!(!is_safe_destination("a b"));
        assert!(!is_safe_destination("a;rm"));
        assert!(!is_safe_destination(""));
        assert!(!is_safe_destination("my host"));
    }
}
