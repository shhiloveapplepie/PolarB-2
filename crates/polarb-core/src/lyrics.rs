//! Lyrics: local `.lrc` sidecars, LRCLIB lookup, and optional line-by-line
//! translation / romanization through Google's public translate endpoint.
//! Nothing about lyrics leaves the device unless the user turns these options on.

use anyhow::Result;
use serde_json::Value;
use std::path::Path;

use crate::http::{h, Http};
use crate::lrc::{doc_from_plain, parse_lrc, plain_lines};
use crate::model::{LyricsDoc, Track};
use crate::util::{clean_song_title, clean_text, normalize_match, now_unix, APP_USER_AGENT};

const LRCLIB_BASE: &str = "https://lrclib.net/api";
const TRANSLATE_BASE: &str = "https://translate.googleapis.com/translate_a/single";

/// Every supported lyrics source, in the default priority order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LyricsProvider {
    YouLyPlus,
    BetterLyrics,
    BetterLyricsPortato,
    Binimum,
    Irclib,
    IrcRed,
    Kugou,
    Megalobiz,
    SimpMusic,
    Unison,
    PaxsenixSpotify,
    PaxsenixAppleMusic,
    PaxsenixMusixmatch,
}

pub const PROVIDERS: [LyricsProvider; 13] = [
    LyricsProvider::YouLyPlus,
    LyricsProvider::BetterLyrics,
    LyricsProvider::BetterLyricsPortato,
    LyricsProvider::Binimum,
    LyricsProvider::Irclib,
    LyricsProvider::IrcRed,
    LyricsProvider::Kugou,
    LyricsProvider::Megalobiz,
    LyricsProvider::SimpMusic,
    LyricsProvider::Unison,
    LyricsProvider::PaxsenixSpotify,
    LyricsProvider::PaxsenixAppleMusic,
    LyricsProvider::PaxsenixMusixmatch,
];

impl LyricsProvider {
    /// Stable id used in settings and in the UI provider list.
    pub fn id(self) -> &'static str {
        match self {
            Self::YouLyPlus => "youlyplus",
            Self::BetterLyrics => "betterlyrics",
            Self::BetterLyricsPortato => "betterlyrics_portato",
            Self::Binimum => "binimum",
            Self::Irclib => "lrclib",
            Self::IrcRed => "lrcred",
            Self::Kugou => "kugou",
            Self::Megalobiz => "megalobiz",
            Self::SimpMusic => "simpmusic",
            Self::Unison => "unison",
            Self::PaxsenixSpotify => "paxsenix_spotify",
            Self::PaxsenixAppleMusic => "paxsenix_apple_music",
            Self::PaxsenixMusixmatch => "paxsenix_musixmatch",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::YouLyPlus => "YouLyPlus",
            Self::BetterLyrics => "BetterLyrics",
            Self::BetterLyricsPortato => "BetterLyrics Portato",
            Self::Binimum => "binimum",
            Self::Irclib => "LRCLIB",
            Self::IrcRed => "lrc.red",
            Self::Kugou => "Kugou",
            Self::Megalobiz => "Megalobiz",
            Self::SimpMusic => "SimpMusic",
            Self::Unison => "Unison",
            Self::PaxsenixSpotify => "Paxsenix · Spotify",
            Self::PaxsenixAppleMusic => "Paxsenix · Apple Music",
            Self::PaxsenixMusixmatch => "Paxsenix · Musixmatch",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        PROVIDERS.into_iter().find(|provider| provider.id() == id.trim())
    }
}

/// User-configured priority order. Unknown ids are ignored; an empty order
/// falls back to [`PROVIDERS`].
pub fn provider_order(order: &str) -> Vec<LyricsProvider> {
    let mut out: Vec<LyricsProvider> = Vec::new();
    for id in order.split(',') {
        if let Some(provider) = LyricsProvider::from_id(id) {
            if !out.contains(&provider) {
                out.push(provider);
            }
        }
    }
    if out.is_empty() {
        out.extend(PROVIDERS);
    }
    out
}

pub fn provider_off(provider: LyricsProvider, off: &str) -> bool {
    off.split(',').any(|id| id.trim() == provider.id())
}

#[derive(Clone, Debug, Default)]
pub struct LyricsOptions {
    pub translate: bool,
    pub romanize: bool,
    pub target_lang: String,
    /// Comma-separated provider ids in priority order; empty = default.
    pub order: String,
    /// Comma-separated provider ids to skip.
    pub off: String,
}

