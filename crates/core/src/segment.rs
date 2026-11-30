//! 端末の出力を「1 コマンド = 1 区間」に区切る。
//!
//! 精度の高い順に 2 つの方法を使う（仕様書 §5.2）。
//!
//! 1. シェル統合: シェルがプロンプトに埋め込む OSC 133（A=プロンプト開始, B=入力開始, C=実行開始,
//!    D;<終了コード>=終了）と、Handrail 独自の OSC 6973（`cmd;<base64 のコマンド文字列>`）を読む。
//! 2. 手動（フォールバック）: 「▶実行」で区間を始め、次の実行・完了ボタン・一定時間の無出力 +
//!    プロンプトらしき行で区間を閉じる。終了コードは取れない。

use base64::Engine;
use regex::Regex;
use serde::Serialize;

use crate::ansi;

/// 1 区間に溜める出力の上限（生のバイト数）。超えた分は捨てて `truncated` にする
pub const MAX_RAW_OUTPUT: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SegmentSource {
    /// シェル統合で区切った
    Integration,
    /// ボタン操作などで区切った（終了コードなし）
    Manual,
}

/// 区切った 1 回分のコマンド実行
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Segment {
    pub command: Option<String>,
    /// 制御シーケンスを除いた出力
    pub output: String,
    pub truncated: bool,
    pub exit_code: Option<i32>,
    /// ログの先頭からの秒数
    pub started_at: f64,
    pub ended_at: f64,
    pub source: SegmentSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Idle,
    Prompt,
    Input,
    Running,
}

/// シェル統合の OSC
#[derive(Debug, PartialEq)]
enum Osc {
    PromptStart,
    InputStart,
    Exec,
    Done(Option<i32>),
    Command(String),
}

fn parse_osc(body: &str) -> Option<Osc> {
    if let Some(rest) = body.strip_prefix("133;") {
        let mut parts = rest.split(';');
        return match parts.next()? {
            "A" => Some(Osc::PromptStart),
            "B" => Some(Osc::InputStart),
            "C" => Some(Osc::Exec),
            "D" => Some(Osc::Done(parts.next().and_then(|c| c.trim().parse().ok()))),
            _ => None,
        };
    }
    if let Some(rest) = body.strip_prefix("6973;cmd;") {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(rest.trim())
            .ok()?;
        return Some(Osc::Command(String::from_utf8_lossy(&bytes).into_owned()));
    }
    None
}

pub struct Segmenter {
    state: State,
    /// シェル統合の OSC を一度でも見たか
    integration: bool,
    /// C（実行開始）を一度でも見たか。見ていないシェル（PowerShell）は B〜D を出力とみなす
    saw_exec: bool,
    command: Option<String>,
    raw: String,
    truncated: bool,
    started_at: f64,
    /// 手動の区間を記録中か
    manual: bool,
    last_output_at: f64,
    /// チャンクの境目で切れた OSC の続き
    carry: String,
}

impl Default for Segmenter {
    fn default() -> Self {
        Self::new()
    }
}

impl Segmenter {
    pub fn new() -> Self {
        Self {
            state: State::Idle,
            integration: false,
            saw_exec: false,
            command: None,
            raw: String::new(),
            truncated: false,
            started_at: 0.0,
            manual: false,
            last_output_at: 0.0,
            carry: String::new(),
        }
    }

    /// シェル統合が働いているか（働いていなければ「▶実行」時に手動の区間を始める）
    pub fn integration_active(&self) -> bool {
        self.integration
    }

    /// 手動の区間を記録中か
    pub fn manual_active(&self) -> bool {
        self.manual
    }

    fn push_raw(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        let room = MAX_RAW_OUTPUT.saturating_sub(self.raw.len());
        if s.len() <= room {
            self.raw.push_str(s);
        } else {
            let mut cut = room;
            while cut > 0 && !s.is_char_boundary(cut) {
                cut -= 1;
            }
            self.raw.push_str(&s[..cut]);
            self.truncated = true;
        }
    }

    fn capturing(&self) -> bool {
        self.manual
            || self.state == State::Running
            || (self.state == State::Input && !self.saw_exec)
    }

