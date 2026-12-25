//! Import playlists from Spotify links (public embed), Exportify CSV exports,
//! or a plain `Artist - Title` list, and match imported songs to local files.

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::http::{h, Http};
use crate::model::Track;
use crate::util::{clean_song_title, clean_text, dig, normalize_match, text_of};

const BROWSER_UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const SPOTIFY_EMBED_LIMIT_HINT: &str =
    "Public Spotify embeds only expose the first 50 tracks. For longer playlists, use Exportify CSV.";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct ImportedTrack {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
}

impl ImportedTrack {
    pub fn duration_secs(&self) -> u32 {
        self.duration_ms.map(|ms| (ms / 1000) as u32).unwrap_or(0)
    }

    pub fn search_query(&self) -> String {
        if self.artist.trim().is_empty() {
            self.title.clone()
        } else {
            format!("{} {}", self.title, self.artist)
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ImportedPlaylist {
    pub name: String,
    pub description: Option<String>,
    pub source: String,
    pub thumbnail: Option<String>,
    pub tracks: Vec<ImportedTrack>,
    pub warning: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpotifyKind {
    Playlist,
    Album,
    Track,
}

impl SpotifyKind {
    fn as_str(self) -> &'static str {
        match self {
            SpotifyKind::Playlist => "playlist",
            SpotifyKind::Album => "album",
            SpotifyKind::Track => "track",
        }
    }
}

/// Accept a full Spotify URL (`open.spotify.com/playlist/...`, with optional
/// `/intl-xx/` prefix), a `spotify:playlist:...` URI or a bare 22-char id.
pub fn parse_spotify_reference(input: &str) -> Option<(SpotifyKind, String)> {
    let input = input.trim();
    if input.is_empty() {
        return None;
    }
    if let Some(rest) = input.strip_prefix("spotify:") {
        let parts: Vec<&str> = rest.split(':').collect();
        if parts.len() >= 2 {
            let kind = match parts[0] {
                "playlist" => SpotifyKind::Playlist,
                "album" => SpotifyKind::Album,
                "track" => SpotifyKind::Track,
                _ => return None,
            };
            if !parts[1].is_empty() {
                return Some((kind, parts[1].to_string()));
            }
        }
        return None;
    }
    if input.starts_with("http://") || input.starts_with("https://") || input.contains("spotify.com/") {
        let without_scheme = input.split("://").nth(1).unwrap_or(input);
        let host = without_scheme.split('/').next().unwrap_or("");
        let path = without_scheme.split(['?', '#']).next().unwrap_or(without_scheme);
        let segments: Vec<&str> = path.split('/').filter(|segment| !segment.is_empty()).collect();
        // The first segment is the host; only Spotify's own domains are valid.
        // (A bare "spotify.com/playlist/..." paste has the host as segment 0 too.)
        let start = 1;
        if !(host == "open.spotify.com" || host == "spotify.com" || host.ends_with(".spotify.com")) {
            return None;
        }
        let mut index = start;
        while index + 1 < segments.len() {
            let kind = match segments[index] {
                "playlist" => Some(SpotifyKind::Playlist),
                "album" => Some(SpotifyKind::Album),
                "track" => Some(SpotifyKind::Track),
                _ => None,
            };
            if let Some(kind) = kind {
                let id = segments[index + 1];
                if !id.is_empty() {
                    return Some((kind, id.to_string()));
                }
            }
            index += 1;
        }
        return None;
    }
    // Bare id: Spotify ids are 22 base-62 characters. Only accept the shape we
    // know; default to playlist since that's the common paste.
    if input.len() == 22 && input.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Some((SpotifyKind::Playlist, input.to_string()));
    }
    None
}

fn spotify_headers() -> Vec<(String, String)> {
    vec![
        h("User-Agent", BROWSER_UA),
        h("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
        h("Accept-Language", "en-US,en;q=0.9"),
    ]
}

/// Import from a public Spotify playlist/album/track link.
pub fn import_spotify(http: &Http, input: &str) -> Result<ImportedPlaylist> {
    let (kind, id) = parse_spotify_reference(input)
        .ok_or_else(|| anyhow!("That doesn't look like a Spotify playlist link."))?;
    let url = format!("https://open.spotify.com/embed/{}/{}", kind.as_str(), id);
    let html = http.get_text(&url, &spotify_headers())?;
    let json = extract_next_data(&html)
        .ok_or_else(|| anyhow!("Spotify's page didn't include playlist data. Check that the link is public."))?;
    let mut playlist = parse_embed_payload(&json)?;
    playlist.source = format!("Spotify {}", kind.as_str());
    if playlist.tracks.len() >= 50 {
        playlist.warning = Some(SPOTIFY_EMBED_LIMIT_HINT.to_string());
    }
    if playlist.name.trim().is_empty() {
        playlist.name = "Spotify import".into();
    }
    Ok(playlist)
}

fn extract_next_data(html: &str) -> Option<Value> {
    let marker = html.find("__NEXT_DATA__")?;
    let open = html[marker..].find('>')? + marker + 1;
    let close = html[open..].find("</script>")? + open;
    serde_json::from_str(html[open..close].trim()).ok()
}

fn find_object_with_key<'a>(value: &'a Value, key: &str, depth: usize) -> Option<&'a Value> {
    if depth > 12 {
        return None;
    }
    match value {
        Value::Object(map) => {
            if map.get(key).map(|v| !v.is_null()).unwrap_or(false) {
                return Some(value);
            }
            for child in map.values() {
                if let Some(found) = find_object_with_key(child, key, depth + 1) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(items) => items.iter().find_map(|child| find_object_with_key(child, key, depth + 1)),
        _ => None,
    }
}

fn entity_name(entity: &Value) -> String {
    for key in ["name", "title"] {
        if let Some(text) = entity.get(key).map(text_of).filter(|text| !text.is_empty()) {
            return text;
        }
    }
    String::new()
}

fn entity_thumbnail(entity: &Value) -> Option<String> {
    if let Some(sources) = entity
        .get("coverArt")
        .and_then(|cover| cover.get("sources"))
        .and_then(Value::as_array)
    {
        if let Some(url) = sources
            .iter()
            .filter_map(|source| source.get("url").and_then(Value::as_str))
            .max_by_key(|url| url.len())
        {
            return Some(url.to_string());
        }
    }
    // Current embed shape: visualIdentity.image[0].url (possibly a 3-part list)
    if let Some(url) = entity
        .get("visualIdentity")
        .and_then(|identity| identity.get("image"))
        .and_then(Value::as_array)
        .and_then(|items| items.first())
        .and_then(|item| item.get("url").or_else(|| item.get(0)))
        .and_then(Value::as_str)
    {
        return Some(url.to_string());
    }
    let thumb = entity
        .get("thumbnail")
        .map(text_of)
        .filter(|value| value.starts_with("http"));
    thumb
}

fn parse_embed_payload(json: &Value) -> Result<ImportedPlaylist> {
    let mut entity = dig(json, &["props", "pageProps", "state", "data", "entity"]).cloned();
    if entity.as_ref().and_then(|entity| entity.get("trackList")).is_none() {
        // Fallback for markup changes: find the object that directly owns a
        // `trackList` (normally the entity itself, which also carries `name`).
        if let Some(found) = find_object_with_key(json, "trackList", 0) {
            entity = Some(found.clone());
        }
    }
    let entity = entity.ok_or_else(|| anyhow!("Spotify returned an unexpected page layout."))?;

    let mut name = entity_name(&entity);
    if name.is_empty() {
        name = dig(json, &["props", "pageProps", "state", "data", "entity", "name"])
            .map(text_of)
            .unwrap_or_default();
    }
    let description = entity
        .get("subtitle")
        .map(text_of)
        .filter(|value| !value.is_empty() && value != &name);
    let thumbnail = entity_thumbnail(&entity);

    let mut tracks: Vec<ImportedTrack> = Vec::new();
    if let Some(list) = entity.get("trackList").and_then(Value::as_array) {
        for item in list {
            let title = item
                .get("title")
                .or_else(|| item.get("name"))
                .map(text_of)
                .unwrap_or_default();
            if title.is_empty() {
                continue;
            }
            let artist = item
                .get("subtitle")
                .or_else(|| item.get("subtitleText"))
                .map(text_of)
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "Unknown artist".into());
            let duration_ms = item
                .get("duration")
                .or_else(|| item.get("durationMs"))
                .or_else(|| item.get("duration_ms"))
                .and_then(value_as_u64);
            tracks.push(ImportedTrack {
                title,
                artist,
                album: None,
                duration_ms: duration_ms.filter(|value| *value > 0),
            });
        }
    }

    // Track embeds expose one playable item rather than a trackList.
    if tracks.is_empty() && (name.is_empty() || entity.get("trackList").is_none()) {
        let title = entity
            .get("title")
            .or_else(|| entity.get("name"))
            .map(text_of)
            .unwrap_or_default();
        if !title.is_empty() {
            let artist = entity
                .get("subtitle")
                .map(text_of)
                .filter(|value| !value.is_empty())
                .or_else(|| {
                    entity
                        .get("artists")
                        .and_then(Value::as_array)
                        .map(|artists| {
                            artists
                                .iter()
                                .filter_map(|artist| artist.get("name").and_then(Value::as_str))
                                .collect::<Vec<_>>()
                                .join(", ")
                        })
                        .filter(|value| !value.is_empty())
                })
                .unwrap_or_else(|| "Unknown artist".into());
            let duration_ms = entity
                .get("duration")
                .or_else(|| entity.get("durationMs"))
                .and_then(value_as_u64)
                .filter(|value| *value > 0);
            tracks.push(ImportedTrack {
                title,
                artist,
                album: None,
                duration_ms,
            });
        }
    }

    if tracks.is_empty() {
        return Err(anyhow!("No tracks were found in that Spotify link. Make sure it is public."));
    }
    Ok(ImportedPlaylist {
        name: if name.is_empty() { "Spotify import".into() } else { name },
        description,
        source: "Spotify".into(),
        thumbnail,
        tracks,
        warning: None,
    })
}

fn value_as_u64(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_f64().map(|value| value.max(0.0) as u64)).or_else(|| {
        value
            .as_str()
            .and_then(|text| text.trim().trim_end_matches("ms").trim().parse::<f64>().ok())
            .map(|value| value.max(0.0) as u64)
    })
}

// ---------------------------------------------------------------------------
// CSV (Exportify) and plain text
// ---------------------------------------------------------------------------

/// Minimal RFC-4180 CSV parser: quoted fields, escaped quotes, CRLF and
/// newlines inside quotes.
pub fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quotes {
            match c {
                '"' => {
                    if chars.peek() == Some(&'"') {
                        chars.next();
                        field.push('"');
                    } else {
                        in_quotes = false;
                    }
                }
                other => field.push(other),
            }
        } else {
            match c {
                '"' if field.is_empty() => in_quotes = true,
                ',' => {
                    row.push(std::mem::take(&mut field));
                }
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    row.push(std::mem::take(&mut field));
                    rows.push(std::mem::take(&mut row));
                }
                '\n' => {
                    row.push(std::mem::take(&mut field));
                    rows.push(std::mem::take(&mut row));
                }
                other => field.push(other),
            }
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows.retain(|row| row.iter().any(|cell| !cell.trim().is_empty()));
    rows
}

