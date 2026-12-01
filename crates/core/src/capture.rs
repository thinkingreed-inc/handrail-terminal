//! 端末の画面を仮想端末（vt100）で再現し、1 区間ぶんの内容をテキストにする。
//!
//! `ansi::strip` はカーソル移動を再現しないため、claude・top・進捗バーのように画面を描き直す
//! アプリの出力は描き直しの残骸だらけになる。Windows では WSL も含めてすべての出力が ConPTY を通り、
//! ConPTY は文字を絶対位置（`ESC[行;桁H`）や桁送り（`ESC[1C`、空白の代わり）で置くため、なおさらである。
//!
//! そこで端末 1 つにつき 1 つの仮想端末を持ち、**出力をすべて**通して実際の画面と同じ状態を保つ。
//! 区間を始める（[`Capture::begin`]）ときにカーソルの位置を覚え、そこから後に
//! 「画面の上へ流れていった行」と「いま画面に残っている内容」をつなげたものを区間のテキストにする。
//!
//! 長い出力は先頭と末尾を残し、間を捨てる（終わりのほうが結果として大事なことが多いため）。

use std::collections::VecDeque;
use std::num::NonZeroU16;

use unicode_width::UnicodeWidthChar;
use vt100::capture::BasicFormattedCaptureState;

use crate::ansi;

/// 残す先頭の大きさ（バイト）
pub const HEAD_BYTES: usize = 128 * 1024;
/// 残す末尾の大きさ（バイト）
pub const TAIL_BYTES: usize = 896 * 1024;

/// 省略したところに入れる印
pub const OMITTED: &str = "…（長いため途中を省略しました）…";

/// 先頭から表示幅 `cols` ぶんの文字を除く
fn drop_cols(s: &str, cols: u16) -> &str {
    let mut w = 0usize;
    for (i, c) in s.char_indices() {
        if w >= usize::from(cols) {
            return &s[i..];
        }
        w += c.width().unwrap_or(0);
    }
    ""
}

/// 区間の始まりより後に、画面の上へ流れていった行を集める
#[derive(Default)]
struct Collector {
    state: BasicFormattedCaptureState,
    head: String,
    head_full: bool,
    tail: VecDeque<String>,
    tail_bytes: usize,
    omitted: bool,
    /// 区間の始まりの行より上に、まだ画面に残っている行の数（流れても区間には入れない）
    skip: usize,
    /// 区間の始まりの行の、始まりの桁（プロンプトを除くため）
    first_col: u16,
    /// 区間の始まりの行が、まだ画面に残っている
    first_pending: bool,
}

impl Collector {
    fn clear(&mut self) {
        self.state = BasicFormattedCaptureState::default();
        self.head.clear();
        self.head_full = false;
        self.tail.clear();
        self.tail_bytes = 0;
        self.omitted = false;
    }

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
        // 区間より前の行
        if self.skip > 0 {
            self.skip -= 1;
            return;
        }
        let mut formatted = String::new();
        // 折り返した行は前の行につなぐ（そうでなければ先頭に改行が付く）
        if contents
            .write_formatted_basic(&mut formatted, &mut self.state)
            .is_err()
        {
            return;
        }
        let plain = ansi::strip(&formatted);
        if self.first_pending {
            self.first_pending = false;
            let first = drop_cols(&plain, self.first_col).to_string();
            self.push(&first);
        } else {
            self.push(&plain);
        }
    }
}

pub struct Capture {
    parser: vt100::Parser<Collector>,
    rows: u16,
    cols: u16,
    /// 区間を始めてから受け取ったバイト数
    bytes: usize,
    /// 続きの区間で、先頭から除く行（切り出したときに画面にあった行）
    dedupe: Vec<String>,
    /// 代替画面（全画面アプリ）の最中か
    in_alt: bool,
    alt: AltTracker,
    /// この区間で終わった全画面アプリの内容（差し込む位置 = 通常画面の何行目か, 行）
    alt_blocks: Vec<(usize, Vec<String>)>,
    /// 代替画面に入る前の通常画面の内容
    main_at_alt: Vec<String>,
    /// いまの時刻（ログの先頭からの秒数）。[`Capture::set_now`] で渡す
    now: f64,
}

fn nz(n: u16, min: u16) -> NonZeroU16 {
    NonZeroU16::new(n.max(min)).unwrap_or(NonZeroU16::MIN)
}

