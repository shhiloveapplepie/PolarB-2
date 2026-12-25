//! LRC parsing and synced-line lookup.

use crate::model::{LyricLine, LyricsDoc};

fn parse_timestamp(tag: &str) -> Option<u64> {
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

/// Parse an LRC document. Returns timed lines sorted by time and whether any
/// timestamps were found.
pub fn parse_lrc(input: &str) -> (Vec<LyricLine>, bool) {
    let mut offset_ms: i64 = 0;
    let mut lines: Vec<LyricLine> = Vec::new();
    for raw in input.lines() {
        let line = raw.trim_end_matches('\r').trim();
        if line.is_empty() {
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
        let text = strip_word_tags(rest).trim().to_string();
        if stamps.is_empty() {
            // Untimed lyric line in an otherwise timed file: keep it without timing.
            if !text.is_empty() {
                lines.push(LyricLine {
                    time_ms: None,
                    text,
                    translation: None,
                    romanization: None,
                });
            }
            continue;
        }
        for stamp in stamps {
            if text.is_empty() {
                continue;
            }
            let adjusted = (stamp as i64 + offset_ms).max(0) as u64;
            lines.push(LyricLine {
                time_ms: Some(adjusted),
                text: text.clone(),
                translation: None,
                romanization: None,
            });
        }
    }
    let synced = lines.iter().any(|line| line.time_ms.is_some());
    if synced {
        lines.sort_by_key(|line| line.time_ms.unwrap_or(u64::MAX));
    }
    (lines, synced)
}

pub fn plain_lines(input: &str) -> Vec<LyricLine> {
    input
        .lines()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .map(|line| LyricLine {
            time_ms: None,
            text: line.to_string(),
            translation: None,
            romanization: None,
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
        assert_eq!(lines[1].time_ms, Some(16_000));
        assert_eq!(lines[2].time_ms, Some(20_623));
    }

    #[test]
    fn detects_instrumental_like_empty() {
        let (lines, synced) = parse_lrc("[00:01.00]\n[00:02.00]  \n");
        assert!(lines.is_empty());
        assert!(!synced);
    }
}
