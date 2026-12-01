//! 端末の出力を「1 コマンド = 1 区間」に区切る。
//!
//! 精度の高い順に 2 つの方法を使う（仕様書 §5.2）。
//!
//! 1. シェル統合: シェルがプロンプトに埋め込む OSC 133（A=プロンプト開始, B=入力開始, C=実行開始,
//!    D;<終了コード>=終了）と、Handrail 独自の OSC 6973（`cmd;<base64 のコマンド文字列>`）を読む。
//! 2. 手動（フォールバック）: 「▶実行」で区間を始め、次の実行・完了ボタン・一定時間の無出力 +
//!    プロンプトらしき行で区間を閉じる。終了コードは取れない。
//!
//! 区間の出力は仮想端末（[`crate::capture`]）に描いてからテキストにする。claude のように画面を
//! 描き直すアプリでも、人が見たとおりの内容になる。
//!
//! claude・ssh のように長く動き続けるコマンドは、終わるまで区間が閉じない。記録の終了や「✔完了」の
//! ときは [`Segmenter::cut`] でそこまでの内容を区間として切り出す（`partial`）。続きは次の区間になる
//! （`continued`）。

use base64::Engine;
use regex::Regex;
use serde::Serialize;

use crate::capture::Capture;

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
    /// コマンドの実行中に切り出した（まだ終わっていない）
    pub partial: bool,
    /// 前に切り出した区間の続き
    pub continued: bool,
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
    cap: Capture,
    started_at: f64,
    /// いまの区間は、切り出した区間の続きか
    continued: bool,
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
        Self::with_size(24, 80)
    }

    /// 端末の大きさ（行・桁）を指定して作る。区間の出力はこの大きさの画面に描く
    pub fn with_size(rows: u16, cols: u16) -> Self {
        Self {
            state: State::Idle,
            integration: false,
            saw_exec: false,
            command: None,
            cap: Capture::new(rows, cols),
            started_at: 0.0,
            continued: false,
            manual: false,
            last_output_at: 0.0,
            carry: String::new(),
        }
    }

    /// 端末の大きさが変わった
    pub fn resize(&mut self, rows: u16, cols: u16) {
        self.cap.resize(rows, cols);
    }

    /// シェル統合が働いているか（働いていなければ「▶実行」時に手動の区間を始める）
    pub fn integration_active(&self) -> bool {
        self.integration
    }

    /// 手動の区間を記録中か
    pub fn manual_active(&self) -> bool {
        self.manual
    }

    /// コマンドの実行中か（シェル統合で C〜D の間、または手動の区間）
    pub fn running(&self) -> bool {
        self.manual || self.state == State::Running
    }

    fn push_raw(&mut self, s: &str) {
        if !s.is_empty() {
            self.cap.process(s);
        }
    }

    /// C を出さないシェル（PowerShell）で、Enter を押した後（コマンドの実行中）か。
    /// 入力中はエコーバックの 1 行だけなので、2 行目があれば実行中とみなす
    fn input_entered(&self) -> bool {
        self.state == State::Input
            && !self.saw_exec
            && (self.continued || self.cap.text().contains('\n'))
    }

    /// C を出さないシェルの区間のテキストを、コマンド（エコーバック）と出力に分ける
    fn split_echo(&self) -> (Option<String>, String) {
        let text = self.cap.text();
        if self.continued {
            // 全画面アプリが終わると、通常画面に残っていた入力の行がもう一度見える。それは除く
            if let Some(cmd) = self
                .command
                .as_deref()
                .map(str::trim)
                .filter(|c| !c.is_empty())
            {
                let mut lines: Vec<&str> = text.split('\n').collect();
                if let Some(i) = lines.iter().position(|l| l.trim() == cmd) {
                    lines.remove(i);
                    return (None, lines.join("\n"));
                }
            }
            return (None, text);
        }
        match text.split_once('\n') {
            Some((cmd, rest)) => (Some(cmd.trim().to_string()), rest.to_string()),
            None => (Some(text.trim().to_string()), String::new()),
        }
    }

    /// 出力を渡す。閉じた区間があれば返す
    pub fn feed(&mut self, t: f64, data: &str) -> Vec<Segment> {
        let mut out = Vec::new();
        let mut text = std::mem::take(&mut self.carry);
        text.push_str(data);
        if !data.is_empty() {
            self.last_output_at = t;
        }
        self.cap.set_now(t);
        let mut rest = text.as_str();
        loop {
            let Some(pos) = rest.find("\x1b]") else {
                // 末尾の ESC は次のチャンクで OSC の始まりになるかもしれないので持ち越す
                let (body, tail) = match rest.strip_suffix('\x1b') {
                    Some(b) => (b, "\x1b"),
                    None => (rest, ""),
                };
                let r = body.to_string();
                self.push_raw(&r);
                self.carry = tail.to_string();
                break;
            };
            let before = &rest[..pos];
            let b = before.to_string();
            self.push_raw(&b);
            let after = &rest[pos + 2..];
            let end = after.find(['\x07', '\x1b']);
            match end {
                None => {
                    // 終端がまだ来ていない。長すぎるものは OSC ではないとみなして流す
                    if after.len() < 4096 {
                        self.carry = rest[pos..].to_string();
                    } else {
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
                            let o = osc_text.to_string();
                            self.push_raw(&o);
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
                self.continued = false;
                self.command = None;
                None
            }
            Osc::Exec => {
                // bash はコマンド文字列を終わったときに送るので、それまでは打った行（B〜C）を使う。
                // 実行中に切り出すとき（claude など）のコマンド名になる
                if self.command.is_none() && self.state == State::Input {
                    let typed = self.cap.text();
                    let first = typed.lines().next().unwrap_or("").trim();
                    if !first.is_empty() {
                        self.command = Some(first.to_string());
                    }
                }
                self.saw_exec = true;
                self.manual = false;
                self.state = State::Running;
                self.reset(t);
                self.continued = false;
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
                        let (_, output) = self.split_echo();
                        let truncated = self.cap.omitted();
                        self.close(
                            t,
                            output,
                            truncated,
                            code,
                            SegmentSource::Integration,
                            false,
                        )
                    }
                    _ => None,
                };
                self.state = State::Idle;
                self.command = None;
                seg
            }
        }
    }

    /// いまのカーソルの位置から新しい区間を始める。コマンド文字列は残す（zsh は C の直前にコマンドを送るため）
    fn reset(&mut self, t: f64) {
        self.cap.begin();
        self.started_at = t;
    }

    fn finish(&mut self, t: f64, code: Option<i32>, source: SegmentSource) -> Option<Segment> {
        let output = self.cap.text();
        let truncated = self.cap.omitted();
        self.close(t, output, truncated, code, source, false)
    }

    /// 区間を閉じる。コマンドも出力もなければ区間にしない
    fn close(
        &mut self,
        t: f64,
        output: String,
        truncated: bool,
        code: Option<i32>,
        source: SegmentSource,
        partial: bool,
    ) -> Option<Segment> {
        let output = output.trim_matches('\n').to_string();
        let command = if partial {
            self.command.clone()
        } else {
            self.command.take()
        }
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty());
        let continued = std::mem::replace(&mut self.continued, partial);
        let started_at = self.started_at;
        if partial {
            // 続きも同じ始まりの行から（描き直すアプリはカーソルより上も書き換えるため）。
            // 切り出したときのまま残っている行は除く
            self.cap.begin_continue();
            self.started_at = t;
        } else {
            self.reset(t);
        }
        if command.is_none() && output.trim().is_empty() {
            return None;
        }
        Some(Segment {
            command,
            output,
            truncated,
            exit_code: code,
            started_at,
            ended_at: t,
            source,
            partial,
            continued,
        })
    }

    /// 実行中のコマンドの、ここまでの出力を区間として切り出す（記録の終了・「✔完了」のとき）。
    /// コマンドはそのまま動き続け、続きの出力は次の区間（`continued`）になる。
    /// 手動の区間は、これまでどおり閉じる（`end_manual`）。
    pub fn cut(&mut self, t: f64) -> Option<Segment> {
        if self.manual {
            return self.end_manual(t);
        }
        if self.cap.is_empty() && self.continued {
            return None;
        }
        if self.state == State::Running {
            let output = self.cap.text();
            let truncated = self.cap.omitted();
            return self.close(t, output, truncated, None, SegmentSource::Integration, true);
        }
        if self.input_entered() {
            let (cmd, output) = self.split_echo();
            if self.command.is_none() {
                self.command = cmd;
            }
            let truncated = self.cap.omitted();
            return self.close(t, output, truncated, None, SegmentSource::Integration, true);
        }
        None
    }

    /// 端末が終わった。開いている区間をすべて閉じる
    pub fn close_all(&mut self, t: f64) -> Option<Segment> {
        if self.manual {
            return self.end_manual(t);
        }
        if self.state == State::Running {
            self.state = State::Idle;
            return self.finish(t, None, SegmentSource::Integration);
        }
        if self.input_entered() {
            let (cmd, output) = self.split_echo();
            if self.command.is_none() {
                self.command = cmd;
            }
            let truncated = self.cap.omitted();
            self.state = State::Idle;
            return self.close(
                t,
                output,
                truncated,
                None,
                SegmentSource::Integration,
                false,
            );
        }
        None
    }

    /// 「▶実行」で手動の区間を始める。記録中の手動の区間があれば閉じて返す。
    /// シェル統合が働いているときは何もしない（統合のほうで区切れるため）
    pub fn begin_manual(&mut self, t: f64, command: &str) -> Option<Segment> {
        if self.integration {
            return None;
        }
        let prev = self.end_manual(t);
        self.manual = true;
        self.reset(t);
        self.continued = false;
        self.command = Some(command.to_string());
        prev
    }

    /// 送ったコマンドのエコーバック（先頭行）を除く
    fn without_echo(&self, text: String) -> String {
        if let Some(cmd) = self.command.as_deref() {
            let first_cmd_line = cmd.lines().next().unwrap_or("").trim();
            if let Some((first, rest)) = text.split_once('\n') {
                if !first_cmd_line.is_empty() && first.trim_end().ends_with(first_cmd_line) {
                    return rest.to_string();
                }
            }
        }
        text
    }

    /// 手動の区間を閉じる（完了ボタン・次の実行）
    pub fn end_manual(&mut self, t: f64) -> Option<Segment> {
        if !self.manual {
            return None;
        }
        self.manual = false;
        let output = self.without_echo(self.cap.text());
        let truncated = self.cap.omitted();
        self.close(t, output, truncated, None, SegmentSource::Manual, false)
    }

    /// 手動の区間で、`idle_secs` 秒以上出力がなく、最後の行がプロンプトらしければ閉じる。
    /// プロンプトの行は出力から除く
    pub fn finish_if_idle(&mut self, t: f64, idle_secs: f64, prompt: &Regex) -> Option<Segment> {
        if !self.manual || t - self.last_output_at < idle_secs {
            return None;
        }
        let (last, multi) = self.cap.last_line();
        // 送った直後でまだ何も出ていない（エコーバックのみ）なら待つ
        if !multi || !prompt.is_match(&last) {
            return None;
        }
        let text = self.cap.text();
        let body = text
            .rsplit_once('\n')
            .map(|(b, _)| b.to_string())
            .unwrap_or_default();
        self.manual = false;
        let output = self.without_echo(body);
        let truncated = self.cap.omitted();
        self.close(t, output, truncated, None, SegmentSource::Manual, false)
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
        use crate::capture::{HEAD_BYTES, OMITTED, TAIL_BYTES};
        let mut s = Segmenter::new();
        s.feed(0.0, &format!("{}$ {}", a(), b()));
        s.feed(1.0, c());
        let line = format!("{}\r\n", "あ".repeat(20));
        let n = (HEAD_BYTES + TAIL_BYTES) / 60 + 1000;
        for _ in 0..n / 100 {
            s.feed(1.1, &line.repeat(100));
        }
        s.feed(1.2, "最後の行\r\n");
        let segs = s.feed(2.0, &d(0));
        assert!(segs[0].truncated);
        assert!(segs[0].output.contains(OMITTED));
        assert!(segs[0].output.ends_with("最後の行"));
        // 次の区間には持ち越さない
        s.feed(2.1, &format!("{}$ {}", a(), b()));
        s.feed(3.0, &format!("{}x\r\n", c()));
        let segs = s.feed(4.0, &d(0));
        assert!(!segs[0].truncated);
        assert_eq!(segs[0].output, "x");
    }

    /// claude のように画面を描き直すアプリでも、最後に見えていた内容が出力になる
    #[test]
    fn tui_redraws_are_rendered() {
        let mut s = Segmenter::with_size(10, 60);
        s.feed(0.0, &format!("{}$ {}", a(), b()));
        s.feed(1.0, &format!("claude\r\n{}", c()));
        s.feed(1.1, "> こんにちは\r\n\r\n");
        s.feed(1.2, "✻ 考え中…\r\n");
        // 状態の行を消して、回答を描く
        s.feed(1.5, "\x1b[1A\x1b[2K● こんにちは！何をしましょうか？\r\n");
        let segs = s.feed(3.0, &format!("{}{}{}$ {}", cmd("claude"), d(0), a(), b()));
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].command.as_deref(), Some("claude"));
        assert_eq!(
            segs[0].output,
            "> こんにちは\n\n● こんにちは！何をしましょうか？"
        );
        assert!(!segs[0].output.contains("考え中"));
    }

    /// 実行中のコマンドを切り出すと、そこまでが partial になり、続きは continued になる
    #[test]
    fn cut_while_running_then_continue() {
        let mut s = Segmenter::new();
        s.feed(0.0, &format!("{}$ {}", a(), b()));
        s.feed(1.0, &format!("{}{}", cmd("claude"), c()));
        s.feed(1.5, "1 回目の回答\r\n");
        let first = s.cut(2.0).unwrap();
        assert!(first.partial);
        assert!(!first.continued);
        assert_eq!(first.command.as_deref(), Some("claude"));
        assert_eq!(first.output, "1 回目の回答");
        assert_eq!(first.exit_code, None);
        assert!(s.running());
        // 出力がないまま、もう一度切り出しても区間にしない
        assert!(s.cut(2.5).is_none());
        s.feed(3.0, "2 回目の回答\r\n");
        let segs = s.feed(4.0, &format!("{}{}$ {}", d(0), a(), b()));
        assert_eq!(segs.len(), 1);
        assert!(!segs[0].partial);
        assert!(segs[0].continued);
        assert_eq!(segs[0].command.as_deref(), Some("claude"));
        assert_eq!(segs[0].output, "2 回目の回答");
        assert_eq!(segs[0].exit_code, Some(0));
        assert_eq!(segs[0].started_at, 2.0);
        // 次のコマンドは続きではない
        s.feed(5.0, &format!("{}{}", cmd("ls"), c()));
        s.feed(5.1, "a\r\n");
        let segs = s.feed(6.0, &d(0));
        assert!(!segs[0].continued);
    }

    /// PowerShell（C を出さない）で claude を実行中に切り出す。今回の不具合の再現
    #[test]
    fn powershell_cut_while_running() {
        let mut s = Segmenter::with_size(10, 60);
        s.feed(0.0, &format!("{}PS C:\\> {}", a(), b()));
        // 入力中（Enter 前）は切り出さない
        s.feed(1.0, "clau");
        assert!(s.cut(1.5).is_none());
        // ConPTY の書き方（絶対位置・桁送り）で claude の画面が出る
        s.feed(2.0, "\x1b[1;9Hclaude\r\n");
        s.feed(
            2.1,
            "\x1b[3;2HAccessing\x1b[1Cworkspace:\x1b[5;2H>\x1b[1CNo,\x1b[1Cexit",
        );
        let first = s.cut(3.0).unwrap();
        assert!(first.partial);
        assert_eq!(first.command.as_deref(), Some("claude"));
        assert_eq!(first.output, " Accessing workspace:\n\n > No, exit");
        // 続き
        s.feed(4.0, "\x1b[5;2H\x1b[K\x1b[5;2H● こんにちは");
        let segs = s.feed(
            5.0,
            &format!("\r\n{}{}{}PS C:\\> {}", cmd("claude"), d(0), a(), b()),
        );
        assert_eq!(segs.len(), 1);
        assert!(segs[0].continued);
        assert_eq!(segs[0].command.as_deref(), Some("claude"));
        // 続きには、切り出したときのまま残っている行は入らず、書き換わった行から入る
        assert_eq!(segs[0].output, " ● こんにちは");
    }

    /// PowerShell の端末を、コマンドの実行中に閉じた
    #[test]
    fn powershell_close_all_while_running() {
        let mut s = Segmenter::new();
        s.feed(0.0, &format!("{}PS C:\\> {}", a(), b()));
        s.feed(1.0, "claude\r\n出力\r\n");
        let seg = s.close_all(2.0).unwrap();
        assert_eq!(seg.command.as_deref(), Some("claude"));
        assert_eq!(seg.output, "出力");
        // 入力中に閉じたときは区間にしない
        let mut s = Segmenter::new();
        s.feed(0.0, &format!("{}PS C:\\> {}", a(), b()));
        s.feed(1.0, "cla");
        assert!(s.close_all(2.0).is_none());
    }

    /// 区間には、コマンドより前に画面にあった内容は入らない
    #[test]
    fn output_before_command_is_not_included() {
        let mut s = Segmenter::with_size(5, 40);
        s.feed(0.0, "old 1\r\nold 2\r\nold 3\r\n");
        s.feed(0.1, &format!("{}$ {}", a(), b()));
        s.feed(1.0, &format!("seq 6\r\n{}", c()));
        s.feed(1.1, "1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n");
        let segs = s.feed(2.0, &format!("{}{}{}$ {}", cmd("seq 6"), d(0), a(), b()));
        assert_eq!(segs[0].output, "1\n2\n3\n4\n5\n6");
    }

    /// bash（コマンド文字列は終わってから届く）でも、実行中に切り出すとコマンド名が付く
    #[test]
    fn bash_cut_uses_typed_command() {
        let mut s = Segmenter::new();
        s.feed(0.0, &format!("{}user@pc:~$ {}", a(), b()));
        s.feed(1.0, "claude\r\n");
        s.feed(1.1, c());
        s.feed(1.5, "● こんにちは\r\n");
        let seg = s.cut(2.0).unwrap();
        assert_eq!(seg.command.as_deref(), Some("claude"));
        assert_eq!(seg.output, "● こんにちは");
        // 終わったときは、シェルから届いたコマンド文字列になる
        let segs = s.feed(
            3.0,
            &format!("{}{}{}$ {}", cmd("claude --resume"), d(0), a(), b()),
        );
        assert_eq!(segs[0].command.as_deref(), Some("claude --resume"));
    }

    /// 実行中でなければ切り出さない
    #[test]
    fn cut_when_idle_returns_none() {
        let mut s = Segmenter::new();
        s.feed(0.0, &format!("{}$ {}", a(), b()));
        assert!(s.cut(1.0).is_none());
        assert!(!s.running());
    }

    /// 端末が終わったときは、実行中の区間を閉じる
    #[test]
    fn close_all_closes_running_segment() {
        let mut s = Segmenter::new();
        s.feed(0.0, &format!("{}$ {}", a(), b()));
        s.feed(1.0, &format!("{}{}", cmd("claude"), c()));
        s.feed(1.5, "途中まで\r\n");
        let seg = s.close_all(2.0).unwrap();
        assert!(!seg.partial);
        assert_eq!(seg.output, "途中まで");
        assert!(!s.running());
        assert!(s.close_all(3.0).is_none());
    }

    #[test]
    fn segment_serializes_partial_flags_in_camel_case() {
        let mut s = Segmenter::new();
        s.feed(0.0, &format!("{}$ {}", a(), b()));
        s.feed(1.0, &format!("{}{}x\r\n", cmd("x"), c()));
        let v = serde_json::to_value(s.cut(2.0).unwrap()).unwrap();
        assert_eq!(v["partial"], true);
        assert_eq!(v["continued"], false);
        assert_eq!(v["exitCode"], serde_json::Value::Null);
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
        assert_eq!(seg.output, " 10:00 up 3 days\nweb01$");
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
