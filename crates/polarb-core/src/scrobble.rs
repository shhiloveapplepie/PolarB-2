//! Scrobbling (Last.fm, ListenBrainz), AudD song recognition and a Discord
//! presence bridge. All credentials are supplied by the user and stored locally.

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::http::{h, Headers, Http};
use crate::model::{Settings, Track};
use crate::util::{md5_hex, now_unix, APP_USER_AGENT};

// ---------------------------------------------------------------------------
// Last.fm
// ---------------------------------------------------------------------------

pub const LASTFM_API_ROOT: &str = "https://ws.audioscrobbler.com/2.0/";
pub const LASTFM_AUTH_URL: &str = "https://www.last.fm/api/auth/";

#[derive(Clone)]
pub struct LastFm {
    http: Http,
    pub api_key: String,
    pub api_secret: String,
    pub session_key: String,
}

#[derive(Clone, Debug, Default)]
pub struct LastFmSession {
    pub username: String,
    pub session_key: String,
}

/// Last.fm API signature: sorted `key + value` concatenation + secret, MD5.
/// `format`, `callback` and `api_sig` are never part of the signed payload.
pub fn lastfm_signature(params: &[(String, String)], secret: &str) -> String {
    let mut sorted: Vec<&(String, String)> = params
        .iter()
        .filter(|(key, _)| !matches!(key.as_str(), "format" | "callback" | "api_sig"))
        .collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    let mut base = String::new();
    for (key, value) in sorted {
        base.push_str(key);
        base.push_str(value);
    }
    base.push_str(secret);
    md5_hex(&base)
}

impl LastFm {
    pub fn new(api_key: &str, api_secret: &str, session_key: &str) -> Self {
        Self {
            http: Http::new(),
            api_key: api_key.trim().to_string(),
            api_secret: api_secret.trim().to_string(),
            session_key: session_key.trim().to_string(),
        }
    }

    fn call(
        &self,
        method: &str,
        params: Vec<(String, String)>,
        with_session: bool,
    ) -> Result<Value> {
        if self.api_key.is_empty() || self.api_secret.is_empty() {
            return Err(anyhow!("Add your Last.fm API key and shared secret in Settings first."));
        }
        let mut form: Vec<(String, String)> = Vec::new();
        form.push(("method".into(), method.to_string()));
        form.push(("api_key".into(), self.api_key.clone()));
        if with_session {
            if self.session_key.is_empty() {
                return Err(anyhow!("Sign in to Last.fm from Settings first."));
            }
            form.push(("sk".into(), self.session_key.clone()));
        }
        for (key, value) in params {
            if !value.is_empty() {
                form.push((key, value));
            }
        }
        let signature = lastfm_signature(&form, &self.api_secret);
        form.push(("api_sig".into(), signature));
        form.push(("format".into(), "json".into()));

        let data = self.http.post_form(
            LASTFM_API_ROOT,
            &[h("User-Agent", APP_USER_AGENT), h("Accept", "application/json")],
            &form,
        )?;
        if data.get("error").is_some() {
            let message = data
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("Last.fm returned an error");
            let code = data.get("error").map(|code| code.to_string()).unwrap_or_default();
            return Err(anyhow!("Last.fm error {code}: {message}"));
        }
        Ok(data)
    }

    /// Step 1 of the token auth flow: request a request-token.
    pub fn get_token(&self) -> Result<String> {
        let data = self.call("auth.getToken", vec![], false)?;
        data.get("token")
            .and_then(Value::as_str)
            .filter(|token| !token.is_empty())
            .map(ToString::to_string)
            .ok_or_else(|| anyhow!("Last.fm didn't return a token."))
    }

    /// Browser URL the user opens to approve the token while signed in to Last.fm.
    pub fn auth_url(api_key: &str, token: &str) -> String {
        format!(
            "{LASTFM_AUTH_URL}?api_key={}&token={}",
            urlencoding::encode(api_key),
            urlencoding::encode(token)
        )
    }

