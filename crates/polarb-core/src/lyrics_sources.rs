//! Lyrics provider clients: YouLyPlus (LyricsPlus), BetterLyrics (boidu.dev),
//! BetterLyrics Portato, Binimum, lrc.red, KuGou, Megalobiz, SimpMusic, Unison
//! and Paxsenix (Spotify / Apple Music / Musixmatch).
//!
//! Every provider is best-effort: errors and timeouts are treated as "not
//! found" so the next provider in the user's priority list can be tried.

use base64::Engine as _;
use serde_json::Value;

use crate::http::{h, Http};
use crate::lrc::{doc_from_plain, fill_timings, parse_lrc};
use crate::lyrics_format::{parse_qrc, parse_ttml};
use crate::model::{LyricLine, LyricWord, LyricsDoc, Track};
use crate::util::{clean_song_title, clean_text, normalize_match, now_unix, APP_USER_AGENT};

const YOUPLY_BASES: [&str; 5] = [
    "https://lyricsplus.binimum.org/",
    "https://lyricsplus.prjktla.my.id/",
    "https://lyricsplus.prjktla.workers.dev/",
    "https://lyricsplus.atomix.one/",
    "https://lyricsplus-seven.vercel.app/",
];
const BETTER_LYRICS_BASE: &str = "https://lyrics-api.boidu.dev/";
const BINIMUM_LOOKUP: &str = "https://lyrics-api.binimum.org/";
const LRC_RED_BASE: &str = "https://lrc.red/";
const KUGOU_SEARCH: &str = "https://lyrics.kugou.com/search";
const KUGOU_DOWNLOAD: &str = "https://lyrics.kugou.com/download";
const MEGALOBIZ_API: &str = "https://api.megalobiz.com/api/public/v1";
const SIMPMUSIC_BASE: &str = "https://api-lyrics.simpmusic.org/v1/";
const UNISON_BASE: &str = "https://unison.betterlyrics.org/";
const PAXSENIX_BASE: &str = "https://lyrics.paxsenix.org/";

fn json_headers() -> Vec<(String, String)> {
    vec![
        h("Accept", "application/json"),
        h("User-Agent", APP_USER_AGENT),
    ]
}

fn xml_headers() -> Vec<(String, String)> {
    vec![
        h("Accept", "application/ttml+xml, application/xml, text/xml, */*"),
        h("User-Agent", APP_USER_AGENT),
    ]
}

fn enc(value: &str) -> String {
    urlencoding::encode(value.trim()).into_owned()
}

fn query_title(track: &Track) -> String {
    let cleaned = clean_text(&clean_song_title(&track.title));
    if cleaned.is_empty() {
        clean_text(&track.title)
    } else {
        cleaned
    }
}

fn query_artist(track: &Track) -> String {
    let artist = clean_text(&track.artist);
    if artist.is_empty() || artist.eq_ignore_ascii_case("unknown artist") {
        String::new()
    } else {
        artist
    }
}

fn duration_ms(track: &Track) -> Option<u64> {
    if track.duration > 0 {
        Some(track.duration as u64 * 1000)
    } else {
        None
    }
}

fn as_u64(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_i64().map(|v| v.max(0) as u64))
        .or_else(|| value.as_f64().map(|v| v.max(0.0).round() as u64))
        .or_else(|| value.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
}

fn finish_plain(track: &Track, source: &str, text: &str) -> Option<LyricsDoc> {
    let text = text.trim().trim_start_matches('\u{feff}');
    if text.is_empty() {
        return None;
    }
    let (mut lines, synced) = parse_lrc(text);
    if lines.is_empty() {
        let plain = doc_from_plain(&track.key, source, text);
        if plain.lines.is_empty() {
            return None;
        }
        return Some(plain);
    }
    if synced {
        fill_timings(&mut lines, duration_ms(track));
    }
    Some(LyricsDoc {
        track_key: track.key.clone(),
        source: source.to_string(),
        synced,
        instrumental: false,
        lines,
        fetched_at: now_unix(),
    })
}

fn doc_from_markup(content: &str, track: &Track, source: &str) -> Option<LyricsDoc> {
    let trimmed = content.trim().trim_start_matches('\u{feff}');
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("<tt") || lower.contains("<body") {
        if let Some(mut doc) = parse_ttml(trimmed, &track.key, source) {
            fill_timings(&mut doc.lines, duration_ms(track));
            return Some(doc);
        }
    }
    if trimmed.contains("QrcInfos") || trimmed.contains("LyricContent") {
        if let Some(mut doc) = parse_qrc(trimmed, &track.key, source) {
            fill_timings(&mut doc.lines, duration_ms(track));
            return Some(doc);
        }
    }
    None
}