impl LyricsOptions {
    pub fn new(translate: bool, romanize: bool, target_lang: &str) -> Self {
        Self {
            translate,
            romanize,
            target_lang: target_lang.to_string(),
            order: String::new(),
            off: String::new(),
        }
    }
}

fn lrclib_headers() -> Vec<(String, String)> {
    vec![
        h("User-Agent", APP_USER_AGENT),
        h("Accept", "application/json"),
    ]
}

/// Fetch lyrics for a track. Returns `Ok(None)` when nothing was found;
/// network/protocol errors are returned as `Err`. Translation and romanization
/// are best-effort: failures leave the original lyrics intact.
pub fn fetch_lyrics(http: &Http, track: &Track, options: &LyricsOptions) -> Result<Option<LyricsDoc>> {
    if let Some(mut doc) = sidecar_lyrics(track) {
        let _ = enrich_doc(http, &mut doc, options);
        return Ok(Some(doc));
    }
    for provider in provider_order(&options.order) {
        if provider_off(provider, &options.off) {
            continue;
        }
        let doc = if provider == LyricsProvider::Irclib {
            fetch_lrclib(http, track).unwrap_or(None)
        } else {
            crate::lyrics_sources::fetch_provider(http, track, provider)
        };
        let Some(doc) = doc else { continue };
        let doc = crate::lyrics_sources::finalize(doc, track);
        if doc.lines.is_empty() && !doc.instrumental {
            continue;
        }
        let mut doc = doc;
        let _ = enrich_doc(http, &mut doc, options);
        return Ok(Some(doc));
    }
    Ok(None)
}

fn sidecar_lyrics(track: &Track) -> Option<LyricsDoc> {
    if !track.is_local() {
        return None;
    }
    let path = track.path.as_ref()?;
    let path = Path::new(path);
    for extension in ["lrc", "LRC", "txt", "TXT"] {
        let candidate = path.with_extension(extension);
        let Ok(text) = std::fs::read_to_string(&candidate) else { continue };
        if extension.eq_ignore_ascii_case("lrc") {
            let (lines, synced) = parse_lrc(&text);
            if !lines.is_empty() {
                return Some(LyricsDoc {
                    track_key: track.key.clone(),
                    source: "file".into(),
                    synced,
                    instrumental: false,
                    lines,
                    fetched_at: now_unix(),
                });
            }
        } else {
            let lines = plain_lines(&text);
            if !lines.is_empty() {
                return Some(doc_from_plain(&track.key, "file", &text));
            }
        }
    }
    None
}

fn primary_artist(artist: &str) -> String {
    let artist = artist.trim();
    let without_topic = artist.trim_end_matches(" - Topic");
    for separator in [", ", " & ", " feat.", " ft.", " featuring ", " x "] {
        if let Some((first, _)) = without_topic.split_once(separator) {
            let first = first.trim();
            if !first.is_empty() {
                return first.to_string();
            }
        }
    }
    without_topic.to_string()
}

fn is_unknown_artist(artist: &str) -> bool {
    let lower = artist.trim().to_lowercase();
    lower.is_empty() || lower == "unknown artist" || lower == "unknown" || lower == "various artists"
}

fn fetch_lrclib(http: &Http, track: &Track) -> Result<Option<LyricsDoc>> {
    let title = clean_song_title(&track.title);
    if title.is_empty() {
        return Ok(None);
    }
    let artist_raw = primary_artist(&track.artist);
    let artist = if is_unknown_artist(&artist_raw) { String::new() } else { artist_raw };

    // 1. Exact signature lookup.
    let mut query = format!(
        "{LRCLIB_BASE}/get?track_name={}&artist_name={}",
        urlencoding::encode(&title),
        urlencoding::encode(&artist)
    );
    if let Some(album) = track.album.as_ref().filter(|album| !album.trim().is_empty()) {
        query.push_str(&format!("&album_name={}", urlencoding::encode(album.trim())));
    }
    if track.duration > 0 {
        query.push_str(&format!("&duration={}", track.duration));
    }
    if let Ok(record) = http.get_json(&query, &lrclib_headers()) {
        if let Some(doc) = record_to_doc(&record, &track.key) {
            return Ok(Some(doc));
        }
    }

    // 2. Search fallback.
    let mut records = search_lrclib(http, &title, &artist, track.album.as_deref())?;
    if records.is_empty() {
        let q = if artist.is_empty() { title.clone() } else { format!("{title} {artist}") };
        let url = format!("{LRCLIB_BASE}/search?q={}", urlencoding::encode(&q));
        if let Ok(value) = http.get_json(&url, &lrclib_headers()) {
            if let Some(items) = value.as_array() {
                records = items.clone();
            }
        }
    }
    let best = pick_best_lrclib(&records, track);
    Ok(best.and_then(|record| record_to_doc(record, &track.key)))
}

