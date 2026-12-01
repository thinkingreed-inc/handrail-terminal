//! 1 区間の出力を、仮想端末（vt100）に通してテキストにする。
//!
//! `ansi::strip` はカーソル移動を再現しないため、claude・top・進捗バーのように画面を描き直す
//! アプリの出力は描き直しの残骸だらけになる。ここでは実際の端末と同じ大きさの画面に描き、
//! 「画面の上へ流れていった行」と「最後に画面に残っている内容」をつなげて、人が見たとおりの
//! テキストにする。
//!
//! 長い出力は先頭と末尾を残し、間を捨てる（終わりのほうが結果として大事なことが多いため）。

use std::collections::VecDeque;
use std::num::NonZeroU16;

use vt100::capture::BasicFormattedCaptureState;

use crate::ansi;

/// 残す先頭の大きさ（バイト）
pub const HEAD_BYTES: usize = 128 * 1024;
/// 残す末尾の大きさ（バイト）
pub const TAIL_BYTES: usize = 896 * 1024;

/// 省略したところに入れる印
pub const OMITTED: &str = "…（長いため途中を省略しました）…";

/// 画面の上へ流れていった行を集める
#[derive(Default)]
struct Collector {
    state: BasicFormattedCaptureState,
    head: String,
    head_full: bool,
    tail: VecDeque<String>,
    tail_bytes: usize,
    omitted: bool,
}

impl Collector {
    fn push(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if !self.head_full {
            let room = HEAD_BYTES.saturating_sub(self.head.len());
            if text.len() <= room {
                self.head.push_str(text);
                return;
            }
            // 先頭は行の切れ目までで締める
            let mut cut = room;
            while cut > 0 && !text.is_char_boundary(cut) {
                cut -= 1;
            }
            let cut = text[..cut].rfind('\n').map(|i| i + 1).unwrap_or(0);
            self.head.push_str(&text[..cut]);
            self.head_full = true;
            self.push_tail(&text[cut..]);
            return;
        }
        self.push_tail(text);
    }

    fn push_tail(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.tail.push_back(text.to_string());
        self.tail_bytes += text.len();
        while self.tail_bytes > TAIL_BYTES {
            match self.tail.pop_front() {
                Some(front) => {
                    self.tail_bytes -= front.len();
                    self.omitted = true;
                }
                None => break,
            }
        }
    }
}

impl vt100::Callbacks for Collector {
    fn on_scroll(&mut self, contents: vt100::capture::RowContents<'_>, alternate_screen: bool) {
        // 全画面アプリ（vim・less など）の画面は、終わると消えるので集めない
        if alternate_screen {
            return;
        }
        let mut formatted = String::new();
        // 折り返した行は前の行につなぐ（そうでなければ先頭に改行が付く）
        if contents
            .write_formatted_basic(&mut formatted, &mut self.state)
            .is_ok()
        {
            let plain = ansi::strip(&formatted);
            self.push(&plain);
        }
    }
}

pub struct Capture {
    parser: vt100::Parser<Collector>,
    rows: u16,
    cols: u16,
    bytes: usize,
}

fn nz(n: u16, min: u16) -> NonZeroU16 {
    NonZeroU16::new(n.max(min)).unwrap_or(NonZeroU16::MIN)
}

impl Capture {
    pub fn new(rows: u16, cols: u16) -> Self {
        let (rows, cols) = (rows.max(2), cols.max(10));
        Self {
            // 流れた行は Collector に任せるので、vt100 自身のスクロールバックは持たない
            parser: vt100::Parser::new_with_callbacks(
                nz(rows, 2),
                nz(cols, 10),
                0,
                Collector::default(),
            ),
            rows,
            cols,
            bytes: 0,
        }
    }

    pub fn size(&self) -> (u16, u16) {
        (self.rows, self.cols)
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        let (rows, cols) = (rows.max(2), cols.max(10));
        if (rows, cols) == (self.rows, self.cols) {
            return;
        }
        self.rows = rows;
        self.cols = cols;
        self.parser.set_size(nz(rows, 2), nz(cols, 10));
    }

    pub fn process(&mut self, text: &str) {
        self.bytes += text.len();
        self.parser.process(text.as_bytes());
    }

    /// 何か出力があったか
    pub fn is_empty(&self) -> bool {
        self.bytes == 0
    }

    /// 途中を省略したか
    pub fn omitted(&self) -> bool {
        self.parser.callbacks().omitted
    }

    /// いま画面に見えている内容の最後の行（プロンプトの判定に使う）と、2 行以上あるか
    pub fn last_line(&self) -> (String, bool) {
        let text = self.text();
        let trimmed = text.trim_end_matches('\n');
        let last = trimmed.rsplit('\n').next().unwrap_or("").to_string();
        (last, trimmed.contains('\n'))
    }