/// 全画面アプリ（代替画面）の画面の移り変わりから、流れていった行を拾って記録を作る。
///
/// 代替画面には端末のスクロールバックがないため、claude の全画面表示のように会話が画面の上へ
/// 流れていくと、そのままでは消えてしまう。前の画面と今の画面を比べて「何行上へずれたか」を
/// 見つけ、上へ消えた行を `committed` に積む。
#[derive(Default)]
struct AltTracker {
    /// 直前に見た画面（行末の空白を除いた各行）
    prev: Vec<String>,
    /// 画面の上へ消えた行
    committed: VecDeque<String>,
    committed_bytes: usize,
    omitted: bool,
    /// 今の画面の内容が出始めた時刻（入れ替わったときに更新）
    body_since: f64,
}

/// 入れ替わった画面を残すのに要る、表示されていた秒数（起動時のアニメーションなどは残さない）
const STABLE_SECS: f64 = 0.3;

/// ずれを確かめるのに使う、続けて一致すべき行数
const ALIGN_LINES: usize = 3;

impl AltTracker {
    /// 今の画面が前の画面から何行上へずれたか。見つからなければ None
    fn find_shift(prev: &[String], cur: &[String]) -> Option<usize> {
        let i = cur.iter().position(|l| !l.trim().is_empty())?;
        (i..prev.len()).find_map(|j| {
            if prev[j] != cur[i] {
                return None;
            }
            let overlap = (prev.len() - j).min(cur.len() - i);
            // 前は空だった行に新しく書かれたもの（追記）は、一致とみなす
            let matched = (0..overlap)
                .take_while(|&t| prev[j + t] == cur[i + t] || prev[j + t].trim().is_empty())
                .count();
            // 続けて一致した行が十分あるか、1 行でもまぎれのない行（罫線などでない長い行）なら、ずれとみなす
            let ok =
                matched >= ALIGN_LINES.min(overlap) || matched >= 2 || Self::distinctive(&cur[i]);
            ok.then_some(j - i)
        })
    }

    /// 1 行だけで位置合わせに使える行か（短い行や、同じ文字の繰り返しの罫線は使わない）
    fn distinctive(line: &str) -> bool {
        let t = line.trim();
        let mut chars: Vec<char> = t.chars().collect();
        chars.sort_unstable();
        chars.dedup();
        t.chars().count() >= 8 && chars.len() >= 4
    }

    fn observe(&mut self, cur: Vec<String>, now: f64) {
        // 消した直後の空の画面は見ない（次の描画と比べる）
        if cur.iter().all(|l| l.trim().is_empty()) {
            return;
        }
        if self.prev.is_empty() {
            self.body_since = now;
        }
        let shift = Self::find_shift(&self.prev, &cur);
        let replaced = shift.is_none();
        let gone: Vec<String> = match shift {
            Some(shift) => self.prev.drain(..shift.min(self.prev.len())).collect(),
            // ずれが見つからない（一度に画面より多く流れた、画面が入れ替わった）: 前の画面の内容は
            // もう見えないので残す。下に同じまま残っている部分（入力欄・状態表示）は除く
            // すぐに入れ替わった画面（アニメーションなど）は残さない
            None if now - self.body_since < STABLE_SECS => {
                self.body_since = now;
                Vec::new()
            }
            None => {
                self.body_since = now;
                let footer = self
                    .prev
                    .iter()
                    .rev()
                    .zip(cur.iter().rev())
                    .take_while(|(a, b)| a == b)
                    .count();
                let mut body: Vec<String> = self.prev[..self.prev.len() - footer].to_vec();
                let end = body
                    .iter()
                    .rposition(|l| !l.trim().is_empty())
                    .map_or(0, |i| i + 1);
                body.truncate(end);
                let start = body
                    .iter()
                    .position(|l| !l.trim().is_empty())
                    .unwrap_or(body.len());
                body.drain(..start);
                body
            }
        };
        if !gone.is_empty() {
            if replaced && self.committed.back().is_some_and(|l| !l.is_empty()) {
                self.committed_bytes += 1;
                self.committed.push_back(String::new());
            }
            for line in gone {
                self.committed_bytes += line.len() + 1;
                self.committed.push_back(line);
            }
            while self.committed_bytes > TAIL_BYTES {
                match self.committed.pop_front() {
                    Some(l) => {
                        self.committed_bytes -= l.len() + 1;
                        self.omitted = true;
                    }
                    None => break,
                }
            }
        }
        self.prev = cur;
    }