fn header_key(value: &str) -> String {
    value
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn find_column(header: &[String], candidates: &[&str]) -> Option<usize> {
    header
        .iter()
        .position(|column| candidates.contains(&header_key(column).as_str()))
}

/// Parse an Exportify CSV export (columns are matched by header name).
pub fn import_csv(text: &str, fallback_name: &str) -> Result<ImportedPlaylist> {
    let rows = parse_csv(text);
    let Some(header_index) = rows.iter().position(|row| {
        row.iter().any(|cell| {
            let key = header_key(cell);
            key == "trackname" || (key.contains("artistname") && key.contains("track"))
        })
    }) else {
        return Err(anyhow!("This CSV needs an Exportify header row with 'Track Name' and 'Artist Name(s)'."));
    };
    let header = &rows[header_index];
    let title_col = find_column(header, &["trackname", "title", "name"])
        .ok_or_else(|| anyhow!("The CSV is missing a 'Track Name' column."))?;
    let artist_col = find_column(header, &["artistnames", "artistname", "artists", "artist"])
        .unwrap_or(usize::MAX);
    let album_col = find_column(header, &["albumname", "album"]);
    let duration_col = find_column(
        header,
        &["trackdurationms", "durationms", "duration", "trackduration", "lengthms"],
    );

    let mut tracks: Vec<ImportedTrack> = Vec::new();
    for row in rows.iter().skip(header_index + 1) {
        let title = row.get(title_col).map(|cell| clean_text(cell)).unwrap_or_default();
        if title.is_empty() {
            continue;
        }
        let artist = if artist_col != usize::MAX {
            row.get(artist_col).map(|cell| clean_text(cell)).filter(|value| !value.is_empty())
        } else {
            None
        }
        .unwrap_or_else(|| "Unknown artist".into());
        let album = album_col
            .and_then(|col| row.get(col))
            .map(|cell| clean_text(cell))
            .filter(|value| !value.is_empty());
        let duration_ms = duration_col
            .and_then(|col| row.get(col))
            .and_then(|cell| cell.trim().trim_end_matches("ms").trim().parse::<u64>().ok())
            .filter(|value| *value > 0);
        tracks.push(ImportedTrack {
            title,
            artist,
            album,
            duration_ms,
        });
    }
    if tracks.is_empty() {
        return Err(anyhow!("No tracks were found in that CSV."));
    }
    Ok(ImportedPlaylist {
        name: if fallback_name.trim().is_empty() { "CSV import".into() } else { fallback_name.trim().to_string() },
        description: None,
        source: "CSV".into(),
        thumbnail: None,
        tracks,
        warning: None,
    })
}

/// Parse a plain list with one song per line. Supports `Artist - Title` and
/// `Title` only.
pub fn import_plain(text: &str, fallback_name: &str) -> Result<ImportedPlaylist> {
    let mut tracks = Vec::new();
    for raw in text.lines() {
        let mut line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // Strip "1. " / "1) " numbering.
        if let Some((number, _rest)) = line.split_once(['.', ')']) {
            if !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()) {
                if let Some(stripped) = line.get(number.len() + 1..) {
                    let candidate = stripped.trim();
                    if !candidate.is_empty() {
                        line = candidate;
                    }
                }
            }
        }
        let (artist, title) = match line.split_once(" - ") {
            Some((left, right)) => (left.trim(), right.trim()),
            None => ("Unknown artist", line),
        };
        if title.is_empty() {
            continue;
        }
        tracks.push(ImportedTrack {
            title: title.to_string(),
            artist: if artist.is_empty() { "Unknown artist".into() } else { artist.to_string() },
            album: None,
            duration_ms: None,
        });
    }
    if tracks.is_empty() {
        return Err(anyhow!("No song lines were found. Use one 'Artist - Title' per line."));
    }
    Ok(ImportedPlaylist {
        name: if fallback_name.trim().is_empty() { "Pasted list".into() } else { fallback_name.trim().to_string() },
        description: None,
        source: "Text".into(),
        thumbnail: None,
        tracks,
        warning: None,
    })
}