fn search_lrclib(http: &Http, title: &str, artist: &str, album: Option<&str>) -> Result<Vec<Value>> {
    let mut url = format!(
        "{LRCLIB_BASE}/search?track_name={}&artist_name={}",
        urlencoding::encode(title),
        urlencoding::encode(artist)
    );
    if let Some(album) = album.filter(|album| !album.trim().is_empty()) {
        url.push_str(&format!("&album_name={}", urlencoding::encode(album.trim())));
    }
    let value = http.get_json(&url, &lrclib_headers())?;
    Ok(value.as_array().cloned().unwrap_or_default())
}

fn record_to_doc(record: &Value, track_key: &str) -> Option<LyricsDoc> {
    let instrumental = record.get("instrumental").and_then(Value::as_bool).unwrap_or(false);
    let synced_lyrics = record.get("syncedLyrics").and_then(Value::as_str).unwrap_or("").trim();
    let plain_lyrics = record.get("plainLyrics").and_then(Value::as_str).unwrap_or("").trim();
    let mut doc = LyricsDoc {
        track_key: track_key.to_string(),
        source: "LRCLIB".into(),
        fetched_at: now_unix(),
        instrumental,
        ..Default::default()
    };
    if !synced_lyrics.is_empty() {
        let (lines, synced) = parse_lrc(synced_lyrics);
        if !lines.is_empty() {
            doc.lines = lines;
            doc.synced = synced;
            return Some(doc);
        }
    }
    if !plain_lyrics.is_empty() {
        doc.lines = plain_lines(plain_lyrics);
        doc.synced = false;
        if !doc.lines.is_empty() {
            return Some(doc);
        }
    }
    if instrumental {
        return Some(doc);
    }
    None
}

fn normalize_tokens(value: &str) -> Vec<String> {
    normalize_match(value)
        .split_whitespace()
        .map(ToString::to_string)
        .collect()
}

/// Score how well an LRCLIB record matches the track. Higher is better.
pub fn score_lrclib_record(record: &Value, track: &Track) -> f32 {
    let rec_title = record.get("trackName").and_then(Value::as_str).unwrap_or("");
    let rec_artist = record.get("artistName").and_then(Value::as_str).unwrap_or("");
    let rec_album = record.get("albumName").and_then(Value::as_str).unwrap_or("");
    let rec_duration = record
        .get("duration")
        .and_then(|value| value.as_f64().or_else(|| value.as_str().and_then(|s| s.parse().ok())))
        .unwrap_or(0.0);

    let want_title = normalize_match(&clean_song_title(&track.title));
    let want_artist = normalize_match(&primary_artist(&track.artist));
    let have_title = normalize_match(rec_title);
    let have_artist = normalize_match(&primary_artist(rec_artist));

    let mut score = 0.0f32;
    if !want_title.is_empty() && !have_title.is_empty() {
        if want_title == have_title {
            score += 5.0;
        } else if want_title.contains(&have_title) || have_title.contains(&want_title) {
            score += 2.5;
        } else {
            // Partial word overlap for titles with subtitles / remaster tags.
            let want_tokens = normalize_tokens(&want_title);
            let have_tokens = normalize_tokens(&have_title);
            let shared = want_tokens.iter().filter(|token| have_tokens.contains(token)).count() as f32;
            let total = want_tokens.len().max(have_tokens.len()).max(1) as f32;
            score += (shared / total) * 2.0;
        }
    }
    if !want_artist.is_empty() && !have_artist.is_empty() {
        if want_artist == have_artist {
            score += 3.0;
        } else if is_unknown_artist(&want_artist) {
            // no artist information to compare
        } else {
            let want_tokens = normalize_tokens(&want_artist);
            let have_tokens = normalize_tokens(&have_artist);
            let shared = want_tokens.iter().filter(|token| have_tokens.contains(token)).count() as f32;
            let total = want_tokens.len().min(have_tokens.len()).max(1) as f32;
            if shared > 0.0 {
                score += 1.5 * (shared / total).min(1.0);
            } else if have_artist.contains(&want_artist) || want_artist.contains(&have_artist) {
                score += 1.5;
            }
        }
    }
    if let Some(album) = track.album.as_ref() {
        let want_album = normalize_match(album);
        let have_album = normalize_match(rec_album);
        if !want_album.is_empty() && !have_album.is_empty() && want_album == have_album {
            score += 0.8;
        }
    }
    if track.duration > 0 && rec_duration > 0.0 {
        let diff = (track.duration as f64 - rec_duration).abs();
        if diff <= 2.0 {
            score += 3.0;
        } else if diff <= 5.0 {
            score += 2.0;
        } else if diff <= 10.0 {
            score += 1.0;
        } else if diff > 25.0 {
            score -= 2.0;
        }
    }
    let synced = record.get("syncedLyrics").and_then(Value::as_str).map(|s| !s.trim().is_empty()).unwrap_or(false);
    if synced {
        score += 1.5;
    }
    let plain = record.get("plainLyrics").and_then(Value::as_str).map(|s| !s.trim().is_empty()).unwrap_or(false);
    let instrumental = record.get("instrumental").and_then(Value::as_bool).unwrap_or(false);
    if !synced && !plain && !instrumental {
        score -= 4.0;
    }
    score
}