    /// 上へ消えた行 + 今の画面
    fn lines(&self) -> Vec<String> {
        let mut v: Vec<String> = Vec::with_capacity(self.committed.len() + self.prev.len() + 1);
        if self.omitted {
            v.push(OMITTED.to_string());
        }
        v.extend(self.committed.iter().cloned());
        v.extend(self.prev.iter().cloned());
        let end = v.iter().rposition(|l| !l.is_empty()).map_or(0, |i| i + 1);
        v.truncate(end);
        v
    }

    /// 区間を切り替えた（上へ消えた行は前の区間のもの）
    fn clear_committed(&mut self) {
        self.committed.clear();
        self.committed_bytes = 0;
        self.omitted = false;
    }
}

/// 代替画面に入る・出る制御シーケンス
const ALT_ENTER: [&str; 3] = ["\x1b[?1049h", "\x1b[?1047h", "\x1b[?47h"];
const ALT_LEAVE: [&str; 3] = ["\x1b[?1049l", "\x1b[?1047l", "\x1b[?47l"];

fn find_any(text: &str, pats: &[&str]) -> Option<(usize, usize)> {
    pats.iter()
        .filter_map(|p| text.find(p).map(|i| (i, p.len())))
        .min_by_key(|(i, _)| *i)
}

/// 3 行以上続く空行を 1 行にまとめる（全画面アプリの、入力欄までの空白など）
fn collapse_blank_lines(lines: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut blanks = 0;
    for l in lines {
        if l.is_empty() {
            blanks += 1;
            if blanks > 1 {
                continue;
            }
        } else {
            blanks = 0;
        }
        out.push(l);
    }
    out
}

impl Capture {
    /// 端末の大きさで作る。区間は画面の左上から始まっている
    pub fn new(rows: u16, cols: u16) -> Self {
        let (rows, cols) = (rows.max(2), cols.max(10));
        let mut c = Self {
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
            dedupe: Vec::new(),
            in_alt: false,
            alt: AltTracker::default(),
            alt_blocks: Vec::new(),
            main_at_alt: Vec::new(),
            now: 0.0,
        };
        c.begin();
        c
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
        // 縦が縮んで上へ押し出された行も on_scroll に来る
        self.parser.set_size(nz(rows, 2), nz(cols, 10));
        self.observe_alt();
    }

    /// いまの時刻（ログの先頭からの秒数）。全画面アプリの画面が入れ替わったときの判断に使う
    pub fn set_now(&mut self, now: f64) {
        self.now = now;
    }

    /// 端末の出力をすべて渡す（区間の外の出力も、画面の状態を保つために要る）
    pub fn process(&mut self, text: &str) {
        self.bytes += text.len();
        let mut rest = text;
        loop {
            let enter = find_any(rest, &ALT_ENTER);
            let leave = find_any(rest, &ALT_LEAVE);
            let next = match (enter, leave) {
                (Some(e), Some(l)) => Some(if e.0 < l.0 { (e, true) } else { (l, false) }),
                (Some(e), None) => Some((e, true)),
                (None, Some(l)) => Some((l, false)),
                (None, None) => None,
            };
            let Some(((pos, len), entering)) = next else {
                self.parser.process(rest.as_bytes());
                self.observe_alt();
                break;
            };
            self.parser.process(&rest.as_bytes()[..pos]);
            if entering {
                if !self.in_alt {
                    // 代替画面に入る前の通常画面の内容（入っている間は見えなくなる）
                    self.main_at_alt = self.main_lines();
                    self.alt = AltTracker::default();
                }
            } else if self.in_alt {
                self.observe_alt();
                let block = self.alt.lines();
                let at = self.main_at_alt.len();
                self.alt_blocks.push((at, block));
            }
            self.parser.process(&rest.as_bytes()[pos..pos + len]);
            self.in_alt = self.parser.screen().alternate_screen();
            rest = &rest[pos + len..];
        }
    }

    fn observe_alt(&mut self) {
        if !self.parser.screen().alternate_screen() {
            return;
        }
        if !self.in_alt {
            // シーケンスを見ずに代替画面になっていた（念のため）
            self.in_alt = true;
            self.main_at_alt = self.main_lines();
            self.alt = AltTracker::default();
        }
        let rows: Vec<String> = self
            .parser
            .screen()
            .rows(0, self.cols)
            .map(|r| r.trim_end().to_string())
            .collect();
        self.alt.observe(rows, self.now);
    }

