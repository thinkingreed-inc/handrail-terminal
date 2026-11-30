//! asciicast v2 形式のログの読み書き。
//!
//! 1 行目がヘッダー（JSON オブジェクト）、2 行目以降がイベント `[秒, "種類", データ]`。
//! 種類は `o`（出力）・`r`（リサイズ、"列x行"）・`m`（マーカー、JSON 文字列）を使う。
//! キー入力（`i`）は書かない（パスワード等を残さないため）。

use std::io::{self, Write};

use serde_json::{json, Value};

/// ログのヘッダー
#[derive(Debug, Clone)]
pub struct Header {
    pub width: u16,
    pub height: u16,
    /// 開始時刻（UNIX 秒）
    pub timestamp: i64,
    pub shell: String,
    /// `x-handrail` に入れる付加情報
    pub extra: Value,
}

impl Header {
    pub fn to_json(&self) -> Value {
        json!({
            "version": 2,
            "width": self.width,
            "height": self.height,
            "timestamp": self.timestamp,
            "env": { "SHELL": self.shell, "TERM": "xterm-256color" },
            "x-handrail": self.extra,
        })
    }
}

/// 秒を小数第 3 位（ミリ秒）までに丸める
fn round_ms(t: f64) -> f64 {
    (t.max(0.0) * 1000.0).round() / 1000.0
}

/// asciicast を 1 行ずつ書く。時刻は呼び出し側が渡す（テストしやすくするため）
pub struct Writer<W: Write> {
    w: W,
}

impl<W: Write> Writer<W> {
    pub fn new(mut w: W, header: &Header) -> io::Result<Self> {
        writeln!(w, "{}", header.to_json())?;
        Ok(Self { w })
    }

    fn event(&mut self, t: f64, kind: &str, data: &str) -> io::Result<()> {
        let line = Value::Array(vec![json!(round_ms(t)), json!(kind), json!(data)]);
        writeln!(self.w, "{line}")
    }

    pub fn output(&mut self, t: f64, data: &str) -> io::Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        self.event(t, "o", data)
    }

    pub fn resize(&mut self, t: f64, cols: u16, rows: u16) -> io::Result<()> {
        self.event(t, "r", &format!("{cols}x{rows}"))
    }

    pub fn marker(&mut self, t: f64, marker: &Value) -> io::Result<()> {
        self.event(t, "m", &marker.to_string())
    }

    pub fn flush(&mut self) -> io::Result<()> {
        self.w.flush()
    }

    pub fn into_inner(self) -> W {
        self.w
    }
}

/// 読み込んだイベント
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Output {
        t: f64,
        data: String,
    },
    Resize {
        t: f64,
        cols: u16,
        rows: u16,
    },
    Marker {
        t: f64,
        value: Value,
    },
    /// 知らない種類（`i` など）。読み飛ばす
    Other {
        t: f64,
    },
}

impl Event {
    pub fn time(&self) -> f64 {
        match self {
            Event::Output { t, .. }
            | Event::Resize { t, .. }
            | Event::Marker { t, .. }
            | Event::Other { t } => *t,
        }
    }
}

fn parse_event(line: &str) -> Option<Event> {
    let v: Value = serde_json::from_str(line).ok()?;
    let arr = v.as_array()?;
    if arr.len() < 3 {
        return None;
    }
    let t = arr[0].as_f64()?;
    let kind = arr[1].as_str()?;
    let data = arr[2].as_str()?;
    Some(match kind {
        "o" => Event::Output {
            t,
            data: data.to_string(),
        },
        "r" => {
            let (c, r) = data.split_once('x')?;
            Event::Resize {
                t,
                cols: c.parse().ok()?,
                rows: r.parse().ok()?,
            }
        }
        "m" => Event::Marker {
            t,
            value: serde_json::from_str(data).unwrap_or(Value::String(data.to_string())),
        },
        _ => Event::Other { t },
    })
}

/// ログ全体を読む。壊れた行は読み飛ばす
pub fn parse(content: &str) -> Option<(Value, Vec<Event>)> {
    let mut lines = content.lines();
    let header: Value = serde_json::from_str(lines.next()?).ok()?;
    if !header.is_object() {
        return None;
    }
    let events = lines
        .filter(|l| !l.trim().is_empty())
        .filter_map(parse_event)
        .collect();
    Some((header, events))
}

/// 異常終了で末尾が壊れたログを直す。
/// ヘッダーと、先頭から連続して読める行だけを残す（途中で書きかけになった最後の行を落とす）。
/// 戻り値は（直した内容, 残したイベントの数）。ヘッダーが読めなければ None
pub fn repair(content: &str) -> Option<(String, usize)> {
    let mut lines = content.split('\n');
    let header_line = lines.next()?;
    let header: Value = serde_json::from_str(header_line).ok()?;
    if !header.is_object() {
        return None;
    }
    let mut out = String::with_capacity(content.len());
    out.push_str(header_line);
    out.push('\n');
    let mut count = 0;
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if parse_event(line).is_none() {
            break;
        }
        out.push_str(line);
        out.push('\n');
        count += 1;
    }
    Some((out, count))
}