    /// 流れていった行と、いまの画面をつなげたテキスト。行末の空白と末尾の空行は除く
    pub fn text(&self) -> String {
        let c = self.parser.callbacks();
        let mut out = String::with_capacity(c.head.len() + c.tail_bytes + 4096);
        out.push_str(&c.head);
        if c.omitted {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(OMITTED);
            out.push('\n');
        }
        for t in &c.tail {
            out.push_str(t);
        }
        let screen = self.parser.screen().contents();
        if !screen.trim().is_empty() {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&screen);
        }
        let lines: Vec<&str> = out.split('\n').map(str::trim_end).collect();
        let mut s = lines.join("\n");
        let end = s.trim_end_matches('\n').len();
        s.truncate(end);
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_lines() {
        let mut c = Capture::new(24, 80);
        c.process("a\r\nb\r\n");
        assert_eq!(c.text(), "a\nb");
    }

    #[test]
    fn colors_are_removed() {
        let mut c = Capture::new(24, 80);
        c.process("\x1b[1;31merror\x1b[0m: x\r\n");
        assert_eq!(c.text(), "error: x");
    }

    /// TUI が同じ場所を何度も描き直しても、最後に見えている内容だけが残る
    #[test]
    fn redraws_with_cursor_up_keep_only_final_frame() {
        let mut c = Capture::new(24, 80);
        c.process("> 考え中 .\r\n  入力: \r\n");
        for dots in [". .", ". . .", "完了"] {
            // 2 行上に戻って、行を消して描き直す（Ink などと同じやり方）
            c.process(&format!(
                "\x1b[2A\x1b[2K> 考え中 {dots}\r\n\x1b[2K  入力: \r\n"
            ));
        }
        assert_eq!(c.text(), "> 考え中 完了\n  入力:");
    }

    /// 画面より長い出力は、流れていった行も含めて全部残る
    #[test]
    fn scrolled_lines_are_kept() {
        let mut c = Capture::new(5, 40);
        let input: String = (1..=30).map(|i| format!("line {i}\r\n")).collect();
        c.process(&input);
        let expected: Vec<String> = (1..=30).map(|i| format!("line {i}")).collect();
        assert_eq!(c.text(), expected.join("\n"));
    }

    /// 端末の幅で折り返した行は、1 行につながる
    #[test]
    fn wrapped_lines_are_joined() {
        let mut c = Capture::new(3, 10);
        c.process(&format!("{}\r\nx\r\ny\r\nz\r\n", "0123456789abcde"));
        assert_eq!(c.text(), "0123456789abcde\nx\ny\nz");
    }

    /// 全画面アプリ（代替画面）の中身は、終われば消える
    #[test]
    fn alternate_screen_is_discarded_on_exit() {
        let mut c = Capture::new(5, 40);
        c.process("before\r\n\x1b[?1049h");
        for i in 0..20 {
            c.process(&format!("full {i}\r\n"));
        }
        c.process("\x1b[?1049lafter\r\n");
        assert_eq!(c.text(), "before\nafter");
    }

    #[test]
    fn wide_characters() {
        let mut c = Capture::new(24, 80);
        c.process("日本語の出力\r\n");
        assert_eq!(c.text(), "日本語の出力");
    }

    #[test]
    fn last_line_for_prompt_detection() {
        let mut c = Capture::new(24, 80);
        c.process("df -h\r\n/dev/sda1 50%\r\nroot@db01:~# ");
        assert_eq!(c.last_line(), ("root@db01:~#".to_string(), true));
        let mut c = Capture::new(24, 80);
        c.process("$ x");
        assert_eq!(c.last_line(), ("$ x".to_string(), false));
    }

    /// 非常に長い出力は、先頭と末尾を残して間を省略する
    #[test]
    fn very_long_output_keeps_head_and_tail() {
        let mut c = Capture::new(5, 80);
        let line = "x".repeat(70);
        let n = (HEAD_BYTES + TAIL_BYTES) / 71 + 2000;
        let mut buf = String::new();
        for i in 0..n {
            buf.push_str(&format!("{i:06} {line}\r\n"));
            if buf.len() > 64 * 1024 {
                c.process(&buf);
                buf.clear();
            }
        }
        c.process(&buf);
        c.process("END\r\n");
        assert!(c.omitted());
        let t = c.text();
        assert!(t.starts_with("000000 "));
        assert!(t.contains(OMITTED));
        assert!(t.ends_with(&format!("{:06} {line}\nEND", n - 1)));
        assert!(t.len() <= HEAD_BYTES + TAIL_BYTES + 4096);
    }

    #[test]
    fn resize_changes_wrap_width() {
        let mut c = Capture::new(24, 10);
        c.resize(24, 40);
        assert_eq!(c.size(), (24, 40));
        c.process(&"y".repeat(30));
        assert_eq!(c.text(), "y".repeat(30));
    }
}