    /// いまのカーソルの位置から、新しい区間を始める
    pub fn begin(&mut self) {
        let (row, col) = self.parser.screen().cursor_position();
        let c = self.parser.callbacks_mut();
        c.clear();
        c.skip = usize::from(row);
        c.first_col = col;
        c.first_pending = true;
        self.bytes = 0;
        self.dedupe.clear();
        self.alt_blocks.clear();
        self.main_at_alt.clear();
        self.alt.clear_committed();
    }

    /// 切り出した区間の続きを始める（実行中のコマンドを切り出した後）。
    ///
    /// 画面を描き直すアプリ（claude など）はカーソルより上も書き換えるため、続きも同じ区間の
    /// 始まりの行から取る。ただし、切り出したときに画面にあった行がそのまま残っている部分は、
    /// 二重にならないよう [`Capture::text`] で先頭から除く。
    pub fn begin_continue(&mut self) {
        let mut dedupe = if self.in_alt {
            self.alt.prev.clone()
        } else {
            self.screen_lines()
        };
        // 比べるときは先頭の空行を飛ばすので、こちらも飛ばしておく
        let first = dedupe
            .iter()
            .position(|l| !l.is_empty())
            .unwrap_or(dedupe.len());
        dedupe.drain(..first);
        self.dedupe = dedupe;
        let c = self.parser.callbacks_mut();
        c.clear();
        self.bytes = 0;
        self.alt_blocks.clear();
        self.main_at_alt.clear();
        self.alt.clear_committed();
    }

    fn screen_lines(&self) -> Vec<String> {
        let s = self.screen_part();
        let lines: Vec<String> = s.split('\n').map(|l| l.trim_end().to_string()).collect();
        let end = lines
            .iter()
            .rposition(|l| !l.is_empty())
            .map_or(0, |i| i + 1);
        lines[..end].to_vec()
    }

    /// 区間を始めてから何も出力がないか
    pub fn is_empty(&self) -> bool {
        self.bytes == 0
    }

    /// 途中を省略したか
    pub fn omitted(&self) -> bool {
        self.parser.callbacks().omitted || self.alt.omitted
    }

    /// 区間のテキストの最後の行（プロンプトの判定に使う）と、2 行以上あるか
    pub fn last_line(&self) -> (String, bool) {
        let text = self.text();
        let last = text.rsplit('\n').next().unwrap_or("").to_string();
        (last, text.contains('\n'))
    }

    /// いまの通常画面のうち、区間に入る部分（代替画面の最中は空）
    fn screen_part(&self) -> String {
        let screen = self.parser.screen();
        if screen.alternate_screen() {
            return String::new();
        }
        let c = self.parser.callbacks();
        let last = self.rows - 1;
        if c.skip >= usize::from(self.rows) {
            return String::new();
        }
        let start_col = if c.first_pending {
            c.first_col.min(self.cols)
        } else {
            0
        };
        screen.contents_between(c.skip as u16, start_col, last, self.cols)
    }