fn pick_best_lrclib<'a>(records: &'a [Value], track: &Track) -> Option<&'a Value> {
    records
        .iter()
        .map(|record| (score_lrclib_record(record, track), record))
        .filter(|(score, _)| *score >= 2.5)
        .max_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(_, record)| record)
}

// ---------------------------------------------------------------------------
// Translation / romanization
// ---------------------------------------------------------------------------

/// `true` when the line has letters worth translating (skips "♪" and blank lines).
fn worth_translating(text: &str) -> bool {
    text.chars().any(|c| c.is_alphanumeric())
}

fn has_non_latin_script(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(
            c as u32,
            0x0370..=0x03FF // Greek
                | 0x0400..=0x052F // Cyrillic / supplement
                | 0x0530..=0x058F // Armenian
                | 0x0590..=0x05FF // Hebrew
                | 0x0600..=0x06FF // Arabic
                | 0x0900..=0x097F // Devanagari
                | 0x0A80..=0x0AFF // Gujarati
                | 0x0B80..=0x0BFF // Tamil
                | 0x0C00..=0x0C7F // Telugu
                | 0x0D00..=0x0D7F // Malayalam
                | 0x0E00..=0x0E7F // Thai
                | 0x10A0..=0x10FF // Georgian
                | 0x1100..=0x11FF // Hangul Jamo
                | 0x1200..=0x137F // Ethiopic
                | 0x1780..=0x17FF // Khmer
                | 0x1E00..=0x1EFF // Latin extended additional (Vietnamese…)
                | 0x3040..=0x30FF // Hiragana / Katakana
                | 0x3400..=0x4DBF // CJK extension A
                | 0x4E00..=0x9FFF // CJK
                | 0xAC00..=0xD7AF // Hangul syllables
                | 0x20000..=0x2FA1F // CJK extensions
        )
    })
}

fn google_query(http: &Http, text: &str, target_lang: &str) -> Result<Value> {
    let url = format!(
        "{TRANSLATE_BASE}?client=gtx&sl=auto&tl={}&dt=t&dt=rm&q={}",
        urlencoding::encode(target_lang),
        urlencoding::encode(text)
    );
    http.get_json(&url, &[h("User-Agent", APP_USER_AGENT), h("Accept", "application/json")].to_vec())
}

fn extract_segment_text(value: &Value, index: usize) -> String {
    let mut out = String::new();
    if let Some(segments) = value.get(0).and_then(Value::as_array) {
        for segment in segments {
            if let Some(part) = segment.get(index).and_then(Value::as_str) {
                out.push_str(part);
            }
        }
    }
    out
}

fn translate_raw(http: &Http, text: &str, target_lang: &str) -> Result<String> {
    let value = google_query(http, text, target_lang)?;
    Ok(extract_segment_text(&value, 0))
}