/// 出力イベントのデータだけを変換する（送信前のマスキング用）
pub fn map_output(content: &str, mut f: impl FnMut(&str) -> String) -> String {
    let mut out = String::with_capacity(content.len());
    for (i, line) in content.lines().enumerate() {
        if i == 0 {
            out.push_str(line);
            out.push('\n');
            continue;
        }
        match parse_event(line) {
            Some(Event::Output { t, data }) => {
                let v = Value::Array(vec![json!(t), json!("o"), json!(f(&data))]);
                out.push_str(&v.to_string());
            }
            Some(Event::Marker { t, value }) => {
                // マーカーにもコマンド文字列が入ることがある
                let s = f(&value.to_string());
                let v = Value::Array(vec![json!(t), json!("m"), json!(s)]);
                out.push_str(&v.to_string());
            }
            _ => out.push_str(line),
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header() -> Header {
        Header {
            width: 80,
            height: 24,
            timestamp: 1_764_465_302,
            shell: "bash".into(),
            extra: json!({"sessionId":"s1"}),
        }
    }

    fn write_sample() -> String {
        let mut w = Writer::new(Vec::new(), &header()).unwrap();
        w.output(0.0123, "web01$ ").unwrap();
        w.marker(3.4104, &json!({"type":"step-start","order":2}))
            .unwrap();
        w.output(3.411, "ls\r\n\"quoted\"\n").unwrap();
        w.resize(9.8, 140, 40).unwrap();
        w.output(10.0, "").unwrap(); // 空の出力は書かない
        String::from_utf8(w.into_inner()).unwrap()
    }

    #[test]
    fn header_is_asciicast_v2() {
        let s = write_sample();
        let first: Value = serde_json::from_str(s.lines().next().unwrap()).unwrap();
        assert_eq!(first["version"], 2);
        assert_eq!(first["width"], 80);
        assert_eq!(first["x-handrail"]["sessionId"], "s1");
    }

    #[test]
    fn roundtrip_events() {
        let s = write_sample();
        let (_, events) = parse(&s).unwrap();
        assert_eq!(events.len(), 4);
        assert_eq!(
            events[0],
            Event::Output {
                t: 0.012,
                data: "web01$ ".into()
            }
        );
        assert_eq!(
            events[1],
            Event::Marker {
                t: 3.41,
                value: json!({"type":"step-start","order":2})
            }
        );
        assert_eq!(
            events[2],
            Event::Output {
                t: 3.411,
                data: "ls\r\n\"quoted\"\n".into()
            }
        );
        assert_eq!(
            events[3],
            Event::Resize {
                t: 9.8,
                cols: 140,
                rows: 40
            }
        );
    }

    #[test]
    fn never_writes_input_events() {
        let s = write_sample();
        assert!(!s.contains("\"i\""));
    }

    #[test]
    fn repair_drops_truncated_tail() {
        let mut s = write_sample();
        s.push_str("[11.0, \"o\", \"half");
        let (fixed, n) = repair(&s).unwrap();
        assert_eq!(n, 4);
        assert!(fixed.ends_with('\n'));
        assert!(!fixed.contains("half"));
        assert_eq!(parse(&fixed).unwrap().1.len(), 4);
    }

    #[test]
    fn repair_stops_at_first_broken_line() {
        let s = format!(
            "{}\n[1.0,\"o\",\"a\"]\nGARBAGE\n[2.0,\"o\",\"b\"]\n",
            header().to_json()
        );
        let (fixed, n) = repair(&s).unwrap();
        assert_eq!(n, 1);
        assert!(!fixed.contains("\"b\""));
    }

    #[test]
    fn repair_rejects_broken_header() {
        assert!(repair("{not json\n[1,\"o\",\"a\"]").is_none());
        assert!(repair("").is_none());
    }

    #[test]
    fn map_output_rewrites_output_and_markers_only() {
        let s = write_sample();
        let mapped = map_output(&s, |d| d.replace("web01", "***").replace("step-start", "X"));
        let (h, events) = parse(&mapped).unwrap();
        assert_eq!(h["x-handrail"]["sessionId"], "s1");
        assert_eq!(
            events[0],
            Event::Output {
                t: 0.012,
                data: "***$ ".into()
            }
        );
        assert_eq!(
            events[1],
            Event::Marker {
                t: 3.41,
                value: json!({"type":"X","order":2})
            }
        );
        assert_eq!(
            events[3],
            Event::Resize {
                t: 9.8,
                cols: 140,
                rows: 40
            }
        );
    }

    #[test]
    fn negative_time_is_clamped() {
        let mut w = Writer::new(Vec::new(), &header()).unwrap();
        w.output(-1.0, "a").unwrap();
        let s = String::from_utf8(w.into_inner()).unwrap();
        assert_eq!(parse(&s).unwrap().1[0].time(), 0.0);
    }
}
