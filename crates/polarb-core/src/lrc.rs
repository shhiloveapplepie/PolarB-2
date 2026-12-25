//! LRC parsing and synced-line lookup, including enhanced `<mm:ss.xx>` word
//! timestamps used by karaoke-style providers.

use crate::model::{LyricLine, LyricWord, LyricsDoc};

pub(crate) fn parse_timestamp(tag: &str) -> Option<u64> {
    let tag = tag.trim();
    let parts: Vec<&str> = tag.split(':').collect();
    if parts.len() < 2 {
        return None;
    }
    let minutes: u64 = parts[0].trim().parse().ok()?;
    let seconds_part = parts[1].trim();
    let (seconds, fraction) = if let Some((sec, frac)) = seconds_part.split_once('.') {
        (sec, Some(frac))
    } else if let Some((sec, frac)) = seconds_part.split_once(',') {
        (sec, Some(frac))
    } else if parts.len() >= 3 {
        (seconds_part, Some(parts[2].trim()))
    } else {
        (seconds_part, None)
    };
    let seconds: u64 = seconds.trim().parse().ok()?;
    let millis = match fraction {
        Some(frac) => {
            let digits: String = frac.chars().filter(|c| c.is_ascii_digit()).collect();
            match digits.len() {
                0 => 0,
                1 => digits.parse::<u64>().ok()? * 100,
                2 => digits.parse::<u64>().ok()? * 10,
                _ => digits[..3].parse::<u64>().ok()?,
            }
        }
        None => 0,
    };
    Some(minutes * 60_000 + seconds * 1000 + millis)
}

/// Strip `<...>` word tags from a line of text.
fn strip_word_tags(line: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for ch in line.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

/// Pull per-word timestamps out of an enhanced LRC line body:
/// `Hello <00:12.00>world` -> words with start times and the plain text.
fn parse_words(rest: &str, offset_ms: i64, initial_start: Option<u64>) -> (String, Vec<LyricWord>) {
    let chars: Vec<char> = rest.chars().collect();
    let mut words: Vec<LyricWord> = Vec::new();
    let mut plain = String::new();
    let mut pending_start: Option<u64> = initial_start.map(|t| (t as i64 + offset_ms).max(0) as u64);
    let mut pending_text = String::new();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '<' {
            if let Some(rel) = chars[i + 1..].iter().position(|&c| c == '>') {
                let inner: String = chars[i + 1..i + 1 + rel].iter().collect();
                if let Some(ms) = parse_timestamp(&inner) {
                    if let Some(start) = pending_start {
                        let text = std::mem::take(&mut pending_text);
                        if !text.is_empty() {
                            words.push(LyricWord {
                                start_ms: Some(start),
                                end_ms: None,
                                text,
                            });
                        }
                    }
                    pending_start = Some((ms as i64 + offset_ms).max(0) as u64);
                    i = i + rel + 2;
                    continue;
                }
            }
        }
        let ch = chars[i];
        plain.push(ch);
        pending_text.push(ch);
        i += 1;
    }
    if let Some(start) = pending_start {
        if !pending_text.is_empty() {
            words.push(LyricWord {
                start_ms: Some(start),
                end_ms: None,
                text: pending_text,
            });
        }
    }
    (plain, words)
}

fn shift_words(words: &[LyricWord], delta: i64) -> Vec<LyricWord> {
    words
        .iter()
        .map(|word| LyricWord {
            start_ms: word.start_ms.map(|t| (t as i64 + delta).max(0) as u64),
            end_ms: word.end_ms.map(|t| (t as i64 + delta).max(0) as u64),
            text: word.text.clone(),
        })
        .collect()
}

fn fill_words(words: &mut [LyricWord], line_end: Option<u64>) {
    let count = words.len();
    for index in 0..count {
        let next_start = words[index + 1..].iter().find_map(|word| word.start_ms);
        if words[index].end_ms.is_none() {
            let start = words[index].start_ms;
            words[index].end_ms = next_start.or_else(|| match (start, line_end) {
                (Some(s), Some(e)) => Some(e.max(s)),
                (Some(s), None) => Some(s + 400),
                _ => None,
            });
        }
    }
}

/// Fill missing line / word end times from the following line (or the track
/// duration) so karaoke highlighting can sweep smoothly.
pub fn fill_timings(lines: &mut [LyricLine], track_duration_ms: Option<u64>) {
    let total = lines.len();
    for index in 0..total {
        let next_line_time = lines[index + 1..].iter().find_map(|line| line.time_ms);
        let current = &mut lines[index];
        let line_end = current.end_ms.or(next_line_time).or_else(|| {
            current
                .time_ms
                .map(|start| track_duration_ms.map(|d| (d + 800).max(start)).unwrap_or(start + 8000))
        });
        current.end_ms = line_end;
        fill_words(&mut current.words, line_end);
    }
}