fn extract_ttml(value: &Value, depth: usize) -> Option<String> {
    if depth > 5 {
        return None;
    }
    match value {
        Value::String(text) => {
            let trimmed = text.trim().trim_start_matches('\u{feff}');
            let lower = trimmed.to_ascii_lowercase();
            if trimmed.starts_with('<') && (lower.contains("<tt") || lower.contains("<body")) {
                Some(trimmed.to_string())
            } else {
                None
            }
        }
        Value::Object(map) => {
            for key in ["ttml", "data", "result", "lyrics", "content", "lyric"] {
                if let Some(found) = map.get(key).and_then(|v| extract_ttml(v, depth + 1)) {
                    return Some(found);
                }
            }
            map.values().find_map(|v| extract_ttml(v, depth + 1))
        }
        Value::Array(items) => items.iter().find_map(|item| extract_ttml(item, depth + 1)),
        _ => None,
    }
}

fn extract_qrc_or_ttml(value: &Value, depth: usize) -> Option<String> {
    if depth > 5 {
        return None;
    }
    match value {
        Value::String(text) => {
            let trimmed = text.trim().trim_start_matches('\u{feff}');
            let lower = trimmed.to_ascii_lowercase();
            if trimmed.contains("QrcInfos") || trimmed.contains("LyricContent") {
                Some(trimmed.to_string())
            } else if trimmed.starts_with('<') && (lower.contains("<tt") || lower.contains("<body")) {
                Some(trimmed.to_string())
            } else {
                None
            }
        }
        Value::Object(map) => {
            for key in ["lyrics", "ttml", "content", "data", "result"] {
                if let Some(found) = map.get(key).and_then(|v| extract_qrc_or_ttml(v, depth + 1)) {
                    return Some(found);
                }
            }
            map.values().find_map(|v| extract_qrc_or_ttml(v, depth + 1))
        }
        Value::Array(items) => items.iter().find_map(|item| extract_qrc_or_ttml(item, depth + 1)),
        _ => None,
    }
}

fn extract_lyrics_text(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_start_matches('\u{feff}');
    if trimmed.is_empty() {
        return None;
    }
    let Ok(payload) = serde_json::from_str::<Value>(trimmed) else {
        return Some(trimmed.to_string());
    };
    fn walk(value: &Value, depth: usize) -> Option<String> {
        if depth > 5 {
            return None;
        }
        match value {
            Value::String(text) => {
                let t = text.trim();
                if t.is_empty() {
                    None
                } else if t.starts_with('{') || t.starts_with('[') {
                    serde_json::from_str::<Value>(t).ok().and_then(|nested| walk(&nested, depth + 1)).or_else(|| Some(t.to_string()))
                } else {
                    Some(t.to_string())
                }
            }
            Value::Object(map) => {
                if map.get("error").and_then(Value::as_bool) == Some(true) && map.get("lyrics").is_none() {
                    return None;
                }
                for key in ["lyrics", "lrc", "content", "text", "plainLyrics", "syncedLyrics", "line", "lyric", "words", "data", "result"] {
                    if let Some(found) = map.get(key).and_then(|v| walk(v, depth + 1)) {
                        return Some(found);
                    }
                }
                None
            }
            Value::Array(items) => {
                let parts: Vec<String> = items.iter().filter_map(|item| walk(item, depth + 1)).collect();
                if parts.is_empty() {
                    None
                } else {
                    Some(parts.join("\n"))
                }
            }
            _ => None,
        }
    }
    walk(&payload, 0)
}

// ---------------------------------------------------------------------------
// YouLyPlus (LyricsPlus)