    /// 出力を渡す。閉じた区間があれば返す
    pub fn feed(&mut self, t: f64, data: &str) -> Vec<Segment> {
        let mut out = Vec::new();
        let mut text = std::mem::take(&mut self.carry);
        text.push_str(data);
        if !data.is_empty() {
            self.last_output_at = t;
        }
        let mut rest = text.as_str();
        loop {
            let Some(pos) = rest.find("\x1b]") else {
                // 末尾の ESC は次のチャンクで OSC の始まりになるかもしれないので持ち越す
                let (body, tail) = match rest.strip_suffix('\x1b') {
                    Some(b) => (b, "\x1b"),
                    None => (rest, ""),
                };
                if self.capturing() {
                    let r = body.to_string();
                    self.push_raw(&r);
                }
                self.carry = tail.to_string();
                break;
            };
            let before = &rest[..pos];
            if self.capturing() {
                let b = before.to_string();
                self.push_raw(&b);
            }
            let after = &rest[pos + 2..];
            let end = after.find(['\x07', '\x1b']);
            match end {
                None => {
                    // 終端がまだ来ていない。長すぎるものは OSC ではないとみなして流す
                    if after.len() < 4096 {
                        self.carry = rest[pos..].to_string();
                    } else if self.capturing() {
                        let r = rest[pos..].to_string();
                        self.push_raw(&r);
                    }
                    break;
                }
                Some(e) => {
                    let body = &after[..e];
                    let term_len = if after.as_bytes()[e] == 0x1b {
                        // ST は ESC \ 。ESC だけで次が来ていなければ持ち越す
                        match after.as_bytes().get(e + 1) {
                            Some(b'\\') => 2,
                            Some(_) => 1,
                            None => {
                                self.carry = rest[pos..].to_string();
                                break;
                            }
                        }
                    } else {
                        1
                    };
                    let osc_text = &rest[pos..pos + 2 + e + term_len];
                    match parse_osc(body) {
                        Some(osc) => {
                            if let Some(seg) = self.handle_osc(t, osc) {
                                out.push(seg);
                            }
                        }
                        None => {
                            if self.capturing() {
                                let o = osc_text.to_string();
                                self.push_raw(&o);
                            }
                        }
                    }
                    rest = &after[e + term_len..];
                }
            }
        }
        out
    }

    fn handle_osc(&mut self, t: f64, osc: Osc) -> Option<Segment> {
        self.integration = true;
        match osc {
            Osc::PromptStart => {
                // D が来ずに次のプロンプトになった（Ctrl+C など）
                let seg = if self.state == State::Running {
                    self.finish(t, None, SegmentSource::Integration)
                } else {
                    None
                };
                self.manual = false;
                self.state = State::Prompt;
                seg
            }
            Osc::InputStart => {
                self.manual = false;
                self.state = State::Input;
                self.reset(t);
                self.command = None;
                None
            }
            Osc::Exec => {
                self.saw_exec = true;
                self.manual = false;
                self.state = State::Running;
                self.reset(t);
                None
            }
            Osc::Command(c) => {
                self.command = Some(c);
                None
            }
            Osc::Done(code) => {
                let seg = match self.state {
                    State::Running => self.finish(t, code, SegmentSource::Integration),
                    // C を出さないシェル: 入力の行（エコーバック）を除いた残りが出力
                    State::Input if !self.saw_exec => {
                        let raw = std::mem::take(&mut self.raw);
                        let plain = ansi::strip(&raw);
                        let body = plain
                            .split_once('\n')
                            .map(|(_, b)| b.to_string())
                            .unwrap_or_default();
                        self.raw = body;
                        self.finish_plain(t, code, SegmentSource::Integration)
                    }
                    _ => None,
                };
                self.state = State::Idle;
                self.command = None;
                seg
            }
        }
    }

    /// 出力の溜まりを空にする。コマンド文字列は残す（zsh は C の直前にコマンドを送るため）
    fn reset(&mut self, t: f64) {
        self.raw.clear();
        self.truncated = false;
        self.started_at = t;
    }

    fn finish(&mut self, t: f64, code: Option<i32>, source: SegmentSource) -> Option<Segment> {
        let raw = std::mem::take(&mut self.raw);
        self.raw = ansi::strip(&raw);
        self.finish_plain(t, code, source)
    }