fn transliterate_raw(http: &Http, text: &str, target_lang: &str) -> Result<String> {
    let value = google_query(http, text, target_lang)?;
    Ok(extract_segment_text(&value, 3))
}

fn split_lines_exact(raw: &str, expected: usize) -> Option<Vec<String>> {
    // Keep separators: trim each line, collapse spaces inside a line, drop a
    // trailing empty part that Google sometimes adds.
    let mut parts: Vec<String> = raw
        .split('\n')
        .map(|part| clean_text(part))
        .collect();
    while parts.len() > expected && parts.last().map(|last| last.is_empty()).unwrap_or(false) {
        parts.pop();
    }
    if parts.len() == expected {
        Some(parts)
    } else {
        None
    }
}

fn translate_batch(http: &Http, texts: &[String], target_lang: &str) -> Result<Vec<String>> {
    let joined = texts.join("\n");
    if let Ok(raw) = translate_raw(http, &joined, target_lang) {
        if let Some(parts) = split_lines_exact(&raw, texts.len()) {
            return Ok(parts);
        }
    }
    let mut out = Vec::with_capacity(texts.len());
    for text in texts {
        let raw = translate_raw(http, text, target_lang)?;
        out.push(clean_text(&raw));
    }
    Ok(out)
}

fn romanize_batch(http: &Http, texts: &[String]) -> Result<Vec<String>> {
    let joined = texts.join(" ||| ");
    if let Ok(raw) = transliterate_raw(http, &joined, "en") {
        let parts: Vec<String> = raw
            .split('|')
            .map(|part| clean_text(part))
            .filter(|part| !part.is_empty())
            .collect();
        if parts.len() == texts.len() {
            return Ok(parts);
        }
    }
    let mut out = Vec::with_capacity(texts.len());
    for text in texts {
        let raw = transliterate_raw(http, text, "en")?;
        out.push(clean_text(&raw));
    }
    Ok(out)
}

/// Add translation and/or romanization to an existing document. Lines keep
/// their timestamps and order. Existing fields are overwritten for the modes
/// that are enabled; disabled modes are left untouched.
pub fn enrich_doc(http: &Http, doc: &mut LyricsDoc, options: &LyricsOptions) -> Result<()> {
    if doc.lines.is_empty() {
        return Ok(());
    }
    if options.translate && !options.target_lang.trim().is_empty() {
        let indices: Vec<usize> = doc
            .lines
            .iter()
            .enumerate()
            .filter(|(_, line)| worth_translating(&line.text))
            .map(|(index, _)| index)
            .collect();
        for chunk in indices.chunks(20) {
            let texts: Vec<String> = chunk.iter().map(|&index| doc.lines[index].text.clone()).collect();
            let translations = translate_batch(http, &texts, options.target_lang.trim())?;
            for (&index, translation) in chunk.iter().zip(translations.into_iter()) {
                let trimmed = clean_text(&translation);
                doc.lines[index].translation = if trimmed.is_empty() { None } else { Some(trimmed) };
            }
        }
    }
    if options.romanize {
        let indices: Vec<usize> = doc
            .lines
            .iter()
            .enumerate()
            .filter(|(_, line)| has_non_latin_script(&line.text))
            .map(|(index, _)| index)
            .collect();
        for chunk in indices.chunks(12) {
            let texts: Vec<String> = chunk.iter().map(|&index| doc.lines[index].text.clone()).collect();
            let romanizations = romanize_batch(http, &texts)?;
            for (&index, romanization) in chunk.iter().zip(romanizations.into_iter()) {
                let trimmed = clean_text(&romanization);
                doc.lines[index].romanization = if trimmed.is_empty() || trimmed == doc.lines[index].text {
                    None
                } else {
                    Some(trimmed)
                };
            }
        }
    }
    Ok(())
}

/// Re-request just the optional parts (used when the user flips a toggle on
/// already-loaded lyrics).
pub fn enrich_lyrics(http: &Http, doc: &mut LyricsDoc, translate: bool, romanize: bool, target_lang: &str) -> Result<()> {
    let options = LyricsOptions::new(translate, romanize, target_lang);
    enrich_doc(http, doc, &options)
}


