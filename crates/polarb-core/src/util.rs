//! Small helpers shared by the rest of the core.

use md5::{Digest as Md5Digest, Md5};
use serde_json::Value;
use sha1::Sha1;
use std::time::{SystemTime, UNIX_EPOCH};

pub const APP_USER_AGENT: &str = "PolarB/1.0 (Android; +https://github.com/shhiloveapplepie/PolarB-2)";

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Parse `m:ss`, `h:mm:ss` or a bare number of seconds.
pub fn parse_duration(value: &str) -> Option<u32> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    if value.chars().all(|c| c.is_ascii_digit()) {
        if value.len() > 3 {
            return None;
        }
        return value.parse::<u32>().ok();
    }
    let parts: Vec<&str> = value.split(':').collect();
    if parts.len() > 3 {
        return None;
    }
    let mut seconds: u32 = 0;
    for part in parts {
        let number: u32 = part.trim().parse().ok()?;
        seconds = seconds.saturating_mul(60).saturating_add(number);
    }
    Some(seconds)
}

/// Find a duration token (`3:45`, `1:02:03`) inside a longer metadata string.
pub fn find_duration(text: &str) -> Option<u32> {
    for token in text.split(|c: char| {
        c.is_whitespace() || matches!(c, '•' | '·' | ',' | '(' | ')' | '[' | ']' | '|' | '/' | '–' | '—')
    }) {
        if token.contains(':') {
            if let Some(seconds) = parse_duration(token) {
                if seconds > 0 {
                    return Some(seconds);
                }
            }
        }
    }
    None
}

pub fn format_duration(total_secs: u64) -> String {
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

pub fn humanize_secs(total_secs: u64) -> String {
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    if hours > 0 {
        format!("{hours}h {mins}m")
    } else if mins > 0 {
        format!("{mins} min")
    } else {
        format!("{total_secs}s")
    }
}

pub fn humanize_count(count: u64) -> String {
    if count >= 1_000_000_000 {
        format!("{:.1}B", count as f64 / 1_000_000_000.0)
    } else if count >= 1_000_000 {
        format!("{:.2}M", count as f64 / 1_000_000.0)
    } else if count >= 1_000 {
        format!("{:.1}K", count as f64 / 1_000.0)
    } else {
        count.to_string()
    }
}

pub fn clean_text(value: &str) -> String {
    let filtered: String = value
        .chars()
        .filter(|c| !matches!(c, '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{feff}'))
        .collect();
    filtered.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Lowercase, accent-free-ish text for fuzzy matching local/imported songs.
pub fn normalize_match(value: &str) -> String {
    let mut out = String::new();
    let mut last_space = true;
    for ch in value.chars().flat_map(|c| c.to_lowercase()) {
        if ch.is_alphanumeric() {
            out.push(ch);
            last_space = false;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    out.trim().to_string()
}

/// Strip common YouTube suffixes from a title before asking LRCLIB.
pub fn clean_song_title(value: &str) -> String {
    let lower = value.to_lowercase();
    let mut result = String::new();
    let mut depth = 0usize;
    let chars: Vec<char> = lower.chars().collect();
    let originals: Vec<char> = value.chars().collect();
    let mut index = 0usize;
    while index < chars.len() {
        let c = originals[index];
        if c == '(' || c == '[' {
            depth += 1;
            index += 1;
            continue;
        }
        if c == ')' || c == ']' {
            depth = depth.saturating_sub(1);
            index += 1;
            continue;
        }
        if depth == 0 {
            result.push(c);
        }
        index += 1;
    }
    let cleaned = clean_text(&result);
    if cleaned.is_empty() {
        clean_text(value)
    } else {
        cleaned
    }
}

// ---------------------------------------------------------------------------
// JSON helpers
// ---------------------------------------------------------------------------

pub fn text_of(value: &Value) -> String {
    match value {
        Value::String(s) => clean_text(s),
        Value::Object(map) => {
            if let Some(simple) = map.get("simpleText").and_then(Value::as_str) {
                return clean_text(simple);
            }
            if let Some(runs) = map.get("runs").and_then(Value::as_array) {
                let joined: String = runs
                    .iter()
                    .filter_map(|run| run.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("");
                return clean_text(&joined);
            }
            if let Some(text) = map.get("text") {
                return text_of(text);
            }
            if let Some(content) = map.get("content") {
                return text_of(content);
            }
            String::new()
        }
        _ => String::new(),
    }
}

/// Depth-first search for every occurrence of `key`, with a hard limit.
pub fn collect_nodes<'a>(value: &'a Value, key: &str, limit: usize) -> Vec<&'a Value> {
    let mut out = Vec::new();
    collect_nodes_into(value, key, limit, &mut out);
    out
}

fn collect_nodes_into<'a>(value: &'a Value, key: &str, limit: usize, out: &mut Vec<&'a Value>) {
    if out.len() >= limit {
        return;
    }
    match value {
        Value::Object(map) => {
            if let Some(found) = map.get(key) {
                out.push(found);
                if out.len() >= limit {
                    return;
                }
            }
            for child in map.values() {
                collect_nodes_into(child, key, limit, out);
                if out.len() >= limit {
                    return;
                }
            }
        }
        Value::Array(items) => {
            for child in items {
                collect_nodes_into(child, key, limit, out);
                if out.len() >= limit {
                    return;
                }
            }
        }
        _ => {}
    }
}

pub fn first_node<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    collect_nodes(value, key, 1).into_iter().next()
}

/// Walk an object path made of object keys only.
pub fn dig<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    let mut current = value;
    for key in keys {
        current = current.get(*key)?;
    }
    Some(current)
}