/// Pick the importer from the input shape.
pub fn import_auto(http: &Http, input: &str, name: &str) -> Result<ImportedPlaylist> {
    let trimmed = input.trim();
    if parse_spotify_reference(trimmed).is_some() {
        return import_spotify(http, trimmed);
    }
    let first_line = trimmed.lines().next().unwrap_or("").to_lowercase();
    if first_line.contains("track name") && first_line.contains(',') {
        return import_csv(trimmed, name);
    }
    import_plain(trimmed, name)
}

// ---------------------------------------------------------------------------
// Local matching
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ImportMatch {
    pub imported_index: usize,
    pub title: String,
    pub artist: String,
    pub local_key: Option<String>,
    pub local_index: Option<usize>,
    pub score: f32,
}

fn artist_tokens(value: &str) -> Vec<String> {
    normalize_match(value)
        .split_whitespace()
        .map(ToString::to_string)
        .collect()
}

fn token_overlap(a: &[String], b: &[String]) -> f32 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let shared = a.iter().filter(|token| b.contains(token)).count() as f32;
    let smaller = a.len().min(b.len()).max(1) as f32;
    shared / smaller
}

/// Score one imported track against one local candidate. Exposed for tests.
pub fn match_score(imported: &ImportedTrack, local: &Track) -> f32 {
    let want_title = normalize_match(&clean_song_title(&imported.title));
    let have_title = normalize_match(&clean_song_title(&local.title));
    let mut score = 0.0f32;
    if !want_title.is_empty() && !have_title.is_empty() {
        if want_title == have_title {
            score += 6.0;
        } else if want_title.contains(&have_title) || have_title.contains(&want_title) {
            score += 2.5;
        }
        let ratio = token_overlap(
            &want_title.split_whitespace().map(ToString::to_string).collect::<Vec<_>>(),
            &have_title.split_whitespace().map(ToString::to_string).collect::<Vec<_>>(),
        );
        score += 2.0 * ratio;
    }
    let want_artist = normalize_match(&imported.artist);
    let have_artist = normalize_match(&local.artist);
    if !want_artist.is_empty() && !have_artist.is_empty() {
        if want_artist == have_artist {
            score += 3.0;
        } else if want_artist.contains(&have_artist) || have_artist.contains(&want_artist) {
            score += 2.0;
        } else {
            score += 2.2 * token_overlap(&artist_tokens(&imported.artist), &artist_tokens(&local.artist));
        }
    }
    if let Some(album) = imported.album.as_ref() {
        let want_album = normalize_match(album);
        let have_album = normalize_match(local.album.as_deref().unwrap_or(""));
        if !want_album.is_empty() && want_album == have_album {
            score += 0.6;
        }
    }
    let want_duration = imported.duration_secs();
    if want_duration > 0 && local.duration > 0 {
        let diff = (want_duration as i64 - local.duration as i64).abs();
        if diff <= 2 {
            score += 1.5;
        } else if diff <= 6 {
            score += 0.8;
        } else if diff > 20 {
            score -= 1.0;
        }
    }
    score
}

