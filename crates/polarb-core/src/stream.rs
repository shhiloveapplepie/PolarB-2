//! Audio stream resolution via YouTube's InnerTube player endpoint.
//!
//! The VisionOS client currently returns direct audio URLs without requiring a
//! PO token. If YouTube changes that, `resolve_audio` returns a clear error and
//! the UI shows it; there is no bundled fallback that bypasses YouTube's rules.

use anyhow::{anyhow, Result};
use serde_json::{json, Value};

use crate::http::{h, Headers, Http};
use crate::util::{first_node, now_unix};

const PLAYER_KEY: &str = "AIzaSyAO_FJ2SlqU8Q4STEHLGCilw_Y9_11qcW8";
const VISIONOS_VERSION: &str = "1.02";
const VISIONOS_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";
const IOS_PRODUCER_VERSION: &str = "0.147.945";
const IOS_PRODUCER_UA: &str =
    "com.google.ios.youtubeproducer/0.147.945 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)";

/// InnerTube clients tried in order. VisionOS gives the highest-quality direct
/// audio (Opus up to ~160 kbps) when YouTube doesn't demand a sign-in check;
/// IOS_PRODUCER is the reliable fallback that returns direct AAC (itags 139/140).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerClient {
    VisionOs,
    IosProducer,
}