fn thumbnail_candidate(node: &Value, best: &mut Option<(u64, String)>) {
    let Some(items) = node.as_array() else { return };
    for item in items {
        let Some(url) = item.get("url").and_then(Value::as_str) else {
            continue;
        };
        if url.is_empty() {
            continue;
        }
        let width = item.get("width").and_then(Value::as_u64).unwrap_or(0);
        let height = item.get("height").and_then(Value::as_u64).unwrap_or(0);
        let area = width.saturating_mul(height);
        let replace = match best {
            None => true,
            Some((best_area, _)) => area > *best_area,
        };
        if replace {
            *best = Some((area, upgrade_thumb_url(url)));
        }
    }
}

fn walk_thumbnails(value: &Value, best: &mut Option<(u64, String)>, depth: usize) {
    if depth > 14 {
        return;
    }
    match value {
        Value::Object(map) => {
            if let Some(thumbs) = map.get("thumbnails") {
                thumbnail_candidate(thumbs, best);
            }
            if let Some(Value::String(url)) = map.get("url") {
                // Some renderers only expose a bare URL.
                if best.is_none() && map.get("width").is_none() && map.get("height").is_none() {
                    *best = Some((0, upgrade_thumb_url(url)));
                }
            }
            for child in map.values() {
                walk_thumbnails(child, best, depth + 1);
            }
        }
        Value::Array(items) => {
            for child in items {
                walk_thumbnails(child, best, depth + 1);
            }
        }
        _ => {}
    }
}

/// Pick the largest thumbnail anywhere in a renderer.
pub fn best_thumbnail(value: &Value) -> Option<String> {
    let mut best = None;
    walk_thumbnails(value, &mut best, 0);
    best.map(|(_, url)| url)
}

/// Request a crisp 1000px square from Google's image CDN.
pub fn upgrade_thumb_url(url: &str) -> String {
    if url.contains("googleusercontent.com") || url.contains("ggpht.com") {
        let base = url.split('=').next().unwrap_or(url);
        return format!("{base}=w1000-h1000-l90-rj");
    }
    url.to_string()
}

/// Upgrade a YT video thumbnail URL to a reasonably sized one.
pub fn video_thumb(video_id: &str) -> String {
    format!("https://i.ytimg.com/vi/{video_id}/hqdefault.jpg")
}

// ---------------------------------------------------------------------------
// Cookies and signatures
// ---------------------------------------------------------------------------

/// Normalize a pasted `Cookie:` header or multi-line cookie export.
pub fn normalize_cookie_input(raw: &str) -> String {
    let mut text = raw.trim().to_string();
    if let Some(rest) = text.strip_prefix("Cookie:") {
        text = rest.trim().to_string();
    } else if let Some(rest) = text.strip_prefix("cookie:") {
        text = rest.trim().to_string();
    }
    let pieces: Vec<String> = text
        .split(['\n', '\r'])
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            if line.ends_with(';') {
                line.to_string()
            } else {
                format!("{line};")
            }
        })
        .collect();
    pieces.join(" ")
}

pub fn cookie_value<'a>(cookie: &'a str, name: &str) -> Option<&'a str> {
    for entry in cookie.split(';') {
        let entry = entry.trim();
        if let Some((key, value)) = entry.split_once('=') {
            if key.trim() == name {
                let value = value.trim().trim_matches('"');
                if !value.is_empty() {
                    return Some(value);
                }
            }
        }
    }
    None
}

pub fn sapisid_from_cookie(cookie: &str) -> Option<String> {
    cookie_value(cookie, "__Secure-3PAPISID")
        .or_else(|| cookie_value(cookie, "SAPISID"))
        .or_else(|| cookie_value(cookie, "__Secure-1PAPISID"))
        .map(ToString::to_string)
}

