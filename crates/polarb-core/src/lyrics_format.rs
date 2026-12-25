//! Parsers for the timed lyric formats returned by the providers:
//! Apple Music TTML (line and word timing) and QQ Music QRC (word timing).

use crate::lrc::fill_timings;
use crate::model::{LyricLine, LyricWord, LyricsDoc};

fn xml_unescape(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        let Some(end) = tail.find(';').filter(|end| *end <= 10) else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let entity = &tail[1..end];
        let replacement = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                u32::from_str_radix(&entity[2..], 16).ok().and_then(char::from_u32)
            }
            _ if entity.starts_with('#') => entity[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        match replacement {
            Some(ch) => {
                out.push(ch);
                rest = &tail[end + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn parse_attrs(tag: &str) -> Vec<(String, String)> {
    let chars: Vec<char> = tag.chars().collect();
    let mut attrs = Vec::new();
    let mut i = 0usize;
    // Skip the tag name.
    while i < chars.len() && !chars[i].is_whitespace() && chars[i] != '/' && chars[i] != '>' {
        i += 1;
    }
    while i < chars.len() {
        while i < chars.len() && (chars[i].is_whitespace() || chars[i] == '/') {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        let name_start = i;
        while i < chars.len() && !chars[i].is_whitespace() && chars[i] != '=' && chars[i] != '/' {
            i += 1;
        }
        let name: String = chars[name_start..i].iter().collect();
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() || chars[i] != '=' {
            if name.is_empty() {
                i += 1;
            }
            continue;
        }
        i += 1;
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        let quote = chars[i];
        let value = if quote == '"' || quote == '\'' {
            i += 1;
            let value_start = i;
            while i < chars.len() && chars[i] != quote {
                i += 1;
            }
            let value: String = chars[value_start..i].iter().collect();
            if i < chars.len() {
                i += 1;
            }
            value
        } else {
            let value_start = i;
            while i < chars.len() && !chars[i].is_whitespace() && chars[i] != '/' {
                i += 1;
            }
            chars[value_start..i].iter().collect()
        };
        if !name.is_empty() {
            attrs.push((name, xml_unescape(&value)));
        }
    }
    attrs
}

fn attr<'a>(attrs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(name, _)| name == key || name.ends_with(&format!(":{key}")))
        .map(|(_, value)| value.as_str())
}

/// Parse a TTML clock value: `hh:mm:ss.mmm`, `mm:ss.mmm`, `ss.mmm` or `12.5s`.
pub fn parse_clock(value: &str) -> Option<u64> {
    let raw = value.trim().trim_end_matches('s').trim();
    if raw.is_empty() {
        return None;
    }
    let normalized = raw.replace(',', ".");
    let parts: Vec<&str> = normalized.split(':').collect();
    let seconds = match parts.len() {
        1 => parts[0].parse::<f64>().ok()?,
        2 => {
            let minutes: f64 = parts[0].trim().parse().ok()?;
            let secs: f64 = parts[1].trim().parse().ok()?;
            minutes * 60.0 + secs
        }
        3 => {
            let hours: f64 = parts[0].trim().parse().ok()?;
            let minutes: f64 = parts[1].trim().parse().ok()?;
            let secs: f64 = parts[2].trim().parse().ok()?;
            hours * 3600.0 + minutes * 60.0 + secs
        }
        _ => return None,
    };
    if !seconds.is_finite() || seconds < 0.0 {
        return None;
    }
    Some((seconds * 1000.0).round() as u64)
}

struct PendingWord {
    start_ms: Option<u64>,
    end_ms: Option<u64>,
    text: String,
}

struct LineBuilder {
    start: Option<u64>,
    end: Option<u64>,
    words: Vec<LyricWord>,
    outside: String,
    stack: Vec<Option<PendingWord>>,
}

impl LineBuilder {
    fn new(attrs: &[(String, String)]) -> Self {
        Self {
            start: attr(attrs, "begin").and_then(parse_clock),
            end: attr(attrs, "end").and_then(parse_clock),
            words: Vec::new(),
            outside: String::new(),
            stack: Vec::new(),
        }
    }

    fn push_space(&mut self) {
        if let Some(word) = self.words.last_mut() {
            if !word.text.ends_with(' ') {
                word.text.push(' ');
            }
        } else {
            self.outside.push(' ');
        }
    }

    fn text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if let Some(Some(word)) = self.stack.last_mut() {
            word.text.push_str(text);
            return;
        }
        if self.stack.is_empty() {
            if text.trim().is_empty() {
                self.push_space();
            } else {
                self.outside.push_str(text);
            }
            return;
        }
        // Inside an untimed group span (e.g. background vocals): whitespace
        // separates the timed words collected inside it.
        if text.trim().is_empty() {
            self.words.last_mut().map(|word| {
                if !word.text.ends_with(' ') {
                    word.text.push(' ');
                }
            });
        } else {
            self.outside.push_str(text);
        }
    }

    fn open_span(&mut self, attrs: &[(String, String)]) {
        let start = attr(attrs, "begin").and_then(parse_clock);
        let end = attr(attrs, "end").and_then(parse_clock);
        if start.is_some() || end.is_some() {
            self.stack.push(Some(PendingWord {
                start_ms: start,
                end_ms: end,
                text: String::new(),
            }));
        } else {
            self.stack.push(None);
        }
    }

    fn close_span(&mut self) {
        match self.stack.pop() {
            Some(Some(mut word)) => {
                let trailing_space = word.text.ends_with(' ');
                let text = word.text.trim().to_string();
                if !text.is_empty() {
                    // Keep a trailing space when words are directly adjacent so
                    // the line reads naturally when rendered word by word.
                    word.text = if trailing_space { format!("{text} ") } else { text };
                    self.words.push(LyricWord {
                        start_ms: word.start_ms,
                        end_ms: word.end_ms,
                        text: word.text,
                    });
                }
            }
            _ => {}
        }
    }

    fn finish(mut self) -> Option<LyricLine> {
        while let Some(item) = self.stack.pop() {
            if let Some(mut word) = item {
                let text = word.text.trim().to_string();
                if !text.is_empty() {
                    word.text = text;
                    self.words.push(LyricWord {
                        start_ms: word.start_ms,
                        end_ms: word.end_ms,
                        text: word.text,
                    });
                }
            }
        }
        if let Some(last) = self.words.last_mut() {
            last.text = last.text.trim_end().to_string();
        }
        let timed_words: Vec<LyricWord> = self
            .words
            .into_iter()
            .filter(|word| !word.text.is_empty())
            .collect();
        let text = if !timed_words.is_empty() {
            timed_words
                .iter()
                .map(|word| word.text.as_str())
                .collect::<String>()
                .trim()
                .to_string()
        } else {
            self.outside.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        if text.is_empty() && timed_words.is_empty() {
            return None;
        }
        let start = self.start.or_else(|| timed_words.iter().find_map(|word| word.start_ms));
        if start.is_none() && timed_words.is_empty() {
            return Some(LyricLine {
                text,
                ..Default::default()
            });
        }
        Some(LyricLine {
            time_ms: start,
            end_ms: self.end,
            text,
            words: timed_words,
            ..Default::default()
        })
    }
}

fn find_ci(haystack: &str, lower: &str, from: usize, needle: &str) -> Option<usize> {
    if from >= haystack.len() {
        return None;
    }
    lower[from..].find(needle).map(|pos| pos + from)
}

/// Parse Apple Music style TTML into lines with optional word timings.
pub fn parse_ttml(input: &str, track_key: &str, source: &str) -> Option<LyricsDoc> {
    if !input.contains("<tt") && !input.contains("<body") && !input.contains("<p ") {
        return None;
    }
    let lower = input.to_ascii_lowercase();
    let mut lines: Vec<LyricLine> = Vec::new();
    let mut cursor = 0usize;
    while let Some(start) = find_ci(input, &lower, cursor, "<p") {
        let after = lower.as_bytes().get(start + 2).copied().unwrap_or(0);
        if !(after == b' ' || after == b'>' || after == b'\t' || after == b'\n' || after == b'\r' || after == b'/') {
            cursor = start + 2;
            continue;
        }
        let Some(tag_end_rel) = input[start..].find('>') else { break };
        let tag_end = start + tag_end_rel;
        let tag = &input[start + 1..tag_end];
        if tag.trim_end().ends_with('/') {
            cursor = tag_end + 1;
            continue;
        }
        let close = find_ci(input, &lower, tag_end + 1, "</p>").unwrap_or(input.len());
        let inner = &input[tag_end + 1..close];
        let attrs = parse_attrs(tag);
        let mut builder = LineBuilder::new(&attrs);
        let chars: Vec<char> = inner.chars().collect();
        let mut i = 0usize;
        while i < chars.len() {
            if chars[i] == '<' {
                if let Some(rel) = chars[i + 1..].iter().position(|&c| c == '>') {
                    let inner_tag: String = chars[i + 1..i + 1 + rel].iter().collect();
                    let trimmed = inner_tag.trim();
                    let tag_lower = trimmed.to_ascii_lowercase();
                    if tag_lower.starts_with("span") {
                        let self_closing = trimmed.ends_with('/');
                        if !self_closing {
                            let attrs = parse_attrs(trimmed);
                            builder.open_span(&attrs);
                        }
                    } else if tag_lower.starts_with("/span") {
                        builder.close_span();
                    } else if tag_lower.starts_with("br") {
                        builder.push_space();
                    }
                    i = i + rel + 2;
                    continue;
                }
            }
            let mut chunk = String::new();
            while i < chars.len() && chars[i] != '<' {
                chunk.push(chars[i]);
                i += 1;
            }
            if !chunk.is_empty() {
                builder.text(&xml_unescape(&chunk));
            }
        }
        if let Some(line) = builder.finish() {
            lines.push(line);
        }
        cursor = close + 4;
        if cursor >= input.len() {
            break;
        }
    }
    if lines.is_empty() {
        return None;
    }
    let synced = lines.iter().any(|line| line.time_ms.is_some());
    if synced {
        lines.sort_by_key(|line| line.time_ms.unwrap_or(u64::MAX));
        fill_timings(&mut lines, None);
    }
    Some(LyricsDoc {
        track_key: track_key.to_string(),
        source: source.to_string(),
        synced,
        instrumental: false,
        lines,
        fetched_at: crate::util::now_unix(),
    })
}

fn is_credit_line(text: &str) -> bool {
    let lower = text.to_lowercase();
    let markers = [
        "lyrics by",
        "composed by",
        "produced by",
        "written by",
        "arranged by",
        "mixed by",
        "mastered by",
        "作词",
        "作曲",
        "编曲",
        "制作人",
        "词：",
        "曲：",
    ];
    markers.iter().any(|marker| lower.contains(marker))
}

/// Extract the `LyricContent` attribute from a QQ Music QRC payload.
fn qrc_content(xml: &str) -> Option<&str> {
    let key = "LyricContent=\"";
    if let Some(start) = xml.find(key) {
        let rest = &xml[start + key.len()..];
        let end = rest.rfind("\"/>").or_else(|| rest.rfind("\"")).unwrap_or(rest.len());
        return Some(&rest[..end]);
    }
    // Some payloads are already raw QRC text.
    if xml.lines().any(|line| parse_qrc_head(line).is_some()) {
        return Some(xml);
    }
    None
}

fn parse_qrc_head(line: &str) -> Option<(u64, u64)> {
    let trimmed = line.trim();
    if !trimmed.starts_with('[') {
        return None;
    }
    let close = trimmed.find(']')?;
    let head = &trimmed[1..close];
    let (start, duration) = head.split_once(',')?;
    let start: u64 = start.trim().parse().ok()?;
    let duration: u64 = duration.trim().parse().ok()?;
    Some((start, duration))
}

/// Parse QQ Music QRC (Portato / BetterLyrics) into word-timed lines.
pub fn parse_qrc(xml: &str, track_key: &str, source: &str) -> Option<LyricsDoc> {
    let content = qrc_content(xml)?;
    let mut lines: Vec<LyricLine> = Vec::new();
    let mut leading = true;
    for raw in content.lines() {
        let line = raw.trim();
        let Some((start_ms, duration_ms)) = parse_qrc_head(line) else { continue };
        let close = line.find(']')?;
        let body = &line[close + 1..];
        let mut words: Vec<LyricWord> = Vec::new();
        let chars: Vec<char> = body.chars().collect();
        let mut i = 0usize;
        let mut segment_start = 0usize;
        while i < chars.len() {
            if chars[i] == '(' {
                if let Some(rel) = chars[i + 1..].iter().position(|&c| c == ')') {
                    let inside: String = chars[i + 1..i + 1 + rel].iter().collect();
                    if let Some((ws, wd)) = inside.split_once(',') {
                        if let (Ok(ws), Ok(wd)) = (ws.trim().parse::<u64>(), wd.trim().parse::<u64>()) {
                            let text: String = chars[segment_start..i].iter().collect();
                            if !text.is_empty() {
                                words.push(LyricWord {
                                    start_ms: Some(ws),
                                    end_ms: Some(ws + wd),
                                    text,
                                });
                            }
                            i = i + rel + 2;
                            segment_start = i;
                            continue;
                        }
                    }
                }
            }
            i += 1;
        }
        if !words.is_empty() {
            if let Some(last) = words.last_mut() {
                last.text = last.text.trim_end().to_string();
            }
            let text: String = words.iter().map(|word| word.text.as_str()).collect::<String>().trim().to_string();
            if text.is_empty() {
                continue;
            }
            if leading && lines.len() < 8 && is_credit_line(&text) {
                continue;
            }
            leading = false;
            lines.push(LyricLine {
                time_ms: Some(start_ms),
                end_ms: Some(start_ms + duration_ms),
                text,
                words,
                ..Default::default()
            });
        } else {
            let text = xml_unescape(body).trim().to_string();
            if text.is_empty() {
                continue;
            }
            if leading && lines.len() < 8 && is_credit_line(&text) {
                continue;
            }
            leading = false;
            lines.push(LyricLine {
                time_ms: Some(start_ms),
                end_ms: Some(start_ms + duration_ms),
                text,
                ..Default::default()
            });
        }
    }
    if lines.is_empty() {
        return None;
    }
    fill_timings(&mut lines, None);
    Some(LyricsDoc {
        track_key: track_key.to_string(),
        source: source.to_string(),
        synced: true,
        instrumental: false,
        lines,
        fetched_at: crate::util::now_unix(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TTML: &str = r#"<tt xmlns="http://www.w3.org/ns/ttml" itunes:timing="Word"><body><div>
<p begin="27.395" end="28.960"><span begin="27.395" end="27.549">I</span> <span begin="27.549" end="27.740">been</span> <span begin="27.740" end="28.077">tryna</span> <span begin="28.077" end="28.960">call</span></p>
<p begin="0:30.189" end="0:32.529"><span begin="0:30.189" end="0:30.396">I&#39;ve</span> <span begin="0:30.396" end="0:30.642">been</span> <span ttm:role="x-bg"><span begin="0:30.642" end="0:30.799">(ooh</span> <span begin="0:30.799" end="0:30.984">ooh)</span></span></p>
<p begin="33.0" end="35.0">Plain line</p>
</div></body></tt>"#;

    #[test]
    fn parses_ttml_word_timing() {
        let doc = parse_ttml(TTML, "yt:test", "Test").unwrap();
        assert!(doc.synced);
        assert_eq!(doc.lines.len(), 3);
        assert_eq!(doc.lines[0].time_ms, Some(27_395));
        assert_eq!(doc.lines[0].text, "I been tryna call");
        assert_eq!(doc.lines[0].words.len(), 4);
        assert_eq!(doc.lines[0].words[0].end_ms, Some(27_549));
        assert_eq!(doc.lines[1].time_ms, Some(30_189));
        assert_eq!(doc.lines[1].text, "I've been (ooh ooh)");
        assert_eq!(doc.lines[1].words.len(), 4);
        assert_eq!(doc.lines[2].text, "Plain line");
        assert!(doc.lines[2].words.is_empty());
    }

    #[test]
    fn parses_qrc_words() {
        let qrc = "<?xml version=\"1.0\"?><QrcInfos><LyricInfo><Lyric_1 LyricContent=\"[ti:Test]\n[by:]\n[0,1756]Blinding (0,439)Lights - (439,439)The (878,439)Weeknd(1317,439)\n[1757,4829]Hello (1757,1000)world(2757,1000)\n\"/></LyricInfo></QrcInfos>";
        let doc = parse_qrc(qrc, "yt:q", "Portato").unwrap();
        assert_eq!(doc.lines.len(), 2);
        assert_eq!(doc.lines[0].text, "Blinding Lights - The Weeknd");
        assert_eq!(doc.lines[0].words.len(), 4);
        assert_eq!(doc.lines[0].words[0].start_ms, Some(0));
        assert_eq!(doc.lines[0].words[1].start_ms, Some(439));
        assert_eq!(doc.lines[1].time_ms, Some(1757));
        assert_eq!(doc.lines[1].words[1].text, "world");
    }

    #[test]
    fn parses_clocks() {
        assert_eq!(parse_clock("27.395"), Some(27_395));
        assert_eq!(parse_clock("0:30.189"), Some(30_189));
        assert_eq!(parse_clock("1:02:03.5"), Some(3_723_500));
        assert_eq!(parse_clock("12,5s"), Some(12_500));
        assert_eq!(parse_clock("nope"), None);
    }
}