fn fetch_youlyplus(http: &Http, track: &Track) -> Option<LyricsDoc> {
    let title = query_title(track);
    let artist = query_artist(track);
    if title.is_empty() || artist.is_empty() {
        return None;
    }
    let mut params = format!("title={}&artist={}", enc(&title), enc(&artist));
    if let Some(album) = track.album.as_ref().filter(|a| !a.trim().is_empty()) {
        params.push_str(&format!("&album={}", enc(album)));
    }
    if track.duration > 0 {
        params.push_str(&format!("&duration={}", track.duration));
    }
    for base in YOUPLY_BASES {
        let url = format!("{base}v1/ttml/get?{params}");
        if let Ok(text) = http.get_text(&url, &json_headers()) {
            let trimmed = text.trim().trim_start_matches('\u{feff}');
            let ttml = if trimmed.starts_with('<') {
                Some(trimmed.to_string())
            } else {
                serde_json::from_str::<Value>(trimmed)
                    .ok()
                    .and_then(|v| v.get("ttml").and_then(Value::as_str).map(|s| s.trim().to_string()))
            };
            if let Some(ttml) = ttml.filter(|t| t.starts_with('<') && t.len() > 20) {
                if let Some(mut doc) = parse_ttml(&ttml, &track.key, "YouLyPlus") {
                    fill_timings(&mut doc.lines, duration_ms(track));
                    return Some(doc);
                }
            }
        }
        let url = format!("{base}v2/lyrics/get?{params}");
        if let Ok(text) = http.get_text(&url, &json_headers()) {
            if let Some(doc) = youly_json_to_doc(&text, track) {
                return Some(doc);
            }
        }
    }
    None
}

fn youly_json_to_doc(text: &str, track: &Track) -> Option<LyricsDoc> {
    let value: Value = serde_json::from_str(text).ok()?;
    let is_word = value
        .get("type")
        .and_then(Value::as_str)
        .map(|kind| kind.eq_ignore_ascii_case("word"))
        .unwrap_or(false);
    let items = value.get("lyrics")?.as_array()?;
    let mut lines: Vec<LyricLine> = Vec::new();
    for item in items {
        let time = item.get("time").and_then(as_u64);
        let duration = item.get("duration").and_then(as_u64);
        let raw_text = item.get("text").and_then(Value::as_str).unwrap_or("").trim().to_string();
        let mut words: Vec<LyricWord> = Vec::new();
        if let Some(syllables) = item.get("syllabus").and_then(Value::as_array) {
            for syllable in syllables {
                let start = syllable.get("time").and_then(as_u64);
                let length = syllable.get("duration").and_then(as_u64);
                let chunk = syllable.get("text").and_then(Value::as_str).unwrap_or("");
                if chunk.is_empty() {
                    continue;
                }
                words.push(LyricWord {
                    start_ms: start,
                    end_ms: match (start, length) {
                        (Some(s), Some(l)) => Some(s + l),
                        _ => None,
                    },
                    text: chunk.to_string(),
                });
            }
        }
        let words_ok = is_word && words.iter().any(|w| w.start_ms.is_some());
        let line_text = if raw_text.is_empty() {
            words.iter().map(|w| w.text.as_str()).collect::<String>().trim().to_string()
        } else {
            raw_text
        };
        if line_text.is_empty() && !words_ok {
            continue;
        }
        let line_time = time.or_else(|| words.iter().find_map(|w| w.start_ms));
        lines.push(LyricLine {
            time_ms: line_time,
            end_ms: match (time, duration) {
                (Some(t), Some(d)) => Some(t + d),
                _ => None,
            },
            text: line_text,
            words: if words_ok { words } else { Vec::new() },
            ..Default::default()
        });
    }
    if lines.is_empty() {
        return None;
    }
    let synced = lines.iter().any(|l| l.time_ms.is_some());
    if synced {
        lines.sort_by_key(|l| l.time_ms.unwrap_or(u64::MAX));
        fill_timings(&mut lines, duration_ms(track));
    }
    Some(LyricsDoc {
        track_key: track.key.clone(),
        source: "YouLyPlus".into(),
        synced,
        instrumental: false,
        lines,
        fetched_at: now_unix(),
    })
}

// ---------------------------------------------------------------------------
// BetterLyrics (boidu.dev) and Portato