/// For each imported track, find the best local match (or `None`).
pub fn match_to_local(imported: &[ImportedTrack], catalog: &[Track]) -> Vec<ImportMatch> {
    imported
        .iter()
        .enumerate()
        .map(|(index, song)| {
            let mut best: Option<(f32, usize)> = None;
            for (local_index, local) in catalog.iter().enumerate() {
                let score = match_score(song, local);
                if best.map(|(best_score, _)| score > best_score).unwrap_or(true) {
                    best = Some((score, local_index));
                }
            }
            let (local_index, score) = match best {
                Some((score, local_index)) if score >= 3.5 => (Some(local_index), score),
                _ => (None, 0.0),
            };
            ImportMatch {
                imported_index: index,
                title: song.title.clone(),
                artist: song.artist.clone(),
                local_key: local_index.map(|local_index| catalog[local_index].key.clone()),
                local_index,
                score,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn spotify_references() {
        assert_eq!(
            parse_spotify_reference("https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M?si=abc"),
            Some((SpotifyKind::Playlist, "37i9dQZF1DXcBWIGoYBM5M".into()))
        );
        assert_eq!(
            parse_spotify_reference("https://open.spotify.com/intl-de/album/4aawyAB9vmqN3uQ7FjRGTy"),
            Some((SpotifyKind::Album, "4aawyAB9vmqN3uQ7FjRGTy".into()))
        );
        assert_eq!(
            parse_spotify_reference("spotify:track:7qiZfU4dY1lWllzX7mPBI3"),
            Some((SpotifyKind::Track, "7qiZfU4dY1lWllzX7mPBI3".into()))
        );
        assert_eq!(parse_spotify_reference("just some text"), None);
        assert_eq!(parse_spotify_reference("https://example.com/playlist/abc"), None);
    }

    #[test]
    fn next_data_and_embed_payload() {
        let html = r#"<html><head><script id="__NEXT_DATA__" type="application/json">{"props":{"pageProps":{"state":{"data":{"entity":{"name":"Road Trip","trackList":[{"title":"Song A","subtitle":"Artist A","duration":185000,"uri":"spotify:track:aaa"},{"title":"Song B","subtitle":"Artist B","duration":201000}]}}}}}}</script></head></html>"#;
        let data = extract_next_data(html).unwrap();
        let playlist = parse_embed_payload(&data).unwrap();
        assert_eq!(playlist.name, "Road Trip");
        assert_eq!(playlist.tracks.len(), 2);
        assert_eq!(playlist.tracks[0].artist, "Artist A");
        assert_eq!(playlist.tracks[0].duration_ms, Some(185000));
        assert_eq!(playlist.tracks[1].title, "Song B");
    }

    #[test]
    fn embed_fallback_shape() {
        let data = json!({"props": {"pageProps": {"state": {"data": {"entity": {
            "title": "Midnight",
            "subtitle": "Artist X",
            "duration": 200000
        }}}}}});
        let playlist = parse_embed_payload(&data).unwrap();
        assert_eq!(playlist.tracks.len(), 1);
        assert_eq!(playlist.tracks[0].title, "Midnight");
        assert_eq!(playlist.tracks[0].artist, "Artist X");
    }

    #[test]
    fn csv_with_quotes_and_commas() {
        let csv = "Track URI,Track Name,Artist Name(s),Album Name,Track Duration (ms)\nspotify:track:1,\"Hello, World\",\"Artist A, Artist B\",Album X,210000\nspotify:track:2,\"Say \"\"Hi\"\"\",Artist C,,180000\n";
        let playlist = import_csv(csv, "My Export").unwrap();
        assert_eq!(playlist.tracks.len(), 2);
        assert_eq!(playlist.tracks[0].title, "Hello, World");
        assert_eq!(playlist.tracks[0].artist, "Artist A, Artist B");
        assert_eq!(playlist.tracks[0].album.as_deref(), Some("Album X"));
        assert_eq!(playlist.tracks[0].duration_ms, Some(210000));
        assert_eq!(playlist.tracks[1].title, "Say \"Hi\"");
        assert_eq!(playlist.tracks[1].album, None);
    }

    #[test]
    fn plain_list_parsing() {
        let playlist = import_plain("1. Rick Astley - Never Gonna Give You Up\n\n# comment\nJust A Title\n", "Pasted").unwrap();
        assert_eq!(playlist.tracks.len(), 2);
        assert_eq!(playlist.tracks[0].artist, "Rick Astley");
        assert_eq!(playlist.tracks[0].title, "Never Gonna Give You Up");
        assert_eq!(playlist.tracks[1].artist, "Unknown artist");
        assert_eq!(playlist.tracks[1].title, "Just A Title");
    }

    #[test]
    fn matching_prefers_title_artist_and_duration() {
        let catalog = vec![
            {
                let mut track = Track::local("1", "Never Gonna Give You Up", "Rick Astley");
                track.duration = 213;
                track.album = Some("Whenever You Need Somebody".into());
                track
            },
            {
                let mut track = Track::local("2", "Never Gonna Give You Up", "Karaoke Band");
                track.duration = 215;
                track
            },
        ];
        let imported = vec![
            ImportedTrack {
                title: "Never Gonna Give You Up".into(),
                artist: "Rick Astley".into(),
                album: Some("Whenever You Need Somebody".into()),
                duration_ms: Some(213_000),
            },
            ImportedTrack {
                title: "Unrelated Song".into(),
                artist: "Nobody".into(),
                album: None,
                duration_ms: None,
            },
        ];
        let matches = match_to_local(&imported, &catalog);
        assert_eq!(matches[0].local_index, Some(0));
        assert!(matches[0].score > 8.0);
        assert_eq!(matches[1].local_index, None);
    }
}