    /// `self.raw` がすでに制御シーケンスを除いたものとして区間を閉じる
    fn finish_plain(
        &mut self,
        t: f64,
        code: Option<i32>,
        source: SegmentSource,
    ) -> Option<Segment> {
        let output = std::mem::take(&mut self.raw).trim_matches('\n').to_string();
        let command = self
            .command
            .take()
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty());
        let truncated = std::mem::replace(&mut self.truncated, false);
        if command.is_none() && output.trim().is_empty() {
            return None;
        }
        Some(Segment {
            command,
            output,
            truncated,
            exit_code: code,
            started_at: self.started_at,
            ended_at: t,
            source,
        })
    }

    /// 「▶実行」で手動の区間を始める。記録中の手動の区間があれば閉じて返す。
    /// シェル統合が働いているときは何もしない（統合のほうで区切れるため）
    pub fn begin_manual(&mut self, t: f64, command: &str) -> Option<Segment> {
        if self.integration {
            return None;
        }
        let prev = self.end_manual(t);
        self.manual = true;
        self.raw.clear();
        self.truncated = false;
        self.started_at = t;
        self.command = Some(command.to_string());
        prev
    }

    /// 手動の区間を閉じる（完了ボタン・次の実行）
    pub fn end_manual(&mut self, t: f64) -> Option<Segment> {
        if !self.manual {
            return None;
        }
        self.manual = false;
        let raw = std::mem::take(&mut self.raw);
        let mut plain = ansi::strip(&raw);
        // 送ったコマンドのエコーバック（先頭行）は出力に含めない
        if let Some(cmd) = self.command.as_deref() {
            let first_cmd_line = cmd.lines().next().unwrap_or("").trim();
            if let Some((first, rest)) = plain.split_once('\n') {
                if !first_cmd_line.is_empty() && first.trim_end().ends_with(first_cmd_line) {
                    plain = rest.to_string();
                }
            }
        }
        self.raw = plain;
        self.finish_plain(t, None, SegmentSource::Manual)
    }

    /// 手動の区間で、`idle_secs` 秒以上出力がなく、最後の行がプロンプトらしければ閉じる。
    /// プロンプトの行は出力から除く
    pub fn finish_if_idle(&mut self, t: f64, idle_secs: f64, prompt: &Regex) -> Option<Segment> {
        if !self.manual || t - self.last_output_at < idle_secs {
            return None;
        }
        let plain = ansi::strip(&self.raw);
        let trimmed = plain.trim_end_matches('\n');
        let last = trimmed.rsplit('\n').next().unwrap_or("");
        // 送った直後でまだ何も出ていない（エコーバックのみ）なら待つ
        if !trimmed.contains('\n') || !prompt.is_match(last) {
            return None;
        }
        // end_manual は raw の制御シーケンスを除くが、除去済みのものを渡しても結果は同じ
        self.raw = trimmed[..trimmed.len() - last.len()].to_string();
        self.end_manual(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b64(s: &str) -> String {
        base64::engine::general_purpose::STANDARD.encode(s)
    }
    fn a() -> &'static str {
        "\x1b]133;A\x07"
    }
    fn b() -> &'static str {
        "\x1b]133;B\x07"
    }
    fn c() -> &'static str {
        "\x1b]133;C\x07"
    }
    fn d(code: i32) -> String {
        format!("\x1b]133;D;{code}\x07")
    }
    fn cmd(s: &str) -> String {
        format!("\x1b]6973;cmd;{}\x07", b64(s))
    }

    /// bash: PS0 で C、PROMPT_COMMAND で コマンド → D → A、PS1 の末尾で B
    #[test]
    fn bash_style_sequence() {
        let mut s = Segmenter::new();
        assert!(s
            .feed(0.0, &format!("{}user@web01:~$ {}", a(), b()))
            .is_empty());
        s.feed(1.0, "ls -l\r\n");
        s.feed(1.1, c());
        s.feed(1.2, "\x1b[34mtotal 0\x1b[0m\r\n");
        let segs = s.feed(
            1.5,
            &format!("{}{}{}user@web01:~$ {}", cmd("ls -l"), d(0), a(), b()),
        );
        assert_eq!(segs.len(), 1);
        let seg = &segs[0];
        assert_eq!(seg.command.as_deref(), Some("ls -l"));
        assert_eq!(seg.output, "total 0");
        assert_eq!(seg.exit_code, Some(0));
        assert_eq!(seg.started_at, 1.1);
        assert_eq!(seg.ended_at, 1.5);
        assert_eq!(seg.source, SegmentSource::Integration);
        assert!(s.integration_active());
    }

    /// zsh: preexec で コマンド → C、precmd で D → A
    #[test]
    fn zsh_style_sequence_with_failure() {
        let mut s = Segmenter::new();
        s.feed(0.0, &format!("{}% {}", a(), b()));
        s.feed(1.0, &format!("false\r\n{}{}", cmd("false"), c()));
        let segs = s.feed(1.2, &format!("{}{}% {}", d(1), a(), b()));
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].command.as_deref(), Some("false"));
        assert_eq!(segs[0].exit_code, Some(1));
        assert_eq!(segs[0].output, "");
    }

    /// PowerShell: C を出さない。B〜D のうち先頭行（エコーバック）を除いたものが出力
    #[test]
    fn powershell_style_without_exec_marker() {
        let mut s = Segmenter::new();
        s.feed(0.0, &format!("{}PS C:\\> {}", a(), b()));
        s.feed(1.0, "Get-Date\r\n");
        s.feed(1.1, "\r\n2026年11月30日 10:00:00\r\n\r\n");
        let segs = s.feed(
            1.5,
            &format!("{}{}{}PS C:\\> {}", cmd("Get-Date"), d(0), a(), b()),
        );
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].command.as_deref(), Some("Get-Date"));
        assert_eq!(segs[0].output, "2026年11月30日 10:00:00");
        assert_eq!(segs[0].exit_code, Some(0));
    }

    /// 空の Enter は区間にしない
    #[test]
    fn empty_enter_is_ignored() {
        let mut s = Segmenter::new();
        s.feed(0.0, &format!("{}$ {}", a(), b()));
        let segs = s.feed(1.0, &format!("\r\n{}$ {}", a(), b()));
        assert!(segs.is_empty());
        // C を出すシェルで、空 Enter に D だけ来た場合も区間にしない
        let mut s = Segmenter::new();
        s.feed(0.0, &format!("{}$ {}", a(), b()));
        s.feed(0.5, &format!("x\r\n{}", c()));
        s.feed(0.6, &format!("{}{}{}$ {}", cmd("x"), d(0), a(), b()));
        let segs = s.feed(1.0, &format!("\r\n{}{}$ {}", d(0), a(), b()));
        assert!(segs.is_empty());
    }

    /// 最初のプロンプトの D（前のコマンドなし）は無視する
    #[test]
    fn done_without_running_is_ignored() {
        let mut s = Segmenter::new();
        assert!(s.feed(0.0, &format!("{}{}$ {}", d(0), a(), b())).is_empty());
    }

    /// Ctrl+C などで D が来ずに次のプロンプトになった
    #[test]
    fn prompt_without_done_closes_running_segment() {
        let mut s = Segmenter::new();
        s.feed(0.0, &format!("{}$ {}", a(), b()));
        s.feed(1.0, &format!("sleep 100\r\n{}", c()));
        s.feed(2.0, "^C\r\n");
        let segs = s.feed(2.1, &format!("{}$ {}", a(), b()));
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].exit_code, None);
        assert_eq!(segs[0].output, "^C");
    }

    /// OSC がチャンクの途中で切れても読める
    #[test]
    fn osc_split_across_chunks() {
        let mut s = Segmenter::new();
        let all = format!(
            "{}$ {}echo hi\r\n{}hi\r\n{}{}{}$ {}",
            a(),
            b(),
            c(),
            cmd("echo hi"),
            d(0),
            a(),
            b()
        );
        let mut segs = Vec::new();
        for (i, ch) in all.chars().enumerate() {
            segs.extend(s.feed(i as f64, &ch.to_string()));
        }
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].command.as_deref(), Some("echo hi"));
        assert_eq!(segs[0].output, "hi");
    }

    /// ST（ESC \）で終わる OSC も読める
    #[test]
    fn osc_with_string_terminator() {
        let mut s = Segmenter::new();
        s.feed(0.0, "\x1b]133;A\x1b\\$ \x1b]133;B\x1b\\");
        s.feed(1.0, "\x1b]133;C\x1b\\out\r\n");
        let segs = s.feed(2.0, "\x1b]133;D;3\x1b\\");
        assert_eq!(segs[0].exit_code, Some(3));
        assert_eq!(segs[0].output, "out");
    }

    /// 関係のない OSC（タイトル設定など）は出力に残しても ANSI 除去で消える
    #[test]
    fn unrelated_osc_does_not_break_segments() {
        let mut s = Segmenter::new();
        s.feed(0.0, &format!("{}$ {}", a(), b()));
        s.feed(1.0, &format!("{}\x1b]0;title\x07ok\r\n", c()));
        let segs = s.feed(2.0, &d(0));
        assert_eq!(segs[0].output, "ok");
        assert!(!s.integration_active() || segs[0].source == SegmentSource::Integration);
    }

    #[test]
    fn output_limit_sets_truncated() {
        let mut s = Segmenter::new();
        s.feed(0.0, &format!("{}$ {}", a(), b()));
        s.feed(1.0, c());
        let big = "あ".repeat(MAX_RAW_OUTPUT / 3 + 10);
        s.feed(1.1, &big);
        let segs = s.feed(2.0, &d(0));
        assert!(segs[0].truncated);
        assert!(segs[0].output.len() <= MAX_RAW_OUTPUT);
        // 次の区間には持ち越さない
        s.feed(2.1, &format!("{}$ {}", a(), b()));
        s.feed(3.0, &format!("{}x\r\n", c()));
        let segs = s.feed(4.0, &d(0));
        assert!(!segs[0].truncated);
    }

    // ---- 手動（シェル統合なし） ----

    #[test]
    fn manual_segment_with_buttons() {
        let mut s = Segmenter::new();
        s.feed(0.0, "web01$ ");
        assert!(s.begin_manual(1.0, "uptime").is_none());
        assert!(s.manual_active());
        s.feed(1.1, "uptime\r\n 10:00 up 3 days\r\nweb01$ ");
        let seg = s.end_manual(5.0).unwrap();
        assert_eq!(seg.command.as_deref(), Some("uptime"));
        assert_eq!(seg.output, " 10:00 up 3 days\nweb01$ ");
        assert_eq!(seg.exit_code, None);
        assert_eq!(seg.source, SegmentSource::Manual);
        assert!(!s.manual_active());
    }

    #[test]
    fn next_button_closes_previous_manual_segment() {
        let mut s = Segmenter::new();
        s.begin_manual(1.0, "a");
        s.feed(1.1, "a\r\nA\r\n");
        let prev = s.begin_manual(2.0, "b").unwrap();
        assert_eq!(prev.command.as_deref(), Some("a"));
        assert_eq!(prev.output, "A");
        assert_eq!(prev.ended_at, 2.0);
    }

    #[test]
    fn idle_prompt_closes_manual_segment() {
        let re = Regex::new(r"[$#>%]\s*$").unwrap();
        let mut s = Segmenter::new();
        s.begin_manual(1.0, "df -h");
        s.feed(1.1, "df -h\r\n/dev/sda1 50%\r\nroot@db01:~# ");
        // まだ 2 秒たっていない
        assert!(s.finish_if_idle(2.0, 2.0, &re).is_none());
        let seg = s.finish_if_idle(3.2, 2.0, &re).unwrap();
        assert_eq!(seg.output, "/dev/sda1 50%");
        assert_eq!(seg.ended_at, 3.2);
    }

    #[test]
    fn idle_without_prompt_keeps_waiting() {
        let re = Regex::new(r"[$#>%]\s*$").unwrap();
        let mut s = Segmenter::new();
        s.begin_manual(1.0, "sudo apt upgrade");
        s.feed(1.1, "sudo apt upgrade\r\nDo you want to continue? [Y/n] ");
        assert!(s.finish_if_idle(10.0, 2.0, &re).is_none());
        // エコーバックだけの段階でも閉じない
        let mut s = Segmenter::new();
        s.begin_manual(1.0, "x");
        s.feed(1.1, "$ x");
        assert!(s.finish_if_idle(10.0, 2.0, &re).is_none());
    }

    #[test]
    fn manual_is_ignored_when_integration_is_active() {
        let mut s = Segmenter::new();
        s.feed(0.0, &format!("{}$ {}", a(), b()));
        assert!(s.begin_manual(1.0, "ls").is_none());
        assert!(!s.manual_active());
    }
}