#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn track() -> Track {
        let mut track = Track::yt("vid", "Never Gonna Give You Up (Official Video)", "Rick Astley");
        track.album = Some("Whenever You Need Somebody".into());
        track.duration = 213;
        track
    }

    #[test]
    fn parses_synced_record() {
        let record = json!({
            "trackName": "Never Gonna Give You Up",
            "artistName": "Rick Astley",
            "duration": 213.0,
            "syncedLyrics": "[00:01.00]We're no strangers to love\n[00:08.00]You know the rules and so do I\n",
            "plainLyrics": "We're no strangers to love",
            "instrumental": false
        });
        let doc = record_to_doc(&record, "yt:vid").unwrap();
        assert!(doc.synced);
        assert_eq!(doc.lines.len(), 2);
        assert_eq!(doc.lines[0].time_ms, Some(1000));
        assert_eq!(doc.source, "LRCLIB");
    }

    #[test]
    fn parses_plain_and_instrumental_records() {
        let plain = json!({"plainLyrics": "line one\n\nline two", "syncedLyrics": null, "instrumental": false});
        let doc = record_to_doc(&plain, "yt:vid").unwrap();
        assert!(!doc.synced);
        assert_eq!(doc.lines.len(), 2);

        let instrumental = json!({"plainLyrics": null, "syncedLyrics": null, "instrumental": true});
        let doc = record_to_doc(&instrumental, "yt:vid").unwrap();
        assert!(doc.instrumental);
        assert!(doc.lines.is_empty());

        assert!(record_to_doc(&json!({"instrumental": false}), "yt:vid").is_none());
    }

    #[test]
    fn ranks_matching_record_higher() {
        let track = track();
        let right = json!({
            "trackName": "Never Gonna Give You Up", "artistName": "Rick Astley", "duration": 213,
            "syncedLyrics": "[00:01.00]Hi"
        });
        let wrong = json!({
            "trackName": "Never Gonna Give You Up (Cover)", "artistName": "Some Band", "duration": 189,
            "syncedLyrics": "[00:01.00]Hi"
        });
        let karaoke = json!({
            "trackName": "Never Gonna Give You Up", "artistName": "Rick Astley Tribute", "duration": 213,
            "plainLyrics": "Hi"
        });
        let records = vec![wrong.clone(), karaoke.clone(), right.clone()];
        let best = pick_best_lrclib(&records, &track).unwrap();
        assert_eq!(best.get("trackName").unwrap().as_str(), Some("Never Gonna Give You Up"));
        assert!(best.get("syncedLyrics").is_some());
        assert!(score_lrclib_record(&right, &track) > score_lrclib_record(&wrong, &track));
    }

    #[test]
    fn extracts_translation_and_transliteration() {
        let response = json!([[
            ["Hola mundo", "Hello world", null, null, 10],
            [null, null, null, "こんにちは世界", 10],
            ["¿Cómo estás?", "How are you?", null, null, 10]
        ], null, "es"]);
        assert_eq!(extract_segment_text(&response, 0), "Hola mundo¿Cómo estás?");
        assert_eq!(extract_segment_text(&response, 3), "こんにちは世界");

        let multiline = json!([[["Hola\n", "Hello\n", null, null], ["mundo", "world", null, null]]]);
        assert_eq!(extract_segment_text(&multiline, 0), "Hola\nmundo");
        assert_eq!(
            split_lines_exact("Hola\nmundo\n", 2).unwrap(),
            vec!["Hola".to_string(), "mundo".to_string()]
        );
        assert!(split_lines_exact("Hola mundo", 2).is_none());
    }

    #[test]
    fn script_detection() {
        assert!(has_non_latin_script("こんにちは"));
        assert!(has_non_latin_script("Привет"));
        assert!(has_non_latin_script("안녕하세요"));
        assert!(!has_non_latin_script("Hello world"));
        assert!(!has_non_latin_script("Café del mar"));
        assert!(worth_translating("Hello"));
        assert!(!worth_translating("♪"));
    }

    #[test]
    fn helper_artist_cleanup() {
        assert_eq!(primary_artist("Rick Astley - Topic"), "Rick Astley");
        assert_eq!(primary_artist("A, B & C"), "A");
        assert_eq!(primary_artist("Artist feat. Guest"), "Artist");
        assert!(is_unknown_artist("Unknown artist"));
        assert!(is_unknown_artist(""));
    }
}