fn fetch_better_lyrics(http: &Http, track: &Track, portato: bool) -> Option<LyricsDoc> {
    let title = query_title(track);
    let artist = query_artist(track);
    if title.is_empty() || artist.is_empty() {
        return None;
    }
    let source = if portato { "BetterLyrics Portato" } else { "BetterLyrics" };
    let endpoints: &[&str] = if portato {
        &["qq/getLyrics"]
    } else {
        &["getLyrics", "kugou/getLyrics"]
    };
    let mut base = format!("s={}&a={}", enc(&title), enc(&artist));
    if let Some(album) = track.album.as_ref().filter(|a| !a.trim().is_empty()) {
        base.push_str(&format!("&al={}", enc(album)));
    }
    if track.duration > 0 {
        base.push_str(&format!("&d={}", track.duration));
    }
    for endpoint in endpoints {
        let url = format!("{BETTER_LYRICS_BASE}{endpoint}?{base}");
        let Ok(text) = http.get_text(&url, &json_headers()) else { continue };
        let trimmed = text.trim().trim_start_matches('\u{feff}');
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('<') {
            if let Some(doc) = doc_from_markup(trimmed, track, source) {
                return Some(doc);
            }
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(trimmed) else { continue };
        if portato {
            if let Some(content) = extract_qrc_or_ttml(&value, 0) {
                if let Some(doc) = doc_from_markup(&content, track, source) {
                    return Some(doc);
                }
            }
        }
        if let Some(ttml) = extract_ttml(&value, 0) {
            if let Some(doc) = doc_from_markup(&ttml, track, source) {
                return Some(doc);
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Binimum Lyrics (now served through lrc.red)

fn fetch_binimum(http: &Http, track: &Track) -> Option<LyricsDoc> {
    let title = query_title(track);
    let artist = query_artist(track);
    if title.is_empty() || artist.is_empty() {
        return None;
    }
    let mut url = format!("{BINIMUM_LOOKUP}?track={}&artist={}", enc(&title), enc(&artist));
    if let Some(album) = track.album.as_ref().filter(|a| !a.trim().is_empty()) {
        url.push_str(&format!("&album={}", enc(album)));
    }
    if track.duration > 0 {
        url.push_str(&format!("&duration={}", track.duration));
    }
    let value = http.get_json(&url, &json_headers()).ok()?;
    let mut results: Vec<(String, bool, f64)> = value
        .get("results")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let lyrics_url = item.get("lyricsUrl").and_then(Value::as_str)?.trim().to_string();
                    if !lyrics_url.starts_with("https://") {
                        return None;
                    }
                    let word = item
                        .get("timing_type")
                        .and_then(Value::as_str)
                        .map(|t| t.eq_ignore_ascii_case("word"))
                        .unwrap_or(false);
                    let duration = item
                        .get("duration")
                        .and_then(|d| d.as_f64().or_else(|| d.as_str().and_then(|s| s.parse().ok())))
                        .unwrap_or(0.0);
                    Some((lyrics_url, word, duration))
                })
                .collect()
        })
        .unwrap_or_default();
    results.sort_by(|a, b| {
        b.1.cmp(&a.1).then_with(|| {
            let da = if track.duration > 0 { (a.2 - track.duration as f64).abs() } else { 0.0 };
            let db = if track.duration > 0 { (b.2 - track.duration as f64).abs() } else { 0.0 };
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        })
    });
    results.dedup_by(|a, b| a.0 == b.0);
    for (lyrics_url, _, _) in results.into_iter().take(3) {
        if let Ok(ttml) = http.get_text(&lyrics_url, &xml_headers()) {
            if let Some(doc) = doc_from_markup(&ttml, track, "Binimum") {
                return Some(doc);
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// lrc.red

fn split_artists(artist: &str) -> Vec<String> {
    artist
        .split(|c: char| matches!(c, ',' | '&' | '/' | ';'))
        .flat_map(|part| part.split(" feat. ").flat_map(|p| p.split(" ft. ")))
        .map(normalize_match)
        .filter(|part| !part.is_empty())
        .collect()
}

fn fetch_lrc_red(http: &Http, track: &Track) -> Option<LyricsDoc> {
    let title = query_title(track);
    let artist = query_artist(track);
    if title.is_empty() || artist.is_empty() {
        return None;
    }
    let query = format!("{title} {artist}");
    let url = format!("{LRC_RED_BASE}search.json?q={}", enc(&query));
    let headers = vec![
        h("Accept", "application/json"),
        h("User-Agent", APP_USER_AGENT),
    ];
    let value = http.get_json(&url, &headers).ok()?;
    let wanted_title = normalize_match(&title);
    let wanted_artists = split_artists(&artist);
    let mut hits: Vec<(i32, bool, f64, String)> = Vec::new();
    for hit in value.get("hits").and_then(Value::as_array)? {
        let isrc = hit.get("isrc").and_then(Value::as_str).unwrap_or("").trim().to_string();
        if isrc.len() != 12 || !isrc.chars().all(|c| c.is_ascii_alphanumeric()) {
            continue;
        }
        let cand_title = normalize_match(hit.get("title").and_then(Value::as_str).unwrap_or(""));
        if cand_title.is_empty() {
            continue;
        }
        let title_score = if cand_title == wanted_title {
            2
        } else if cand_title.contains(&wanted_title) || wanted_title.contains(&cand_title) {
            1
        } else {
            0
        };
        if title_score == 0 {
            continue;
        }
        let cand_artist_raw = hit.get("artist").and_then(Value::as_str).unwrap_or("");
        let cand_joined = normalize_match(cand_artist_raw);
        let cand_artists = split_artists(cand_artist_raw);
        let artist_ok = wanted_artists.iter().any(|wanted| {
            cand_joined.contains(wanted)
                || cand_artists.iter().any(|cand| cand.contains(wanted) || wanted.contains(cand))
        });
        if !artist_ok {
            continue;
        }
        let duration = hit.get("duration").and_then(|d| d.as_f64().or_else(|| d.as_str().and_then(|s| s.parse().ok())));
        let delta = match (duration, track.duration > 0) {
            (Some(d), true) => {
                let diff = (d - track.duration as f64).abs();
                if diff > 3.0 {
                    continue;
                }
                diff
            }
            _ => f64::MAX,
        };
        let by_model = hit.get("byModel").and_then(Value::as_bool).unwrap_or(false);
        hits.push((title_score, by_model, delta, isrc));
    }
    hits.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal))
    });
    for (_, _, _, isrc) in hits.into_iter().take(3) {
        let ttml_url = format!("{LRC_RED_BASE}s/{isrc}.ttml");
        if let Ok(ttml) = http.get_text(&ttml_url, &xml_headers()) {
            if let Some(doc) = doc_from_markup(&ttml, track, "lrc.red") {
                return Some(doc);
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// KuGou

fn fetch_kugou(http: &Http, track: &Track) -> Option<LyricsDoc> {
    let title = query_title(track);
    let artist = query_artist(track);
    if title.is_empty() {
        return None;
    }
    let keyword = if artist.is_empty() { title.clone() } else { format!("{title} - {artist}") };
    let mut url = format!("{KUGOU_SEARCH}?ver=1&man=yes&client=pc&keyword={}", enc(&keyword));
    if track.duration > 0 {
        url.push_str(&format!("&duration={}", track.duration as u64 * 1000));
    }
    let value = http.get_json(&url, &json_headers()).ok()?;
    let candidates = value.get("candidates").and_then(Value::as_array)?;
    let headers = json_headers();
    for candidate in candidates.iter().take(3) {
        let id = candidate.get("id").and_then(as_u64).or_else(|| candidate.get("id").and_then(Value::as_str).and_then(|s| s.parse().ok()));
        let access = candidate.get("accesskey").and_then(Value::as_str).unwrap_or("");
        let Some(id) = id else { continue };
        if access.is_empty() {
            continue;
        }
        let download_url = format!(
            "{KUGOU_DOWNLOAD}?fmt=lrc&charset=utf8&client=pc&ver=1&id={id}&accesskey={}",
            enc(access)
        );
        let Ok(response) = http.get_json(&download_url, &headers) else { continue };
        let Some(content) = response.get("content").and_then(Value::as_str) else { continue };
        let compact: String = content.chars().filter(|c| !c.is_whitespace()).collect();
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(compact.as_bytes()) else { continue };
        let text = String::from_utf8_lossy(&bytes);
        if let Some(doc) = finish_plain(track, "KuGou", &text) {
            return Some(doc);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Megalobiz (public JSON API)

fn fetch_megalobiz(http: &Http, track: &Track) -> Option<LyricsDoc> {
    let title = query_title(track);
    let artist = query_artist(track);
    let mut url = format!("{MEGALOBIZ_API}/search?title={}&limit=5", enc(&title));
    if !artist.is_empty() {
        url.push_str(&format!("&artist={}", enc(&artist)));
    }
    if track.duration > 0 {
        url.push_str(&format!("&duration={}", track.duration));
    }
    let value = http.get_json(&url, &json_headers()).ok()?;
    let results = value.get("results").and_then(Value::as_array)?;
    let want_title = normalize_match(&title);
    let want_artists = split_artists(&artist);
    let mut matched = 0usize;
    for result in results {
        let cand_title = normalize_match(result.get("title").and_then(Value::as_str).unwrap_or(""));
        if cand_title.is_empty() || (!cand_title.contains(&want_title) && !want_title.contains(&cand_title)) {
            continue;
        }
        if !want_artists.is_empty() {
            let cand_artist = normalize_match(result.get("artist").and_then(Value::as_str).unwrap_or(""));
            let artist_ok = want_artists.iter().any(|want| !cand_artist.is_empty() && (cand_artist.contains(want) || want.contains(&cand_artist)));
            if !artist_ok {
                continue;
            }
        }
        if matched >= 3 {
            break;
        }
        matched += 1;
        let id = result.get("id").and_then(as_u64).or_else(|| result.get("id").and_then(Value::as_str).and_then(|s| s.parse().ok()));
        let Some(id) = id else { continue };
        let lrc_url = result
            .get("lrc_url")
            .and_then(Value::as_str)
            .filter(|u| u.starts_with("https://"))
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("{MEGALOBIZ_API}/lrc/{id}?format=lrc"));
        let headers = vec![h("Accept", "text/plain, */*"), h("User-Agent", APP_USER_AGENT)];
        if let Ok(text) = http.get_text(&lrc_url, &headers) {
            if let Some(doc) = finish_plain(track, "Megalobiz", &text) {
                return Some(doc);
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// SimpMusic (community lyrics by YouTube video id)

fn fetch_simpmusic(http: &Http, track: &Track) -> Option<LyricsDoc> {
    let video_id = track.video_id.as_deref().map(str::trim).filter(|id| id.len() == 11)?;
    let url = format!("{SIMPMUSIC_BASE}{video_id}");
    let headers = vec![
        h("Accept", "application/json"),
        h("Content-Type", "application/json"),
        h("User-Agent", "SimpMusicLyrics/1.0"),
    ];
    let value = http.get_json(&url, &headers).ok()?;
    if value.get("type").and_then(Value::as_str) == Some("error") || value.get("success").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    let entries = value.get("data").and_then(Value::as_array)?;
    let mut ranked: Vec<(u64, &Value)> = entries
        .iter()
        .map(|entry| {
            let dur = entry.get("durationSeconds").and_then(as_u64).unwrap_or(0);
            let diff = if track.duration > 0 && dur > 0 {
                (dur as i64 - track.duration as i64).unsigned_abs()
            } else {
                0
            };
            (diff, entry)
        })
        .collect();
    ranked.sort_by_key(|(diff, _)| *diff);
    for (_, entry) in ranked.into_iter().take(2) {
        let candidates = [
            ("richSyncLyrics", entry.get("richSyncLyrics").and_then(Value::as_str)),
            ("syncedLyrics", entry.get("syncedLyrics").and_then(Value::as_str)),
            ("plainLyric", entry.get("plainLyric").and_then(Value::as_str)),
        ];
        for (_, text) in candidates {
            let Some(text) = text else { continue };
            if text.trim().is_empty() {
                continue;
            }
            if let Some(doc) = finish_plain(track, "SimpMusic", text) {
                return Some(doc);
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Unison

fn fetch_unison(http: &Http, track: &Track) -> Option<LyricsDoc> {
    let headers = json_headers();
    let video_id = track
        .video_id
        .as_deref()
        .map(str::trim)
        .filter(|id| id.len() == 11 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
    let mut entries: Vec<Value> = Vec::new();
    if let Some(video_id) = video_id {
        let url = format!("{UNISON_BASE}lyrics?v={video_id}");
        if let Ok(value) = http.get_json(&url, &headers) {
            if value.get("success").and_then(Value::as_bool) == Some(true) {
                if let Some(data) = value.get("data").filter(|d| d.is_object()) {
                    entries.push(data.clone());
                }
            }
        }
    }
    if entries.is_empty() {
        let title = query_title(track);
        let artist = query_artist(track);
        if !title.is_empty() && !artist.is_empty() {
            let mut url = format!("{UNISON_BASE}lyrics/search?song={}&artist={}&limit=5", enc(&title), enc(&artist));
            if let Some(album) = track.album.as_ref().filter(|a| !a.trim().is_empty()) {
                url.push_str(&format!("&album={}", enc(album)));
            }
            if track.duration > 0 {
                url.push_str(&format!("&duration={}", track.duration));
            }
            if let Ok(value) = http.get_json(&url, &headers) {
                if value.get("success").and_then(Value::as_bool) == Some(true) {
                    if let Some(items) = value.get("data").and_then(Value::as_array) {
                        entries.extend(items.iter().cloned());
                    }
                }
            }
        }
    }
    for entry in entries {
        if entry.get("hidden").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let Some(body) = entry.get("lyrics").and_then(Value::as_str).map(str::trim).filter(|b| !b.is_empty()) else { continue };
        let format = entry.get("format").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
        let lower = body.to_ascii_lowercase();
        if lower.contains("<tt") || lower.contains("<body") {
            if let Some(doc) = doc_from_markup(body, track, "Unison") {
                return Some(doc);
            }
        }
        if body.contains("QrcInfos") || body.contains("LyricContent") {
            if let Some(doc) = doc_from_markup(body, track, "Unison") {
                return Some(doc);
            }
        }
        if format == "ttml" {
            continue;
        }
        if let Some(doc) = finish_plain(track, "Unison", body) {
            return Some(doc);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Paxsenix: Apple Music, Spotify and Musixmatch

fn fetch_paxsenix_apple(http: &Http, track: &Track) -> Option<LyricsDoc> {
    let title = query_title(track);
    let artist = query_artist(track);
    if title.is_empty() || artist.is_empty() {
        return None;
    }
    let term = format!("{title} {artist}");
    let url = format!("https://itunes.apple.com/search?term={}&entity=song&limit=10", enc(&term));
    let value = http.get_json(&url, &json_headers()).ok()?;
    let results = value.get("results").and_then(Value::as_array)?;
    let want_title = normalize_match(&title);
    let want_artist = normalize_match(&artist);
    let want_ms = track.duration as i64 * 1000;
    let mut best: Option<(i32, String)> = None;
    for item in results {
        let Some(id) = item.get("trackId").and_then(as_u64) else { continue };
        let name = item.get("trackName").and_then(Value::as_str).unwrap_or("");
        let artist_name = item.get("artistName").and_then(Value::as_str).unwrap_or("");
        let norm_name = normalize_match(name);
        let norm_artist = normalize_match(artist_name);
        let mut score = 0i32;
        if !want_title.is_empty() {
            if norm_name == want_title {
                score += 20;
            } else if norm_name.contains(&want_title) || want_title.contains(&norm_name) {
                score += 10;
            }
        }
        if !want_artist.is_empty() {
            if norm_artist == want_artist {
                score += 15;
            } else if norm_artist.contains(&want_artist) || want_artist.contains(&norm_artist) {
                score += 5;
            }
        }
        if want_ms > 0 {
            if let Some(ms) = item.get("trackTimeMillis").and_then(as_u64) {
                let diff = (ms as i64 - want_ms).abs();
                if diff < 3000 {
                    score += 10;
                } else if diff < 10000 {
                    score += 5;
                }
            }
        }
        if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
            best = Some((score, id.to_string()));
        }
    }
    let (score, track_id) = best?;
    if score < 12 {
        return None;
    }
    let headers = json_headers();
    let url = format!("{PAXSENIX_BASE}apple-music/lyrics?id={track_id}&ttml=true");
    if let Ok(text) = http.get_text(&url, &headers) {
        let trimmed = text.trim();
        let ttml = if trimmed.starts_with('<') {
            Some(trimmed.to_string())
        } else {
            serde_json::from_str::<Value>(trimmed)
                .ok()
                .and_then(|v| v.get("content").and_then(Value::as_str).map(str::to_string))
                .filter(|c| c.contains("<tt"))
        };
        if let Some(ttml) = ttml {
            if let Some(doc) = doc_from_markup(&ttml, track, "Paxsenix: Apple Music") {
                return Some(doc);
            }
        }
    }
    None
}

fn parse_duration_field(value: &Value) -> i64 {
    if let Some(ms) = as_u64(value) {
        return ms as i64;
    }
    if let Some(text) = value.as_str() {
        let text = text.trim();
        let parts: Vec<&str> = text.split(':').collect();
        if parts.len() == 2 {
            let mins: i64 = parts[0].parse().unwrap_or(0);
            let secs: i64 = parts[1].parse().unwrap_or(0);
            return (mins * 60 + secs) * 1000;
        }
        if let Ok(n) = text.parse::<i64>() {
            return n;
        }
    }
    0
}

fn fetch_paxsenix_spotify(http: &Http, track: &Track) -> Option<LyricsDoc> {
    let title = query_title(track);
    let artist = query_artist(track);
    if title.is_empty() {
        return None;
    }
    let query = format!("{title} {artist}").trim().to_string();
    let headers = json_headers();
    let url = format!("{PAXSENIX_BASE}spotify/search?q={}", enc(&query));
    let value = http.get_json(&url, &headers).ok()?;
    let items = value.as_array()?;
    let want_ms = track.duration as i64 * 1000;
    let mut best: Option<(i64, String)> = None;
    for item in items {
        let id = item
            .get("id")
            .and_then(Value::as_str)
            .or_else(|| item.get("trackId").and_then(Value::as_str))
            .map(str::to_string)
            .or_else(|| item.get("id").and_then(as_u64).map(|id| id.to_string()));
        let Some(id) = id.filter(|id| !id.is_empty()) else { continue };
        let dur = item.get("duration").map(parse_duration_field).unwrap_or(0);
        let duration_ms = dur;
        let diff = if want_ms > 0 && duration_ms > 0 { (duration_ms - want_ms).abs() } else { 0 };
        if best.as_ref().map(|(d, _)| diff < *d).unwrap_or(true) {
            best = Some((diff, id));
        }
    }
    let (diff, id) = best?;
    if want_ms > 0 && diff >= 10_000 {
        return None;
    }
    let url = format!("{PAXSENIX_BASE}spotify/lyrics?id={}", enc(&id));
    let text = http.get_text(&url, &headers).ok()?;
    let lyrics = extract_lyrics_text(&text)?;
    if let Some(doc) = doc_from_markup(&lyrics, track, "Paxsenix: Spotify") {
        return Some(doc);
    }
    finish_plain(track, "Paxsenix: Spotify", &lyrics)
}

fn fetch_paxsenix_musixmatch(http: &Http, track: &Track) -> Option<LyricsDoc> {
    let title = query_title(track);
    let artist = query_artist(track);
    if title.is_empty() {
        return None;
    }
    let query = format!("{title} {artist}").trim().to_string();
    let headers = json_headers();
    for kind in ["word", ""] {
        let mut url = format!(
            "{PAXSENIX_BASE}musixmatch/lyrics?q={}&t={}&a={}&d={}",
            enc(&query),
            enc(&title),
            enc(&artist),
            track.duration
        );
        if !kind.is_empty() {
            url.push_str(&format!("&type={kind}"));
        }
        let Ok(text) = http.get_text(&url, &headers) else { continue };
        let Some(lyrics) = extract_lyrics_text(&text) else { continue };
        if let Some(doc) = doc_from_markup(&lyrics, track, "Paxsenix: Musixmatch") {
            return Some(doc);
        }
        if let Some(doc) = finish_plain(track, "Paxsenix: Musixmatch", &lyrics) {
            return Some(doc);
        }
    }
    None
}

/// Fetch from any provider except LRCLIB (handled directly in `lyrics.rs`).
pub fn fetch_provider(http: &Http, track: &Track, provider: crate::lyrics::LyricsProvider) -> Option<LyricsDoc> {
    use crate::lyrics::LyricsProvider as P;
    let doc = match provider {
        P::YouLyPlus => fetch_youlyplus(http, track),
        P::BetterLyrics => fetch_better_lyrics(http, track, false),
        P::BetterLyricsPortato => fetch_better_lyrics(http, track, true),
        P::Binimum => fetch_binimum(http, track),
        P::IrcRed => fetch_lrc_red(http, track),
        P::Kugou => fetch_kugou(http, track),
        P::Megalobiz => fetch_megalobiz(http, track),
        P::SimpMusic => fetch_simpmusic(http, track),
        P::Unison => fetch_unison(http, track),
        P::PaxsenixSpotify => fetch_paxsenix_spotify(http, track),
        P::PaxsenixAppleMusic => fetch_paxsenix_apple(http, track),
        P::PaxsenixMusixmatch => fetch_paxsenix_musixmatch(http, track),
        P::Irclib => return None,
    }?;
    Some(doc)
}

/// Normalize word/line end times against the track duration after fetching.
pub fn finalize(mut doc: LyricsDoc, track: &Track) -> LyricsDoc {
    if doc.synced {
        fill_timings(&mut doc.lines, duration_ms(track));
    }
    doc
}
