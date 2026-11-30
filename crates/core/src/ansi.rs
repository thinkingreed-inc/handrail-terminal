//! 端末の出力から制御シーケンスを取り除き、人が読めるテキストにする。
//!
//! 本体の `Step.result` に入れたり全文検索したりするための簡易版。
//! カーソル移動による上書きは再現しないが、`\r` による行の上書き（進捗表示）と
//! バックスペースは反映する。

/// ANSI のエスケープシーケンス（CSI・OSC・その他 2 文字のもの）と BEL を除き、
/// `\r` と `\x08` を反映したテキストを返す。改行は `\n` にそろえる。
pub fn strip(input: &str) -> String {
    let mut plain = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                // CSI: ESC [ … 終端（0x40〜0x7e）
                Some('[') => {
                    for n in chars.by_ref() {
                        if ('\x40'..='\x7e').contains(&n) {
                            break;
                        }
                    }
                }
                // OSC / DCS / APC / PM / SOS: BEL か ST（ESC \）で終わる
                Some(']') | Some('P') | Some('_') | Some('^') | Some('X') => {
                    while let Some(n) = chars.next() {
                        if n == '\x07' {
                            break;
                        }
                        if n == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                // 文字集合の指定など、もう 1 文字続くもの
                Some('(') | Some(')') | Some('*') | Some('+') | Some('#') | Some('%') => {
                    chars.next();
                }
                _ => {}
            },
            // C1 の CSI
            '\u{9b}' => {
                for n in chars.by_ref() {
                    if ('\x40'..='\x7e').contains(&n) {
                        break;
                    }
                }
            }
            '\x07' | '\x00' | '\x0e' | '\x0f' => {}
            _ => plain.push(c),
        }
    }
    apply_line_edits(&plain)
}

/// `\r\n` を改行にし、行内の単独の `\r`（行頭へ戻って上書き）とバックスペースを反映する
fn apply_line_edits(s: &str) -> String {
    let normalized = s.replace("\r\n", "\n");
    let mut out = String::with_capacity(normalized.len());
    for (i, line) in normalized.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let mut buf: Vec<char> = Vec::new();
        let mut col = 0usize;
        for c in line.chars() {
            match c {
                '\r' => col = 0,
                '\x08' => col = col.saturating_sub(1),
                _ => {
                    if col < buf.len() {
                        buf[col] = c;
                    } else {
                        buf.push(c);
                    }
                    col += 1;
                }
            }
        }
        out.extend(buf.iter());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_color_codes() {
        assert_eq!(strip("\x1b[1;31merror\x1b[0m: x"), "error: x");
    }

    #[test]
    fn removes_osc_with_bel_and_st() {
        assert_eq!(strip("a\x1b]0;title\x07b\x1b]133;A\x1b\\c"), "abc");
    }

    #[test]
    fn crlf_becomes_lf() {
        assert_eq!(strip("a\r\nb\r\n"), "a\nb\n");
    }

    #[test]
    fn carriage_return_overwrites_line() {
        assert_eq!(strip("10%\r50%\r100%\n"), "100%\n");
        // 短い文字列で上書きした場合は残りが見える（端末と同じ）
        assert_eq!(strip("abcdef\rxy"), "xycdef");
    }

    #[test]
    fn backspace_moves_left() {
        assert_eq!(strip("ab\x08c"), "ac");
        assert_eq!(strip("\x08a"), "a");
    }

    #[test]
    fn keeps_multibyte_text() {
        assert_eq!(strip("\x1b[32m完了しました\x1b[0m"), "完了しました");
    }

    #[test]
    fn unterminated_sequences_do_not_panic() {
        assert_eq!(strip("a\x1b["), "a");
        assert_eq!(strip("a\x1b]133;"), "a");
        assert_eq!(strip("a\x1b"), "a");
    }

    #[test]
    fn charset_selection_is_removed() {
        assert_eq!(strip("\x1b(Bok"), "ok");
    }
}