    /// Step 2: exchange the approved request-token for a session key.
    pub fn get_session(&self, token: &str) -> Result<LastFmSession> {
        let data = self.call("auth.getSession", vec![("token".into(), token.to_string())], false)?;
        let session = data.get("session").ok_or_else(|| anyhow!("Last.fm didn't return a session."))?;
        let username = session.get("name").and_then(Value::as_str).unwrap_or("").to_string();
        let session_key = session.get("key").and_then(Value::as_str).unwrap_or("").to_string();
        if session_key.is_empty() {
            return Err(anyhow!("Last.fm didn't return a session key."));
        }
        Ok(LastFmSession {
            username,
            session_key,
        })
    }

    /// Confirm the stored session key and return the username.
    pub fn validate_session(&self) -> Result<String> {
        let data = self.call("user.getInfo", vec![], true)?;
        data.get("user")
            .and_then(|user| user.get("name"))
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .ok_or_else(|| anyhow!("Last.fm didn't return the signed-in user."))
    }

    pub fn update_now_playing(&self, track: &Track) -> Result<()> {
        self.call("track.updateNowPlaying", track_params(track), true)?;
        Ok(())
    }

    pub fn scrobble(&self, track: &Track, timestamp: u64) -> Result<()> {
        let mut params = track_params(track);
        params.push(("timestamp".into(), timestamp.to_string()));
        self.call("track.scrobble", params, true)?;
        Ok(())
    }
}

fn track_params(track: &Track) -> Vec<(String, String)> {
    let mut params = vec![
        ("artist".to_string(), track.artist.clone()),
        ("track".to_string(), track.title.clone()),
    ];
    if let Some(album) = track.album.as_ref().filter(|album| !album.trim().is_empty()) {
        params.push(("album".into(), album.clone()));
    }
    if track.duration > 0 {
        params.push(("duration".into(), track.duration.to_string()));
    }
    params
}

// ---------------------------------------------------------------------------
// ListenBrainz
// ---------------------------------------------------------------------------

pub const LISTENBRAINZ_API: &str = "https://api.listenbrainz.org/1";

#[derive(Clone)]
pub struct ListenBrainz {
    http: Http,
    token: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ListenBrainzUser {
    pub valid: bool,
    pub user_name: String,
    pub message: Option<String>,
}

fn normalize_token(token: &str) -> String {
    let trimmed = token.trim();
    if let Some(rest) = trimmed.strip_prefix("Token ") {
        rest.trim().to_string()
    } else if let Some(rest) = trimmed.strip_prefix("token ") {
        rest.trim().to_string()
    } else {
        trimmed.to_string()
    }
}

impl ListenBrainz {
    pub fn new(token: &str) -> Self {
        Self {
            http: Http::new(),
            token: normalize_token(token),
        }
    }

    fn headers(&self) -> Result<Headers> {
        if self.token.is_empty() {
            return Err(anyhow!("Add your ListenBrainz user token in Settings first."));
        }
        Ok(vec![
            h("Authorization", format!("Token {}", self.token)),
            h("Accept", "application/json"),
            h("User-Agent", APP_USER_AGENT),
        ])
    }

    pub fn validate_token(&self) -> Result<ListenBrainzUser> {
        let headers = self.headers()?;
        let value = self
            .http
            .get_json(&format!("{LISTENBRAINZ_API}/validate-token"), &headers)?;
        Ok(ListenBrainzUser {
            valid: value.get("valid").and_then(Value::as_bool).unwrap_or(false),
            user_name: value.get("user_name").and_then(Value::as_str).unwrap_or("").to_string(),
            message: value.get("message").and_then(Value::as_str).map(ToString::to_string),
        })
    }

    pub fn submit_playing_now(&self, track: &Track) -> Result<()> {
        self.submit(track, None, true)
    }

    pub fn submit_listen(&self, track: &Track, timestamp: u64) -> Result<()> {
        self.submit(track, Some(timestamp), false)
    }