    /// 通常画面の内容（流れていった行 + 区間に入る画面の部分）を行にしたもの
    fn main_lines(&self) -> Vec<String> {
        if self.in_alt {
            return self.main_at_alt.clone();
        }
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
        let screen = self.screen_part();
        if !screen.trim().is_empty() {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&screen);
        }
        let mut lines: Vec<String> = out.split('\n').map(|l| l.trim_end().to_string()).collect();
        let end = lines
            .iter()
            .rposition(|l| !l.is_empty())
            .map_or(0, |i| i + 1);
        lines.truncate(end);
        lines
    }

    /// 区間のテキスト。通常画面の内容に、全画面アプリ（claude など）の内容を、入った位置に差し込む。
    /// 行末の空白と前後の空行は除き、続く空行は 1 行にまとめる
    pub fn text(&self) -> String {
        let mut lines = self.main_lines();
        let mut offset = 0;
        for (at, block) in &self.alt_blocks {
            let pos = (at + offset).min(lines.len());
            lines.splice(pos..pos, block.iter().cloned());
            offset += block.len();
        }
        if self.in_alt {
            lines.extend(self.alt.lines());
        }
        // 続きの区間: 切り出したときと同じまま残っている先頭の行は除く
        if !self.dedupe.is_empty() {
            let first = lines.iter().position(|l| !l.is_empty()).unwrap_or(0);
            let same = lines[first..]
                .iter()
                .zip(&self.dedupe)
                .take_while(|(a, b)| a == b)
                .count();
            if same > 0 {
                lines.drain(..first + same);
            }
        }
        collapse_blank_lines(lines)
            .join("\n")
            .trim_matches('\n')
            .to_string()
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

    /// 全画面アプリ（代替画面）の中身は、画面の上へ流れた行も含めて残り、入った位置に入る
    #[test]
    fn alternate_screen_content_is_kept() {
        let mut c = Capture::new(5, 40);
        c.process("before\r\n\x1b[?1049h");
        for i in 0..20 {
            c.process(&format!("full {i}\r\n"));
        }
        // 最中でも見える
        assert!(c.text().starts_with("before\nfull 0\nfull 1\n"));
        assert!(c.text().ends_with("full 19"));
        c.process("\x1b[?1049lafter\r\n");
        let expected: Vec<String> = std::iter::once("before".to_string())
            .chain((0..20).map(|i| format!("full {i}")))
            .chain(std::iter::once("after".to_string()))
            .collect();
        assert_eq!(c.text(), expected.join("\n"));
    }

    /// claude の全画面表示: 下に入力欄があり、会話が上へ流れていく。描き直しは絶対位置
    #[test]
    fn fullscreen_chat_keeps_scrolled_conversation() {
        let mut c = Capture::new(8, 40);
        c.process("$ ");
        c.begin();
        c.process("claude\r\n\x1b[?1049h\x1b[2J");
        let mut convo: Vec<String> = Vec::new();
        for i in 1..=12 {
            convo.push(format!("message {i}"));
            // 会話は上 5 行に、最後の 5 件だけ描く。下 3 行は入力欄
            let mut frame = String::from("\x1b[H\x1b[2J");
            let shown = &convo[convo.len().saturating_sub(5)..];
            for (r, line) in shown.iter().enumerate() {
                frame.push_str(&format!("\x1b[{};1H{line}", r + 1));
            }
            frame.push_str("\x1b[6;1H────────\x1b[7;1H> 入力\x1b[8;1H-- INSERT --");
            c.process(&frame);
        }
        let t = c.text();
        for i in 1..=12 {
            assert_eq!(
                t.matches(&format!("message {i}\n")).count()
                    + t.matches(&format!("message {i}\r")).count(),
                1,
                "message {i}: {t}"
            );
        }
        assert!(t.starts_with("claude\nmessage 1\n"));
        // 終わると通常画面に戻るが、会話は残る
        c.process("\x1b[?1049lResume this session\r\n$ ");
        let t = c.text();
        assert!(t.contains("message 1\n"));
        assert!(t.contains("message 12\n"));
        assert!(t.ends_with("Resume this session\n$"));
    }

    /// 全画面アプリの最中に切り出した後の続きは、変わった行からになる（先頭が空行の画面でも）
    #[test]
    fn fullscreen_continue_after_cut() {
        let mut c = Capture::new(6, 40);
        c.begin();
        c.process("\x1b[?1049h\x1b[2;1H> 質問\x1b[3;1H● 回答\x1b[5;1H> 入力");
        assert_eq!(c.text(), "> 質問\n● 回答\n\n> 入力");
        c.begin_continue();
        c.process("\x1b[5;1H\x1b[K> /exit");
        assert_eq!(c.text(), "> /exit");
    }

    #[test]
    fn find_shift_detects_scroll() {
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let prev = v(&["a", "b", "c", "d", "", "> box"]);
        assert_eq!(
            AltTracker::find_shift(&prev, &v(&["c", "d", "e", "f", "", "> box"])),
            Some(2)
        );
        assert_eq!(
            AltTracker::find_shift(&prev, &v(&["a", "b", "c", "d", "", "> typing"])),
            Some(0)
        );
        // 関係のない画面に変わった
        assert_eq!(AltTracker::find_shift(&prev, &v(&["x", "y", "z"])), None);
    }

    /// 一度に画面より多く流れて位置が合わないときは、前の画面の内容（下の入力欄を除く）を残す
    #[test]
    fn replaced_screen_keeps_previous_body() {
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let mut t = AltTracker::default();
        t.observe(
            v(&["> 質問", "", "● 考え中", "", "> 入力", "-- status --"]),
            1.0,
        );
        // すぐに入れ替わった画面は残さない
        t.observe(v(&["ロゴ 1", "", "", "", "> 入力", "-- status --"]), 1.1);
        assert!(t.committed.is_empty());
        t.observe(
            v(&["> 質問", "", "● 考え中", "", "> 入力", "-- status --"]),
            1.2,
        );
        t.observe(
            v(&[
                "回答 1 行目",
                "回答 2 行目",
                "回答 3 行目",
                "",
                "> 入力",
                "-- status --",
            ]),
            5.0,
        );
        assert_eq!(
            t.lines(),
            v(&[
                "> 質問",
                "",
                "● 考え中",
                "回答 1 行目",
                "回答 2 行目",
                "回答 3 行目",
                "",
                "> 入力",
                "-- status --"
            ])
        );
    }

    #[test]
    fn blank_runs_are_collapsed() {
        let mut c = Capture::new(24, 40);
        c.process("a\r\n\r\n\r\n\r\n\r\nb\r\n\r\nc");
        assert_eq!(c.text(), "a\n\nb\n\nc");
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

    // ---- 区間の始まり ----

    /// 区間はカーソルの位置から始まる。前の行とプロンプトは入らない
    #[test]
    fn begin_starts_at_cursor() {
        let mut c = Capture::new(24, 80);
        c.process("old output\r\nPS C:\\> ");
        c.begin();
        assert!(c.is_empty());
        c.process("Get-Date\r\n2026年12月1日\r\n");
        assert!(!c.is_empty());
        assert_eq!(c.text(), "Get-Date\n2026年12月1日");
    }

    /// 区間の始まりの行が画面の上へ流れても、プロンプトは除き、それより前の行は入らない
    #[test]
    fn begin_then_scroll_skips_earlier_rows() {
        let mut c = Capture::new(4, 40);
        c.process("before 1\r\nbefore 2\r\n$ ");
        c.begin();
        c.process("ls\r\n");
        for i in 1..=6 {
            c.process(&format!("file{i}\r\n"));
        }
        assert_eq!(c.text(), "ls\nfile1\nfile2\nfile3\nfile4\nfile5\nfile6");
    }

    /// 全角のプロンプトの後から始まる行
    #[test]
    fn begin_after_wide_prompt_then_scroll() {
        let mut c = Capture::new(3, 40);
        c.process("作業> ");
        c.begin();
        c.process("echo あ\r\nあ\r\n1\r\n2\r\n3\r\n");
        assert_eq!(c.text(), "echo あ\nあ\n1\n2\n3");
    }

    /// ConPTY のように、絶対位置と桁送りで文字を置く出力も、画面どおりになる
    #[test]
    fn absolute_positioning_like_conpty() {
        let mut c = Capture::new(10, 40);
        c.process("\x1b[HPS C:\\> \x1b[1;8Hclaude\r\n");
        c.begin();
        c.process("\x1b[3;2HAccessing\x1b[1Cworkspace:\x1b[5;2HQuick\x1b[1Csafety\x1b[1Ccheck");
        assert_eq!(c.text(), " Accessing workspace:\n\n Quick safety check");
    }

    /// 続きの区間は、切り出したときの画面と同じ先頭の行を除き、新しい内容だけになる
    #[test]
    fn continue_skips_unchanged_lines() {
        let mut c = Capture::new(5, 40);
        c.process("$ ");
        c.begin();
        c.process("claude\r\n> 1 回目\r\n");
        assert_eq!(c.text(), "claude\n> 1 回目");
        c.begin_continue();
        assert_eq!(c.text(), "");
        c.process("> 2 回目\r\n");
        assert_eq!(c.text(), "> 2 回目");
        // 流れていっても同じ
        for i in 3..=6 {
            c.process(&format!("> {i} 回目\r\n"));
        }
        assert_eq!(c.text(), "> 2 回目\n> 3 回目\n> 4 回目\n> 5 回目\n> 6 回目");
    }

    /// 続きの区間で、カーソルより上が描き直されたら、その行は新しい内容として入る
    #[test]
    fn continue_includes_redrawn_lines_above_cursor() {
        let mut c = Capture::new(6, 40);
        c.begin();
        c.process("● 考え中\r\n> 入力\r\n");
        c.begin_continue();
        c.process("\x1b[2A\x1b[2K● 回答です\r\n\x1b[2K> 入力\r\n");
        assert_eq!(c.text(), "● 回答です\n> 入力");
    }

    /// 縦が縮んで上へ押し出された行も、区間より前なら入らない
    #[test]
    fn shrinking_height_respects_begin() {
        let mut c = Capture::new(6, 40);
        c.process("x1\r\nx2\r\nx3\r\n$ ");
        c.begin();
        c.process("cmd\r\nout\r\n");
        c.resize(3, 40);
        assert_eq!(c.text(), "cmd\nout");
    }
}