/// Parse an LRC document. Returns timed lines sorted by time and whether any
/// timestamps were found. Enhanced `<mm:ss.xx>` word tags are preserved as
/// per-word timings.
pub fn parse_lrc(input: &str) -> (Vec<LyricLine>, bool) {
    let mut offset_ms: i64 = 0;
    let mut lines: Vec<LyricLine> = Vec::new();
    for raw in input.lines() {
        let line = raw.trim_end_matches('\r').trim();
        if line.is_empty() || line.starts_with("<?xml") || line.starts_with('<') && !line.contains('<') {
            continue;
        }
        let mut rest = line;
        let mut stamps: Vec<u64> = Vec::new();
        let mut saw_meta = false;
        loop {
            if !rest.starts_with('[') {
                break;
            }
            let Some(end) = rest.find(']') else { break };
            let tag = &rest[1..end];
            rest = rest[end + 1..].trim_start();
            if let Some(value) = tag.strip_prefix("offset:") {
                offset_ms = value.trim().parse::<i64>().unwrap_or(0);
                saw_meta = true;
                continue;
            }
            let is_meta = tag
                .split_once(':')
                .map(|(key, _)| {
                    matches!(
                        key.trim().to_ascii_lowercase().as_str(),
                        "ar" | "al" | "ti" | "au" | "by" | "re" | "ve" | "length" | "tool" | "language"
                    )
                })
                .unwrap_or(false);
            if is_meta {
                saw_meta = true;
                continue;
            }
            if let Some(ms) = parse_timestamp(tag) {
                stamps.push(ms);
            }
        }
        if saw_meta && stamps.is_empty() {
            continue;
        }
        // Drop inline XML fragments (QRC payloads sometimes end up here).
        if rest.starts_with("</") || rest.ends_with("/>") {
            continue;
        }
        let has_word_tags = rest.contains('<') && rest.contains('>');
        let initial_start = if has_word_tags && !stamps.is_empty() {
            Some(stamps[0])
        } else {
            None
        };
        let (plain, words) = parse_words(rest, offset_ms, initial_start);
        let text = plain.split_whitespace().collect::<Vec<_>>().join(" ");
        let timed_words: Vec<LyricWord> = words.into_iter().filter(|w| w.start_ms.is_some()).collect();
        if stamps.is_empty() {
            if let Some(first) = timed_words.iter().find_map(|word| word.start_ms) {
                // Enhanced LRC without a leading line stamp: use the first word.
                let mut line_words = timed_words;
                fill_words(&mut line_words, None);
                lines.push(LyricLine {
                    time_ms: Some(first),
                    end_ms: None,
                    text,
                    words: line_words,
                    ..Default::default()
                });
                continue;
            }
            if !text.is_empty() {
                lines.push(LyricLine {
                    time_ms: None,
                    text,
                    ..Default::default()
                });
            }
            continue;
        }
        if text.is_empty() && timed_words.is_empty() {
            continue;
        }
        let base_stamp = stamps[0] as i64 + offset_ms;
        for stamp in stamps {
            let adjusted = (stamp as i64 + offset_ms).max(0) as u64;
            let delta = adjusted as i64 - base_stamp;
            let mut line_words: Vec<LyricWord> = if timed_words.is_empty() {
                Vec::new()
            } else if delta == 0 {
                timed_words.clone()
            } else {
                shift_words(&timed_words, delta)
            };
            fill_words(&mut line_words, None);
            lines.push(LyricLine {
                time_ms: Some(adjusted),
                end_ms: None,
                text: text.clone(),
                words: line_words,
                ..Default::default()
            });
        }
    }
    let synced = lines.iter().any(|line| line.time_ms.is_some());
    if synced {
        lines.sort_by_key(|line| line.time_ms.unwrap_or(u64::MAX));
        fill_timings(&mut lines, None);
    }
    (lines, synced)
}

pub fn plain_lines(input: &str) -> Vec<LyricLine> {
    input
        .lines()
        .map(|line| strip_word_tags(line).trim().to_string())
        .filter(|line| !line.is_empty())
        .map(|line| LyricLine {
            text: line,
            ..Default::default()
        })
        .collect()
}

pub fn doc_from_plain(track_key: &str, source: &str, plain: &str) -> LyricsDoc {
    LyricsDoc {
        track_key: track_key.to_string(),
        source: source.to_string(),
        synced: false,
        instrumental: false,
        lines: plain_lines(plain),
        fetched_at: crate::util::now_unix(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lrc_with_metadata_and_multiple_stamps() {
        let lrc = "[ar:Artist]\n[ti:Song]\n[offset:500]\n[00:10.00][00:15.50]Hello <00:12.00>world\n[00:20.123]Again\n";
        let (lines, synced) = parse_lrc(lrc);
        assert!(synced);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].time_ms, Some(10_500));
        assert_eq!(lines[0].text, "Hello world");
        assert_eq!(lines[0].words.len(), 2);
        assert_eq!(lines[0].words[0].start_ms, Some(10_500));
        assert_eq!(lines[0].words[1].start_ms, Some(12_500));
        assert_eq!(lines[0].words[0].end_ms, Some(12_500));
        assert_eq!(lines[1].time_ms, Some(16_000));
        assert_eq!(lines[1].words[0].start_ms, Some(16_000));
        assert_eq!(lines[2].time_ms, Some(20_623));
    }

    #[test]
    fn parses_enhanced_lrc_without_line_stamp() {
        let (lines, synced) = parse_lrc("<00:27.39>I <00:27.54>been <00:27.74>tryna\n<00:30.18>call\n");
        assert!(synced);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].time_ms, Some(27_390));
        assert_eq!(lines[0].text, "I been tryna");
        assert_eq!(lines[0].words.len(), 3);
        assert_eq!(lines[1].time_ms, Some(30_180));
    }

    #[test]
    fn detects_instrumental_like_empty() {
        let (lines, synced) = parse_lrc("[00:01.00]\n[00:02.00]  \n");
        assert!(lines.is_empty());
        assert!(!synced);
    }
}