    fn submit(&self, track: &Track, timestamp: Option<u64>, playing_now: bool) -> Result<()> {
        let headers = self.headers()?;
        let payload = listenbrainz_payload(track, timestamp, playing_now);
        let value = self
            .http
            .post_json(&format!("{LISTENBRAINZ_API}/submit-listens"), &headers, &payload)?;
        let status = value.get("status").and_then(Value::as_str).unwrap_or("");
        if status != "ok" {
            let error = value.get("error").and_then(Value::as_str).unwrap_or("ListenBrainz rejected the listen");
            return Err(anyhow!("ListenBrainz: {error}"));
        }
        Ok(())
    }
}

/// Build the JSON body for `submit-listens`. Exposed for tests and for the
/// pending-scrobble queue in the app.
pub fn listenbrainz_payload(track: &Track, timestamp: Option<u64>, playing_now: bool) -> Value {
    let mut additional = serde_json::Map::new();
    additional.insert("media_player".into(), json!("PolarB"));
    additional.insert("submission_client".into(), json!("PolarB"));
    additional.insert("submission_client_version".into(), json!("1.0"));
    if track.duration > 0 {
        additional.insert("duration_ms".into(), json!(track.duration as u64 * 1000));
    }
    if let Some(track_no) = track.track_no {
        if track_no > 0 {
            additional.insert("tracknumber".into(), json!(track_no));
        }
    }
    let mut metadata = serde_json::Map::new();
    metadata.insert("artist_name".into(), json!(track.artist));
    metadata.insert("track_name".into(), json!(track.title));
    if let Some(album) = track.album.as_ref().filter(|album| !album.trim().is_empty()) {
        metadata.insert("release_name".into(), json!(album));
    }
    metadata.insert("additional_info".into(), Value::Object(additional));

    let mut item = serde_json::Map::new();
    if !playing_now {
        item.insert("listened_at".into(), json!(timestamp.unwrap_or_else(now_unix)));
    }
    item.insert("track_metadata".into(), Value::Object(metadata));
    json!({
        "listen_type": if playing_now { "playing_now" } else { "single" },
        "payload": [Value::Object(item)]
    })
}

// ---------------------------------------------------------------------------
// AudD recognition
// ---------------------------------------------------------------------------

pub const AUDD_ENDPOINT: &str = "https://api.audd.io/";

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RecognitionLink {
    pub service: String,
    pub url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RecognitionResult {
    pub artist: String,
    pub title: String,
    pub album: Option<String>,
    pub release_date: Option<String>,
    pub song_link: Option<String>,
    pub timecode: Option<String>,
    pub artwork: Option<String>,
    pub links: Vec<RecognitionLink>,
}

impl RecognitionResult {
    pub fn search_query(&self) -> String {
        format!("{} {}", self.artist, self.title).trim().to_string()
    }
}

/// Identify a recorded clip (WAV bytes) with AudD using the user's own token.
/// Returns `Ok(None)` when AudD recognised nothing.
pub fn recognize_audio(http: &Http, token: &str, wav_bytes: &[u8]) -> Result<Option<RecognitionResult>> {
    let token = normalize_token(token);
    if token.is_empty() {
        return Err(anyhow!("Add an AudD API token in Settings to use recognition."));
    }
    if wav_bytes.len() < 100 {
        return Err(anyhow!("The recording was empty. Try holding the phone closer to the music."));
    }
    let value = http.post_multipart(
        AUDD_ENDPOINT,
        &[h("Accept", "application/json"), h("User-Agent", APP_USER_AGENT)],
        &[
            ("api_token".into(), token),
            ("return".into(), "spotify,apple_music,deezer,musicbrainz".into()),
        ],
        "file",
        "polarb-recognition.wav",
        "audio/wav",
        wav_bytes,
    )?;
    parse_audd_response(&value)
}

fn parse_audd_response(value: &Value) -> Result<Option<RecognitionResult>> {
    let status = value.get("status").and_then(Value::as_str).unwrap_or("");
    if status == "error" {
        let error = value
            .get("error")
            .map(|error| {
                let code = error.get("error_code").map(|c| c.to_string()).unwrap_or_default();
                let message = error.get("error_message").and_then(Value::as_str).unwrap_or("AudD returned an error");
                if code.is_empty() {
                    message.to_string()
                } else {
                    format!("{message} (code {code})")
                }
            })
            .unwrap_or_else(|| "AudD returned an error".into());
        return Err(anyhow!("AudD: {error}"));
    }
    if status != "success" {
        return Err(anyhow!("AudD returned an unexpected response."));
    }
    let Some(result) = value.get("result").filter(|result| result.is_object()) else {
        return Ok(None);
    };
    let artist = result.get("artist").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let title = result.get("title").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if artist.is_empty() && title.is_empty() {
        return Ok(None);
    }
    let text_opt = |key: &str| {
        result
            .get(key)
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .filter(|value| !value.is_empty())
    };
    let mut links = Vec::new();
    let mut artwork = None;
    if let Some(spotify) = result.get("spotify").filter(|spotify| spotify.is_object()) {
        if let Some(url) = spotify
            .get("url")
            .and_then(Value::as_str)
            .or_else(|| spotify.get("external_urls").and_then(|urls| urls.get("spotify")).and_then(Value::as_str))
        {
            links.push(RecognitionLink { service: "Spotify".into(), url: url.to_string() });
        }
        if let Some(images) = spotify
            .get("album")
            .and_then(|album| album.get("images"))
            .and_then(Value::as_array)
        {
            if let Some(url) = images
                .iter()
                .filter_map(|image| image.get("url").and_then(Value::as_str))
                .next()
            {
                artwork = Some(url.to_string());
            }
        }
    }
    if let Some(apple) = result.get("apple_music").filter(|apple| apple.is_object()) {
        if let Some(url) = apple.get("url").and_then(Value::as_str) {
            links.push(RecognitionLink { service: "Apple Music".into(), url: url.to_string() });
        }
        if artwork.is_none() {
            if let Some(url) = apple
                .get("artwork")
                .and_then(|artwork| artwork.get("url"))
                .and_then(Value::as_str)
            {
                artwork = Some(url.replace("{w}x{h}", "600x600"));
            }
        }
    }
    if let Some(deezer) = result.get("deezer").filter(|deezer| deezer.is_object()) {
        if let Some(url) = deezer.get("link").and_then(Value::as_str) {
            links.push(RecognitionLink { service: "Deezer".into(), url: url.to_string() });
        }
        if artwork.is_none() {
            if let Some(url) = deezer.get("album").and_then(|album| album.get("cover_xl")).and_then(Value::as_str) {
                artwork = Some(url.to_string());
            }
        }
    }
    if let Some(musicbrainz) = result.get("musicbrainz").filter(|value| value.is_object()) {
        if let Some(id) = musicbrainz.get("id").and_then(Value::as_str) {
            links.push(RecognitionLink {
                service: "MusicBrainz".into(),
                url: format!("https://musicbrainz.org/recording/{id}"),
            });
        }
    }
    Ok(Some(RecognitionResult {
        artist,
        title,
        album: text_opt("album"),
        release_date: text_opt("release_date"),
        song_link: text_opt("song_link"),
        timecode: text_opt("timecode"),
        artwork,
        links,
    }))
}

// ---------------------------------------------------------------------------
// Discord bridge
// ---------------------------------------------------------------------------

/// Optional HTTP bridge for Discord Rich Presence (Android has no local
/// Discord IPC socket). The bridge receives JSON and updates presence there.
pub fn discord_presence_payload(track: &Track, position_secs: u64, is_playing: bool) -> Value {
    json!({
        "action": if is_playing { "presence" } else { "pause" },
        "service": "polarb",
        "track_key": track.key,
        "title": track.title,
        "artist": track.artist,
        "album": track.album,
        "duration_secs": track.duration,
        "position_secs": position_secs,
        "paused": !is_playing,
        "artwork": track.artwork_url(),
        "url": track.video_id.as_ref().map(|id| format!("https://music.youtube.com/watch?v={id}")),
        "timestamp": now_unix(),
    })
}

pub fn send_discord_presence(
    http: &Http,
    bridge_url: &str,
    track: &Track,
    position_secs: u64,
    is_playing: bool,
) -> Result<()> {
    let url = validate_bridge_url(bridge_url)?;
    let payload = discord_presence_payload(track, position_secs, is_playing);
    let value = http.post_json_lenient(
        &url,
        &[h("User-Agent", APP_USER_AGENT), h("Accept", "application/json")],
        &payload,
    )?;
    if let Some(ok) = value.get("ok").and_then(Value::as_bool) {
        if !ok {
            let error = value.get("error").and_then(Value::as_str).unwrap_or("bridge reported failure");
            return Err(anyhow!("Discord bridge: {error}"));
        }
    }
    Ok(())
}

pub fn clear_discord_presence(http: &Http, bridge_url: &str) -> Result<()> {
    let url = validate_bridge_url(bridge_url)?;
    let payload = json!({"action": "clear", "service": "polarb", "timestamp": now_unix()});
    http.post_json_lenient(
        &url,
        &[h("User-Agent", APP_USER_AGENT), h("Accept", "application/json")],
        &payload,
    )?;
    Ok(())
}

fn validate_bridge_url(bridge_url: &str) -> Result<String> {
    let url = bridge_url.trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(anyhow!("The Discord bridge URL must start with http:// or https://"));
    }
    Ok(url.to_string())
}

// ---------------------------------------------------------------------------
// Convenience: run all enabled scrobblers and return per-service errors
// ---------------------------------------------------------------------------

/// True when a play has been listened to long enough to count as a scrobble
/// (Last.fm rule: at least 30 seconds and half the track, or 4 minutes).
pub fn qualifies_for_scrobble(listened_secs: u32, duration_secs: u32) -> bool {
    if duration_secs == 0 {
        return listened_secs >= 30;
    }
    if duration_secs <= 30 {
        return listened_secs >= duration_secs / 2;
    }
    let half = (duration_secs + 1) / 2;
    listened_secs >= half.min(240)
}

/// Send "now playing" to every enabled service; returns human-readable errors.
pub fn now_playing_all(settings: &Settings, track: &Track) -> Vec<String> {
    let mut errors = Vec::new();
    if settings.lastfm_enabled && !settings.lastfm_session_key.is_empty() {
        let lastfm = LastFm::new(&settings.lastfm_api_key, &settings.lastfm_api_secret, &settings.lastfm_session_key);
        if let Err(error) = lastfm.update_now_playing(track) {
            errors.push(error.to_string());
        }
    }
    if settings.listenbrainz_enabled && !settings.listenbrainz_token.is_empty() {
        let listenbrainz = ListenBrainz::new(&settings.listenbrainz_token);
        if let Err(error) = listenbrainz.submit_playing_now(track) {
            errors.push(error.to_string());
        }
    }
    errors
}

/// Submit a finished scrobble to every enabled service; returns errors.
pub fn scrobble_all(settings: &Settings, track: &Track, timestamp: u64) -> Vec<String> {
    let mut errors = Vec::new();
    if settings.lastfm_enabled && !settings.lastfm_session_key.is_empty() {
        let lastfm = LastFm::new(&settings.lastfm_api_key, &settings.lastfm_api_secret, &settings.lastfm_session_key);
        if let Err(error) = lastfm.scrobble(track, timestamp) {
            errors.push(error.to_string());
        }
    }
    if settings.listenbrainz_enabled && !settings.listenbrainz_token.is_empty() {
        let listenbrainz = ListenBrainz::new(&settings.listenbrainz_token);
        if let Err(error) = listenbrainz.submit_listen(track, timestamp) {
            errors.push(error.to_string());
        }
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> Track {
        let mut track = Track::yt("abc", "Song", "Artist");
        track.album = Some("Album".into());
        track.duration = 200;
        track
    }

    #[test]
    fn lastfm_signature_matches_reference() {
        let params = vec![
            ("method".to_string(), "track.scrobble".to_string()),
            ("api_key".to_string(), "abc".to_string()),
            ("sk".to_string(), "xyz".to_string()),
            ("artist".to_string(), "Artist".to_string()),
            ("track".to_string(), "Song".to_string()),
            ("timestamp".to_string(), "1700000000".to_string()),
            ("format".to_string(), "json".to_string()),
        ];
        assert_eq!(lastfm_signature(&params, "secret"), "85f5bc15a6a70a968902828e28097fe6");
    }

    #[test]
    fn lastfm_auth_url() {
        assert_eq!(
            LastFm::auth_url("abc", "tok"),
            "https://www.last.fm/api/auth/?api_key=abc&token=tok"
        );
    }

    #[test]
    fn listenbrainz_payload_shapes() {
        let track = track();
        let now_playing = listenbrainz_payload(&track, None, true);
        assert_eq!(now_playing["listen_type"], "playing_now");
        assert!(now_playing["payload"][0].get("listened_at").is_none());
        assert_eq!(now_playing["payload"][0]["track_metadata"]["artist_name"], "Artist");
        assert_eq!(now_playing["payload"][0]["track_metadata"]["additional_info"]["duration_ms"], 200_000);

        let single = listenbrainz_payload(&track, Some(1_700_000_000), false);
        assert_eq!(single["listen_type"], "single");
        assert_eq!(single["payload"][0]["listened_at"], 1_700_000_000u64);
    }

    #[test]
    fn audd_success_and_none_and_error() {
        let response = json!({
            "status": "success",
            "result": {
                "artist": "Rick Astley",
                "title": "Never Gonna Give You Up",
                "album": "Whenever You Need Somebody",
                "release_date": "1987-11-12",
                "song_link": "https://listen.tidal.com/track/1",
                "timecode": "00:45",
                "spotify": {"url": "https://open.spotify.com/track/x", "album": {"images": [{"url": "https://i.scdn.co/image/a"}]}},
                "apple_music": {"url": "https://music.apple.com/song/x", "artwork": {"url": "https://is1.mzstatic.com/{w}x{h}.jpg"}},
                "musicbrainz": {"id": "rec-1"}
            }
        });
        let result = parse_audd_response(&response).unwrap().unwrap();
        assert_eq!(result.artist, "Rick Astley");
        assert_eq!(result.title, "Never Gonna Give You Up");
        assert_eq!(result.artwork.as_deref(), Some("https://i.scdn.co/image/a"));
        assert_eq!(result.links.len(), 3);
        assert!(result.links.iter().any(|link| link.service == "MusicBrainz" && link.url.ends_with("/rec-1")));

        let none = parse_audd_response(&json!({"status": "success", "result": null})).unwrap();
        assert!(none.is_none());

        let error = parse_audd_response(&json!({
            "status": "error",
            "error": {"error_code": 901, "error_message": "Invalid token"}
        }))
        .unwrap_err()
        .to_string();
        assert!(error.contains("Invalid token"));
        assert!(error.contains("901"));
    }

    #[test]
    fn recognition_search_query() {
        let result = RecognitionResult {
            artist: "Artist".into(),
            title: "Title".into(),
            ..Default::default()
        };
        assert_eq!(result.search_query(), "Artist Title");
    }

    #[test]
    fn discord_payloads() {
        let track = track();
        let payload = discord_presence_payload(&track, 42, true);
        assert_eq!(payload["action"], "presence");
        assert_eq!(payload["paused"], false);
        assert_eq!(payload["url"], "https://music.youtube.com/watch?v=abc");
        let paused = discord_presence_payload(&track, 42, false);
        assert_eq!(paused["action"], "pause");
        assert!(validate_bridge_url("ftp://bridge").is_err());
        assert!(validate_bridge_url("http://192.168.1.5:8765/presence").is_ok());
    }

    #[test]
    fn scrobble_threshold() {
        assert!(!qualifies_for_scrobble(10, 200));
        assert!(qualifies_for_scrobble(100, 200));
        // For a 10-minute track the rule is "4 minutes or half", whichever comes first.
        assert!(!qualifies_for_scrobble(130, 600));
        assert!(qualifies_for_scrobble(240, 600));
        assert!(qualifies_for_scrobble(15, 20));
        assert!(!qualifies_for_scrobble(5, 0));
    }
}
