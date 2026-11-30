//! 本体へ送る前のマスキング（仕様書 §9.5）。
//!
//! - 手順の変数のうち秘密扱いの名前（PASSWORD・SECRET・TOKEN など）の値
//! - 既定の規則（AWS のアクセスキー、秘密鍵のブロック、Handrail のトークン、`password=…` の値）
//! - 設定で足した正規表現
//!
//! を `***` に置き換える。ローカルのログはマスキングしない。

use regex::Regex;

pub const MASK: &str = "***";

/// 秘密扱いにする変数名か
pub fn is_secret_name(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    [
        "PASS",
        "SECRET",
        "TOKEN",
        "PRIVATE",
        "CREDENTIAL",
        "APIKEY",
        "API_KEY",
        "ACCESS_KEY",
    ]
    .iter()
    .any(|k| n.contains(k))
}

/// 短すぎる値（`1` や `ok` など）は誤って広く隠してしまうので対象にしない
const MIN_LITERAL_LEN: usize = 4;

struct Rule {
    re: Regex,
    /// 置き換え後の文字列（`$name` で名前付きグループを残せる）
    replacement: String,
}

pub struct Masker {
    literals: Vec<String>,
    rules: Vec<Rule>,
}

fn default_rules() -> Vec<Rule> {
    let defs: [(&str, &str); 5] = [
        (
            r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z0-9 ]*PRIVATE KEY-----",
            MASK,
        ),
        (r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b", MASK),
        (r"\bhrt_(?:at|rt)_[A-Za-z0-9_-]{16,}", MASK),
        (
            r"(?i)(?P<key>\b[A-Za-z0-9_]*(?:password|passwd|pwd|secret|token)\s*[=:]\s*)(?P<val>[^\s'\x22]+)",
            "${key}***",
        ),
        (
            r"(?i)(?P<key>authorization:\s*(?:bearer|basic)\s+)[A-Za-z0-9._~+/=-]+",
            "${key}***",
        ),
    ];
    defs.iter()
        .map(|(p, r)| Rule {
            re: Regex::new(p).expect("既定の規則"),
            replacement: r.to_string(),
        })
        .collect()
}

impl Masker {
    /// `secret_values` は秘密扱いの変数の値、`extra_patterns` は設定の正規表現。
    /// 正規表現が不正なら、その文字列をエラーとして返す
    pub fn new(secret_values: &[String], extra_patterns: &[String]) -> Result<Self, String> {
        let mut literals: Vec<String> = secret_values
            .iter()
            .filter(|v| v.chars().count() >= MIN_LITERAL_LEN)
            .cloned()
            .collect();
        // 長いものから置き換える（短い値が長い値の一部のときに残らないように）
        literals.sort_by_key(|s| std::cmp::Reverse(s.len()));
        literals.dedup();
        let mut rules = default_rules();
        for p in extra_patterns.iter().filter(|p| !p.trim().is_empty()) {
            let re = Regex::new(p).map_err(|_| p.clone())?;
            rules.push(Rule {
                re,
                replacement: MASK.to_string(),
            });
        }
        Ok(Self { literals, rules })
    }

    pub fn mask(&self, text: &str) -> String {
        let mut s = text.to_string();
        for lit in &self.literals {
            if s.contains(lit.as_str()) {
                s = s.replace(lit.as_str(), MASK);
            }
        }
        for rule in &self.rules {
            s = rule
                .re
                .replace_all(&s, rule.replacement.as_str())
                .into_owned();
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(values: &[&str]) -> Masker {
        Masker::new(
            &values.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            &[],
        )
        .unwrap()
    }

    #[test]
    fn secret_names() {
        assert!(is_secret_name("DB_PASSWORD"));
        assert!(is_secret_name("api_token"));
        assert!(is_secret_name("AWS_SECRET_ACCESS_KEY"));
        assert!(!is_secret_name("HOST"));
        assert!(!is_secret_name("YYYYMMDD"));
    }

    #[test]
    fn masks_secret_values() {
        let mk = m(&["S3cr3t!pw", "longer-S3cr3t!pw-value"]);
        assert_eq!(mk.mask("mysql -p S3cr3t!pw"), "mysql -p ***");
        assert_eq!(mk.mask("x longer-S3cr3t!pw-value y"), "x *** y");
    }

    #[test]
    fn short_values_are_not_masked() {
        let mk = m(&["ab"]);
        assert_eq!(mk.mask("abc ab"), "abc ab");
    }

    #[test]
    fn masks_private_key_block() {
        let text = "before\n-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\nBBBB\n-----END OPENSSH PRIVATE KEY-----\nafter";
        assert_eq!(m(&[]).mask(text), "before\n***\nafter");
    }

    #[test]
    fn masks_aws_key_and_handrail_tokens() {
        let mk = m(&[]);
        assert_eq!(mk.mask("key AKIAABCDEFGHIJKLMNOP end"), "key *** end");
        assert_eq!(
            mk.mask("t=hrt_rt_abcdefghijklmnopqrstuvwxyz012345"),
            "t=***"
        );
    }

    #[test]
    fn masks_password_assignments_but_keeps_key() {
        let mk = m(&[]);
        assert_eq!(mk.mask("DB_PASSWORD=hunter22 next"), "DB_PASSWORD=*** next");
        assert_eq!(mk.mask("password: hunter22"), "password: ***");
        assert_eq!(
            mk.mask("Authorization: Bearer abc.def"),
            "Authorization: Bearer ***"
        );
    }

    #[test]
    fn extra_patterns() {
        let mk = Masker::new(&[], &[r"\d{3}-\d{4}".into()]).unwrap();
        assert_eq!(mk.mask("tel 123-4567"), "tel ***");
        assert!(Masker::new(&[], &["(".into()]).is_err());
    }

    #[test]
    fn plain_text_is_unchanged() {
        assert_eq!(
            m(&["S3cr3t!pw"]).mask("systemctl restart app"),
            "systemctl restart app"
        );
    }
}