impl PlayerClient {
    fn label(self) -> &'static str {
        match self {
            PlayerClient::VisionOs => "VisionOS",
            PlayerClient::IosProducer => "iOS producer",
        }
    }

    fn version(self) -> &'static str {
        match self {
            PlayerClient::VisionOs => VISIONOS_VERSION,
            PlayerClient::IosProducer => IOS_PRODUCER_VERSION,
        }
    }

    fn client_number(self) -> &'static str {
        match self {
            PlayerClient::VisionOs => "101",
            PlayerClient::IosProducer => "92",
        }
    }

    fn user_agent(self) -> &'static str {
        match self {
            PlayerClient::VisionOs => VISIONOS_UA,
            PlayerClient::IosProducer => IOS_PRODUCER_UA,
        }
    }

    fn client_context(self) -> Value {
        match self {
            PlayerClient::VisionOs => json!({
                "clientName": "VISIONOS",
                "clientVersion": VISIONOS_VERSION,
                "deviceMake": "Apple",
                "deviceModel": "RealityDevice17,1",
                "userAgent": VISIONOS_UA,
                "osName": "visionOS",
                "osVersion": "26.5.23O471",
                "hl": "en",
                "gl": "US",
            }),
            PlayerClient::IosProducer => json!({
                "clientName": "IOS_PRODUCER",
                "clientVersion": IOS_PRODUCER_VERSION,
                "deviceMake": "Apple",
                "deviceModel": "iPhone16,2",
                "userAgent": IOS_PRODUCER_UA,
                "osName": "iPhone",
                "osVersion": "18.3.2.22D82",
                "hl": "en",
                "gl": "US",
            }),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct StreamInfo {
    pub url: String,
    pub mime: String,
    pub itag: u32,
    pub bitrate: u32,
    pub codec: String,
    pub loudness_db: Option<f64>,
    /// Absolute integrated loudness in LUFS when YouTube reports it.
    pub absolute_lufs: Option<f64>,
    pub expires_at: Option<u64>,
    pub duration_secs: Option<u32>,
    pub title: Option<String>,
    pub author: Option<String>,
    pub resolved_at: u64,
}

impl StreamInfo {
    /// Gain in dB needed to hit `target_lufs` using the YouTube loudness hint.
    /// YouTube's `loudnessDb` is relative to -14 LUFS, so absolute loudness is
    /// `-14 + loudnessDb`; positive `loudnessDb` means the track is hotter than
    /// the reference and should be turned down.
    pub fn gain_db_for_target(&self, target_lufs: f32) -> f32 {
        let absolute = self.absolute_lufs.or_else(|| self.loudness_db.map(|db| -14.0 + db));
        match absolute {
            Some(lufs) => (target_lufs as f64 - lufs) as f32,
            None => 0.0,
        }
    }

    /// True when the stream URL is close to expiry (or its signed date passed).
    pub fn is_stale(&self, now: u64) -> bool {
        if let Some(expires_at) = self.expires_at {
            return now + 120 >= expires_at;
        }
        now > self.resolved_at + 5 * 3600
    }
}

fn player_headers(client: PlayerClient) -> Headers {
    vec![
        h("Content-Type", "application/json"),
        h("Accept", "application/json"),
        h("User-Agent", client.user_agent()),
        h("X-YouTube-Client-Name", client.client_number()),
        h("X-YouTube-Client-Version", client.version()),
        h("Origin", "https://www.youtube.com"),
        h("Referer", "https://www.youtube.com/"),
        h("Accept-Language", "en-US,en;q=0.9"),
    ]
}

fn player_payload(client: PlayerClient, video_id: &str) -> Value {
    let mut context = json!({ "client": client.client_context() });
    if client == PlayerClient::VisionOs {
        context["user"] = json!({ "lockedSafetyMode": false });
        context["request"] = json!({ "useSsl": true });
    }
    json!({
        "context": context,
        "videoId": video_id,
        "contentCheckOk": true,
        "racyCheckOk": true,
    })
}

fn resolve_with_client(
    http: &Http,
    client: PlayerClient,
    video_id: &str,
    prefer_high_quality: bool,
    now: u64,
) -> Result<StreamInfo> {
    let url = format!("https://www.youtube.com/youtubei/v1/player?key={PLAYER_KEY}&prettyPrint=false");
    let data = http.post_json(&url, &player_headers(client), &player_payload(client, video_id))?;
    parse_player_response_at(&data, prefer_high_quality, now)
}

/// Resolve a playable audio URL for a YouTube video id. Tries VisionOS first
/// and falls back to the iOS producer client; the returned `StreamInfo` is
/// independent of which client supplied it.
pub fn resolve_audio(http: &Http, video_id: &str, prefer_high_quality: bool) -> Result<StreamInfo> {
    let video_id = video_id.trim();
    if video_id.is_empty() || video_id.len() > 20 {
        return Err(anyhow!("Invalid video id"));
    }
    let now = now_unix();
    let mut errors: Vec<String> = Vec::new();
    for client in [PlayerClient::VisionOs, PlayerClient::IosProducer] {
        match resolve_with_client(http, client, video_id, prefer_high_quality, now) {
            Ok(info) => return Ok(info),
            Err(error) => errors.push(format!("{}: {error}", client.label())),
        }
    }
    Err(anyhow!("Could not resolve audio for this track. {}", errors.join(" · ")))
}

/// Parse the InnerTube `player` response using the current time for expiry.
pub fn parse_player_response(data: &Value, prefer_high_quality: bool) -> Result<StreamInfo> {
    parse_player_response_at(data, prefer_high_quality, now_unix())
}

/// Googlevideo URLs carry their expiry either as `/expire/<unix>/` or as an
/// `expire=<unix>` query parameter.
fn parse_url_expiry(url: &str) -> Option<u64> {
    if let Some(rest) = url.split("expire/").nth(1) {
        if let Some(value) = rest.split(['/', '?', '&']).next() {
            if let Ok(seconds) = value.parse::<u64>() {
                return Some(seconds);
            }
        }
    }
    if let Some(rest) = url.split("expire=").nth(1) {
        if let Some(value) = rest.split('&').next() {
            if let Ok(seconds) = value.parse::<u64>() {
                return Some(seconds);
            }
        }
    }
    None
}

fn parse_player_response_at(data: &Value, prefer_high_quality: bool, now: u64) -> Result<StreamInfo> {
    if let Some(status) = data.get("playabilityStatus") {
        let state = status.get("status").and_then(Value::as_str).unwrap_or("UNKNOWN");
        if state != "OK" {
            let reason = first_node(status, "reason")
                .and_then(Value::as_str)
                .or_else(|| first_node(status, "subreason").and_then(Value::as_str))
                .unwrap_or("This track can't be played with this account or region.");
            let suffix = match state {
                "LOGIN_REQUIRED" => " Sign in on YouTube Music and try again.",
                "AGE_CHECK_REQUIRED" => " It is age restricted on YouTube Music.",
                "UNPLAYABLE" => " It may be region locked or removed.",
                "ERROR" => " YouTube Music returned an error for this track.",
                _ => "",
            };
            return Err(anyhow!("{reason}.{suffix}"));
        }
    }

    let streaming = data
        .get("streamingData")
        .ok_or_else(|| anyhow!("YouTube Music didn't return a stream for this track."))?;
    let formats: Vec<&Value> = streaming
        .get("adaptiveFormats")
        .and_then(Value::as_array)
        .map(|items| items.iter().collect())
        .or_else(|| {
            streaming
                .get("formats")
                .and_then(Value::as_array)
                .map(|items| items.iter().collect())
        })
        .unwrap_or_default();

    let mut candidates: Vec<StreamInfo> = Vec::new();
    for format in formats {
        let mime = format.get("mimeType").and_then(Value::as_str).unwrap_or_default().to_string();
        if !mime.starts_with("audio/") {
            continue;
        }
        let Some(url) = format
            .get("url")
            .and_then(Value::as_str)
            .filter(|value| value.starts_with("https://"))
        else {
            // Cipher-only formats need signature solving; VisionOS normally
            // returns plain URLs, so skip these instead of guessing.
            continue;
        };
        let codec = mime
            .split("codecs=")
            .nth(1)
            .map(|value| value.trim_matches('"').replace('"', ""))
            .unwrap_or_default();
        let bitrate = format
            .get("bitrate")
            .and_then(Value::as_u64)
            .or_else(|| format.get("averageBitrate").and_then(Value::as_u64))
            .unwrap_or(0) as u32;
        let itag = format
            .get("itag")
            .and_then(Value::as_u64)
            .or_else(|| format.get("formatId").and_then(Value::as_str).and_then(|s| s.parse().ok()))
            .unwrap_or(0) as u32;
        let expires_at = format
            .get("url")
            .and_then(Value::as_str)
            .and_then(parse_url_expiry);
        let duration_secs = format
            .get("approxDurationMs")
            .and_then(|value| value.as_str().and_then(|s| s.parse::<f64>().ok()).or_else(|| value.as_f64()))
            .map(|ms| (ms / 1000.0).round() as u32)
            .filter(|value| *value > 0);
        candidates.push(StreamInfo {
            url: url.to_string(),
            mime,
            itag,
            bitrate,
            codec,
            expires_at,
            duration_secs,
            resolved_at: now,
            ..Default::default()
        });
    }

    if candidates.is_empty() {
        return Err(anyhow!(
            "This track has no direct audio stream available. It may be a live stream, a Short, or a members-only upload."
        ));
    }

    // Prefer AAC (mp4a) slightly over Opus at equal bitrate because it is the
    // most predictable on Android devices; choose the highest or lowest
    // bitrate based on the user's quality setting.
    let score = |candidate: &StreamInfo| -> i64 {
        let bitrate = candidate.bitrate as i64;
        let bonus = if candidate.mime.contains("mp4") { 6_000 } else { 0 };
        if prefer_high_quality {
            bitrate + bonus
        } else {
            // Lowest acceptable bitrate, still preferring AAC for compatibility.
            -(bitrate.max(48_000)) + bonus
        }
    };

    let chosen = candidates
        .into_iter()
        .max_by_key(score)
        .ok_or_else(|| anyhow!("No audio format could be selected."))?;
    let mut chosen = chosen;

    // Loudness hints and title live alongside streamingData.
    if let Some(audio_config) = data.get("playerConfig").and_then(|config| config.get("audioConfig")) {
        if let Some(value) = audio_config.get("loudnessDb") {
            chosen.loudness_db = value.as_f64().or_else(|| value.as_str().and_then(|s| s.parse().ok()));
        }
        if let Some(value) = audio_config.get("trackAbsoluteLoudnessLkfs") {
            chosen.absolute_lufs = value.as_f64().or_else(|| value.as_str().and_then(|s| s.parse().ok()));
        }
    }
    if let Some(details) = data.get("videoDetails") {
        chosen.title = details.get("title").and_then(Value::as_str).map(ToString::to_string);
        chosen.author = details.get("author").and_then(Value::as_str).map(ToString::to_string);
        if chosen.duration_secs.is_none() {
            chosen.duration_secs = details
                .get("lengthSeconds")
                .and_then(|value| value.as_str().and_then(|s| s.parse::<u32>().ok()).or_else(|| value.as_u64().map(|v| v as u32)));
        }
    }
    Ok(chosen)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Value {
        json!({
            "playabilityStatus": {"status": "OK"},
            "streamingData": {
                "adaptiveFormats": [
                    {"itag": 139, "mimeType": "audio/mp4; codecs=\"mp4a.40.5\"", "bitrate": 49000, "url": "https://example.com/a?expire/1799999999/x"},
                    {"itag": 251, "mimeType": "audio/webm; codecs=\"opus\"", "bitrate": 160000, "url": "https://example.com/b?expire/1799999999/x"},
                    {"itag": 140, "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "bitrate": 130000, "url": "https://example.com/c?expire/1799999999/x"},
                    {"itag": 18, "mimeType": "video/mp4; codecs=\"avc1.42001E, mp4a.40.2\"", "bitrate": 500000, "url": "https://example.com/d"}
                ]
            },
            "playerConfig": {
                "audioConfig": {"loudnessDb": 1.5, "trackAbsoluteLoudnessLkfs": -12.5}
            },
            "videoDetails": {"title": "Song", "author": "Artist", "lengthSeconds": "201"}
        })
    }

    #[test]
    fn picks_best_audio_format() {
        let high = parse_player_response(&fixture(), true).unwrap();
        assert_eq!(high.itag, 251);
        assert_eq!(high.duration_secs, Some(201));
        assert_eq!(high.expires_at, Some(1_799_999_999));
        assert_eq!(high.title.as_deref(), Some("Song"));
        assert!((high.gain_db_for_target(-14.0) - (-1.5)).abs() < 0.001);

        let low = parse_player_response(&fixture(), false).unwrap();
        assert_eq!(low.itag, 139);
    }

    #[test]
    fn reports_playability_errors() {
        let data = json!({"playabilityStatus": {"status": "UNPLAYABLE", "reason": "Video unavailable"}});
        let err = parse_player_response(&data, true).unwrap_err().to_string();
        assert!(err.contains("Video unavailable"));
        assert!(err.contains("region locked"));
    }

    #[test]
    fn parses_both_url_expiry_shapes() {
        assert_eq!(parse_url_expiry("https://x/videoplayback?expire/1799999999/x"), Some(1_799_999_999));
        assert_eq!(parse_url_expiry("https://x/videoplayback?expire=1799999998&itag=140"), Some(1_799_999_998));
        assert_eq!(parse_url_expiry("https://x/videoplayback?itag=140"), None);
    }

    #[test]
    fn handles_missing_streams() {
        let data = json!({"playabilityStatus": {"status": "OK"}, "streamingData": {}});
        let err = parse_player_response(&data, true).unwrap_err().to_string();
        assert!(err.contains("no direct audio stream"));
    }
}
