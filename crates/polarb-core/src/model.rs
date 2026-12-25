//! Plain data types shared by the Android UI, storage and network layers.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Local,
    YouTube,
}

impl Default for Source {
    fn default() -> Self {
        Source::YouTube
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ArtistRef {
    pub name: String,
    #[serde(default)]
    pub id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct Track {
    /// Stable key: `yt:<videoId>` or `local:<mediaId>`.
    pub key: String,
    pub source: Source,
    pub title: String,
    pub artist: String,
    pub artists: Vec<ArtistRef>,
    pub album: Option<String>,
    pub album_id: Option<String>,
    pub artist_id: Option<String>,
    /// Duration in seconds.
    pub duration: u32,
    pub video_id: Option<String>,
    pub media_id: Option<String>,
    /// Playable local URI (`content://...`).
    pub uri: Option<String>,
    /// Local file path, used for sidecar `.lrc` lookup.
    pub path: Option<String>,
    pub thumbnail: Option<String>,
    pub local_art: Option<String>,
    pub year: Option<u32>,
    pub track_no: Option<u32>,
    pub is_video: bool,
}

impl Track {
    pub fn yt(video_id: &str, title: &str, artist: &str) -> Self {
        Self {
            key: format!("yt:{video_id}"),
            source: Source::YouTube,
            title: title.to_string(),
            artist: artist.to_string(),
            video_id: Some(video_id.to_string()),
            thumbnail: Some(format!("https://i.ytimg.com/vi/{video_id}/hqdefault.jpg")),
            ..Default::default()
        }
    }

    pub fn local(media_id: &str, title: &str, artist: &str) -> Self {
        Self {
            key: format!("local:{media_id}"),
            source: Source::Local,
            title: title.to_string(),
            artist: artist.to_string(),
            media_id: Some(media_id.to_string()),
            ..Default::default()
        }
    }

    pub fn is_local(&self) -> bool {
        self.source == Source::Local
    }

    pub fn artwork_url(&self) -> Option<&str> {
        self.thumbnail.as_deref().or(self.local_art.as_deref())
    }

    /// Subtitle used in compact rows.
    pub fn subtitle(&self) -> String {
        match &self.album {
            Some(album) if !album.is_empty() => format!("{} • {}", self.artist, album),
            _ => self.artist.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PlaylistSource {
    Local,
    YouTube,
}

impl Default for PlaylistSource {
    fn default() -> Self {
        PlaylistSource::Local
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Playlist {
    pub id: String,
    pub title: String,
    pub description: Option<String>,
    pub thumbnail: Option<String>,
    pub owner: Option<String>,
    pub source: PlaylistSource,
    pub remote_id: Option<String>,
    pub track_count: Option<u32>,
    pub tracks: Vec<Track>,
    pub created_at: u64,
    pub updated_at: u64,
}

impl Playlist {
    pub fn count(&self) -> u32 {
        if self.source == PlaylistSource::YouTube && self.tracks.is_empty() {
            self.track_count.unwrap_or(0)
        } else {
            self.tracks.len() as u32
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum YtCardKind {
    Album,
    Artist,
    Playlist,
    Song,
    Video,
    Mix,
    Other,
}

impl Default for YtCardKind {
    fn default() -> Self {
        YtCardKind::Other
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct YtCard {
    /// Browse id (`MPRE...`, `UC...`, `VL...`) or video id for songs/videos.
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub thumbnail: Option<String>,
    pub kind: YtCardKind,
    pub video_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SearchResults {
    pub songs: Vec<Track>,
    pub videos: Vec<Track>,
    pub albums: Vec<YtCard>,
    pub artists: Vec<YtCard>,
    pub playlists: Vec<YtCard>,
}

impl SearchResults {
    pub fn is_empty(&self) -> bool {
        self.songs.is_empty()
            && self.videos.is_empty()
            && self.albums.is_empty()
            && self.artists.is_empty()
            && self.playlists.is_empty()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Album {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub artist_id: Option<String>,
    pub artists: Vec<ArtistRef>,
    pub year: Option<u32>,
    pub thumbnail: Option<String>,
    pub description: Option<String>,
    pub tracks: Vec<Track>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ArtistPage {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub thumbnail: Option<String>,
    pub banner: Option<String>,
    pub listeners: Option<String>,
    pub top_songs: Vec<Track>,
    pub albums: Vec<YtCard>,
    pub singles: Vec<YtCard>,
    pub playlists: Vec<YtCard>,
    pub related: Vec<YtCard>,
    pub videos: Vec<YtCard>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct YtHomeShelf {
    pub title: String,
    pub subtitle: Option<String>,
    pub items: Vec<YtCard>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct YtLibrary {
    pub account_id: String,
    pub playlists: Vec<YtCard>,
    pub liked: Vec<Track>,
    pub subscriptions: Vec<YtCard>,
    pub home: Vec<YtHomeShelf>,
    pub synced_at: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct LyricWord {
    /// Start time of this word/syllable in milliseconds.
    pub start_ms: Option<u64>,
    /// End time in milliseconds when the provider gives one.
    pub end_ms: Option<u64>,
    /// Word text as sung (may include trailing spaces / punctuation).
    pub text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct LyricLine {
    pub time_ms: Option<u64>,
    /// End time of the line in milliseconds when known.
    pub end_ms: Option<u64>,
    pub text: String,
    pub translation: Option<String>,
    pub romanization: Option<String>,
    /// Per-word / per-syllable timings for karaoke-style highlighting.
    pub words: Vec<LyricWord>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct LyricsDoc {
    pub track_key: String,
    pub source: String,
    pub synced: bool,
    pub instrumental: bool,
    pub lines: Vec<LyricLine>,
    pub fetched_at: u64,
}

impl LyricsDoc {
    pub fn active_line(&self, position_ms: u64) -> Option<usize> {
        if !self.synced {
            return None;
        }
        let mut current = None;
        for (index, line) in self.lines.iter().enumerate() {
            match line.time_ms {
                Some(time) if time <= position_ms + 150 => current = Some(index),
                _ => {}
            }
        }
        current
    }

    pub fn has_translation(&self) -> bool {
        self.lines.iter().any(|line| line.translation.is_some())
    }

    pub fn has_romanization(&self) -> bool {
        self.lines.iter().any(|line| line.romanization.is_some())
    }

    pub fn has_word_timing(&self) -> bool {
        self.lines
            .iter()
            .any(|line| line.words.iter().any(|word| word.start_ms.is_some()))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct Account {
    pub id: String,
    pub name: String,
    pub handle: Option<String>,
    pub photo: Option<String>,
    /// Raw Cookie header captured from the user's own YouTube Music session.
    pub cookie: String,
    pub added_at: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AccountsFile {
    pub accounts: Vec<Account>,
    pub active_id: Option<String>,
}

impl AccountsFile {
    pub fn active(&self) -> Option<&Account> {
        self.active_id
            .as_ref()
            .and_then(|id| self.accounts.iter().find(|account| &account.id == id))
            .or_else(|| self.accounts.first())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AccountInfo {
    pub name: String,
    pub handle: Option<String>,
    pub photo: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PlayEvent {
    pub ts: u64,
    pub track_key: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub thumbnail: Option<String>,
    pub source: Source,
    pub duration: u32,
    pub listened_secs: u32,
}

impl PlayEvent {
    pub fn from_track(track: &Track, ts: u64, listened_secs: u32) -> Self {
        Self {
            ts,
            track_key: track.key.clone(),
            title: track.title.clone(),
            artist: track.artist.clone(),
            album: track.album.clone(),
            thumbnail: track.thumbnail.clone(),
            source: track.source,
            duration: track.duration,
            listened_secs,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PendingScrobble {
    pub id: String,
    pub ts: u64,
    pub track_key: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration: u32,
    pub service: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct YtCache {
    pub library: std::collections::HashMap<String, YtLibrary>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    // Appearance
    pub theme: String,
    pub dynamic_colors: bool,
    pub accent: String,
    pub player_style: String,
    pub background_style: String,
    pub font_scale: f32,
    pub animations: bool,
    // Playback
    pub yt_enabled: bool,
    pub yt_language: String,
    pub yt_region: String,
    pub prefer_high_quality: bool,
    pub speed: f32,
    pub tempo: f32,
    pub pitch_semitones: f32,
    pub crossfade_secs: f32,
    pub normalize_loudness: bool,
    pub normalization_target_lufs: f32,
    pub eq_enabled: bool,
    pub eq_preset: String,
    pub eq_bands: [f32; 10],
    pub bass_boost: f32,
    // Lyrics
    pub lyrics_translate: bool,
    pub lyrics_romanize: bool,
    pub lyrics_target_lang: String,
    pub lyrics_order: String,
    pub lyrics_off: String,
    // Privacy
    pub private_session: bool,
    pub save_history: bool,
    // Integrations
    pub lastfm_enabled: bool,
    pub lastfm_api_key: String,
    pub lastfm_api_secret: String,
    pub lastfm_session_key: String,
    pub lastfm_username: String,
    pub listenbrainz_enabled: bool,
    pub listenbrainz_token: String,
    pub listenbrainz_username: String,
    pub discord_enabled: bool,
    pub discord_bridge_url: String,
    pub audd_token: String,
    // Misc
    pub onboarding_done: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "dark".into(),
            dynamic_colors: true,
            accent: "#ff8fb1".into(),
            player_style: "vinyl".into(),
            background_style: "aurora".into(),
            font_scale: 1.0,
            animations: true,
            yt_enabled: true,
            yt_language: "en".into(),
            yt_region: "US".into(),
            prefer_high_quality: true,
            speed: 1.0,
            tempo: 1.0,
            pitch_semitones: 0.0,
            crossfade_secs: 4.0,
            normalize_loudness: true,
            normalization_target_lufs: -14.0,
            eq_enabled: false,
            eq_preset: "Flat".into(),
            eq_bands: [0.0; 10],
            bass_boost: 0.0,
            lyrics_translate: false,
            lyrics_romanize: false,
            lyrics_target_lang: "en".into(),
            lyrics_order: String::new(),
            lyrics_off: String::new(),
            private_session: false,
            save_history: true,
            lastfm_enabled: false,
            lastfm_api_key: String::new(),
            lastfm_api_secret: String::new(),
            lastfm_session_key: String::new(),
            lastfm_username: String::new(),
            listenbrainz_enabled: false,
            listenbrainz_token: String::new(),
            listenbrainz_username: String::new(),
            discord_enabled: false,
            discord_bridge_url: String::new(),
            audd_token: String::new(),
            onboarding_done: false,
        }
    }
}

impl Settings {
    pub fn audio_controls_active(&self) -> bool {
        (self.speed - 1.0).abs() > 0.001
            || (self.tempo - 1.0).abs() > 0.001
            || self.pitch_semitones.abs() > 0.01
    }
}