/// Returns `Some(())` when the cookie looks usable for authorized InnerTube calls.
pub fn validate_cookie(cookie: &str) -> Result<(), String> {
    if sapisid_from_cookie(cookie).is_none() {
        return Err(
            "That cookie is missing __Secure-3PAPISID (or SAPISID). Copy the full Cookie header from music.youtube.com."
                .into(),
        );
    }
    let has_session = ["__Secure-3PSID", "SID", "__Secure-1PSID", "SSID"]
        .iter()
        .any(|name| cookie_value(cookie, name).is_some());
    if !has_session {
        return Err("That cookie is missing the sign-in session (__Secure-3PSID / SID).".into());
    }
    Ok(())
}

/// `SAPISIDHASH <timestamp>_<sha1(timestamp + " " + sapisid + " " + origin)>`
pub fn sapisid_authorization(sapisid: &str, origin: &str, timestamp: u64) -> String {
    let mut hasher = Sha1::new();
    hasher.update(format!("{timestamp} {sapisid} {origin}").as_bytes());
    let digest = hasher.finalize();
    format!("SAPISIDHASH {timestamp}_{}", hex::encode(digest))
}

pub fn md5_hex(input: &str) -> String {
    let mut hasher = Md5::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())
}

pub fn sha1_hex(input: &str) -> String {
    let mut hasher = Sha1::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())
}

// ---------------------------------------------------------------------------
// Dates (UTC / fixed-offset civil arithmetic, no external time crate)
// ---------------------------------------------------------------------------

/// Days since 1970-01-01 for a civil date (Howard Hinnant's algorithm).
pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = month as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe as i64 - 719468
}

/// Inverse of `days_from_civil`: returns `(year, month, day)`.
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (y + if m <= 2 { 1 } else { 0 }, m as u32, d as u32)
}

/// 0 = Sunday … 6 = Saturday for a day number since the epoch.
pub fn weekday_from_days(days: i64) -> u32 {
    // 1970-01-01 was a Thursday (4).
    (days + 4).rem_euclid(7) as u32
}

pub fn weekday_short(weekday: u32) -> &'static str {
    ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][weekday as usize % 7]
}

pub fn month_short(month: u32) -> &'static str {
    [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ][(month.saturating_sub(1) as usize).min(11)]
}

/// E.g. `25 Dec 2026`.
pub fn format_date(epoch_secs: u64, tz_offset_secs: i64) -> String {
    let days = ((epoch_secs as i64 + tz_offset_secs).div_euclid(86_400)) as i64;
    let (year, month, day) = civil_from_days(days);
    format!("{day} {} {year}", month_short(month))
}

pub fn greeting_for_hour(hour: u32) -> &'static str {
    match hour {
        5..=11 => "Good morning",
        12..=16 => "Good afternoon",
        17..=22 => "Good evening",
        _ => "Still up?",
    }
}

/// Short stable hash for cache keys.
pub fn short_hash(value: &str) -> String {
    hex::encode(&sha1::Sha1::digest(value.as_bytes())[..10])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(parse_duration("3:45"), Some(225));
        assert_eq!(parse_duration("1:02:03"), Some(3723));
        assert_eq!(find_duration("Artist • Album • 3:45"), Some(225));
        assert_eq!(find_duration("Album • 2025"), None);
        assert_eq!(format_duration(225), "3:45");
        assert_eq!(format_duration(3723), "1:02:03");
    }

    #[test]
    fn cookies_and_signature() {
        let cookie = normalize_cookie_input("Cookie: SAPISID=abc; __Secure-3PAPISID=xyz; __Secure-3PSID=session");
        assert_eq!(sapisid_from_cookie(&cookie).as_deref(), Some("xyz"));
        assert!(validate_cookie(&cookie).is_ok());
        assert!(validate_cookie("SAPISID=abc").is_err());
        let auth = sapisid_authorization("xyz", "https://music.youtube.com", 1_700_000_000);
        assert!(auth.starts_with("SAPISIDHASH 1700000000_"));
        assert_eq!(auth.len(), "SAPISIDHASH 1700000000_".len() + 40);
    }

    #[test]
    fn clean_titles() {
        assert_eq!(clean_song_title("Never Gonna Give You Up (Official Video)"), "Never Gonna Give You Up");
        assert_eq!(clean_song_title("Song [Lyric Video]"), "Song");
        assert_eq!(normalize_match("Café  del   Mar!"), "café del mar");
    }

    #[test]
    fn civil_dates_round_trip() {
        let days = days_from_civil(2026, 12, 25);
        assert_eq!(civil_from_days(days), (2026, 12, 25));
        assert_eq!(weekday_from_days(0), 4);
        assert_eq!(format_date(1_798_156_800, 0), "25 Dec 2026");
        assert_eq!(days_from_civil(2026, 12, 25) * 86_400, 1_798_156_800);
    }
}
