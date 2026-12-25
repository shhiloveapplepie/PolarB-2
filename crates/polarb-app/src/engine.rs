//! Shared engine: background jobs, playback queue/resolution, stats and
//! scrobbling. The engine is owned by `Arc` and shared between the egui UI
//! thread and the JNI callback threads spawned by Android.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use eframe::egui;
use polarb_core::http::{h, Http};
use polarb_core::import::{self, ImportedPlaylist};
use polarb_core::lyrics::{self, LyricsOptions};
use polarb_core::model::*;
use polarb_core::palette::{self, Palette};
use polarb_core::scrobble::{
    self, LastFm, LastFmSession, ListenBrainz, ListenBrainzUser, RecognitionResult,
};
use polarb_core::store::Store;
use polarb_core::stream;
use polarb_core::util::{now_unix, short_hash};
use polarb_core::ytmusic::{SearchFilter, YtMusic};

use crate::platform;

static ENGINE: OnceLock<Arc<Engine>> = OnceLock::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

impl RepeatMode {
    pub fn next(self) -> Self {
        match self {
            RepeatMode::Off => RepeatMode::All,
            RepeatMode::All => RepeatMode::One,
            RepeatMode::One => RepeatMode::Off,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            RepeatMode::Off => "Repeat off",
            RepeatMode::All => "Repeat queue",
            RepeatMode::One => "Repeat one",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Idle,
    Loading,
    Playing,
    Paused,
    Ended,
    Error,
}

#[derive(Clone, Default)]
pub struct Playback {
    pub queue: Vec<Track>,
    pub index: usize,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub current: Option<Track>,
    pub phase: Phase,
    pub paused: bool,
    pub error: Option<String>,
    pub request_seq: u64,
    pub end_handled_seq: u64,
    pub started_at: u64,
    pub history: Vec<usize>,
    pub context: String,
    pub volume: f32,
    pub bitrate: u32,
    pub itag: u32,
}

impl Playback {
    fn new() -> Self {
        Self { volume: 1.0, ..Default::default() }
    }
}

#[derive(Debug)]
pub enum Job {
    Home { account_id: String },
    YtLibrary { account: Account },
    Search { query: String, filter: SearchFilter },
    Album { id: String },
    Artist { id: String },
    Playlist { id: String, account: Option<Account> },
    Lyrics { track: Track, translate: bool, romanize: bool, lang: String },
    Art { url: String },
    ScanLocal,
    ImportText { input: String, name: String },
    ImportYt { draft: ImportedPlaylist },
    Recognize { token: String },
    RefreshAccount { account: Account },
    LastFmToken { api_key: String },
    LastFmSession { api_key: String, api_secret: String, token: String },
    ListenBrainzValidate { token: String },
    NowPlaying { track: Track },
    Scrobble { track: Track, ts: u64 },
    RetryPending,
    Like { account: Account, video_id: String, liked: bool },
}

#[derive(Debug, Clone)]
pub enum UiEvent {
    Toast(String),
    Error(String),
    Home { account_id: String, result: Result<Vec<YtHomeShelf>, String> },
    YtLibrary { account_id: String, result: Result<YtLibrary, String> },
    Search { query: String, filter: SearchFilter, result: Result<SearchResults, String> },
    Album { id: String, result: Result<Album, String> },
    Artist { id: String, result: Result<ArtistPage, String> },
    Playlist { id: String, result: Result<Playlist, String> },
    Lyrics { key: String, result: Result<Option<LyricsDoc>, String> },
    Art { url: String, palette: Option<Palette> },
    LocalScanned { tracks: Vec<Track>, error: Option<String> },
    ImportDraft { result: Result<ImportedPlaylist, String> },
    ImportYtProgress { done: usize, total: usize, title: String },
    ImportYtDone { result: Result<Playlist, String> },
    Recognize { result: Result<Option<RecognitionResult>, String> },
    PlaybackError(String),
    PlaybackStarted { key: String },
    PlaybackStopped,
    AccountInfo { id: String, result: Result<AccountInfo, String> },
    LastFmToken { result: Result<String, String> },
    LastFmSession { result: Result<LastFmSession, String> },
    ListenBrainz { result: Result<ListenBrainzUser, String> },
    PendingChanged,
    ScrobbleResult { errors: Vec<String> },
    LikeDone { video_id: String, liked: bool, error: Option<String> },
}

pub struct Engine {
    pub store: Store,
    pub http: Http,
    pub settings: Mutex<Settings>,
    pub accounts: Mutex<AccountsFile>,
    pub playback: Mutex<Playback>,
    tx: Mutex<Sender<UiEvent>>,
    pub ctx: Mutex<Option<egui::Context>>,
    jobs: Mutex<Option<Sender<Job>>>,
}

impl Engine {
    pub fn new(store: Store, tx: Sender<UiEvent>) -> Arc<Self> {
        let settings = store.settings();
        let accounts = store.accounts();
        let engine = Arc::new(Self {
            store,
            http: Http::new(),
            settings: Mutex::new(settings),
            accounts: Mutex::new(accounts),
            playback: Mutex::new(Playback::new()),
            tx: Mutex::new(tx),
            ctx: Mutex::new(None),
            jobs: Mutex::new(None),
        });
        let (job_tx, job_rx) = mpsc::channel::<Job>();
        let job_rx = Arc::new(Mutex::new(job_rx));
        for index in 0..3 {
            let rx: Arc<Mutex<Receiver<Job>>> = Arc::clone(&job_rx);
            let eng = Arc::clone(&engine);
            let _ = thread::Builder::new()
                .name(format!("polarb-worker-{index}"))
                .spawn(move || loop {
                    let job = {
                        let guard = rx.lock().unwrap();
                        guard.recv()
                    };
                    match job {
                        Ok(job) => run_job(&eng, job),
                        Err(_) => break,
                    }
                });
        }
        *engine.jobs.lock().unwrap() = Some(job_tx);
        let _ = ENGINE.set(Arc::clone(&engine));
        engine
    }

    pub fn set_ctx(&self, ctx: egui::Context) {
        *self.ctx.lock().unwrap() = Some(ctx);
    }

    pub fn wake(&self) {
        if let Some(ctx) = self.ctx.lock().unwrap().as_ref() {
            ctx.request_repaint();
        }
    }

    pub fn emit(&self, event: UiEvent) {
        let _ = self.tx.lock().unwrap().send(event);
        self.wake();
    }

    pub fn submit(&self, job: Job) {
        if let Some(tx) = self.jobs.lock().unwrap().as_ref() {
            let _ = tx.send(job);
        }
    }

    pub fn settings(&self) -> Settings {
        self.settings.lock().unwrap().clone()
    }

    pub fn save_settings(&self, settings: &Settings) {
        *self.settings.lock().unwrap() = settings.clone();
        let _ = self.store.save_settings(settings);
    }

    pub fn accounts(&self) -> AccountsFile {
        self.accounts.lock().unwrap().clone()
    }

    pub fn save_accounts(&self, accounts: &AccountsFile) {
        *self.accounts.lock().unwrap() = accounts.clone();
        let _ = self.store.save_accounts(accounts);
    }

    pub fn active_account(&self) -> Option<Account> {
        self.accounts().active().cloned()
    }

    pub fn config_snapshot(&self) -> (Settings, AccountsFile) {
        (self.settings(), self.accounts())
    }

    // ------------------------------------------------------------- playback

    pub fn start_queue(self: &Arc<Self>, tracks: Vec<Track>, start: usize, context: &str, shuffle: bool) {
        if tracks.is_empty() {
            return;
        }
        let mut tracks = tracks;
        let mut start = start.min(tracks.len().saturating_sub(1));
        if shuffle && tracks.len() > 1 {
            let current = tracks.remove(start);
            shuffle_slice(&mut tracks);
            tracks.insert(0, current);
            start = 0;
        }
        {
            let mut pb = self.playback.lock().unwrap();
            pb.queue = tracks;
            pb.index = start;
            pb.context = context.to_string();
            pb.shuffle = shuffle;
            pb.history.clear();
            pb.paused = false;
            pb.phase = Phase::Loading;
            pb.error = None;
            pb.current = Some(pb.queue[start].clone());
            pb.request_seq = pb.request_seq.wrapping_add(1);
            pb.started_at = now_unix();
        }
        let (seq, track) = {
            let pb = self.playback.lock().unwrap();
            (pb.request_seq, pb.current.clone().unwrap())
        };
        self.emit(UiEvent::PlaybackStarted { key: track.key.clone() });
        self.spawn_resolve(seq, track);
    }

    fn spawn_resolve(self: &Arc<Self>, seq: u64, track: Track) {
        let engine = Arc::clone(self);
        let spawned = thread::Builder::new().name("polarb-resolve".into()).spawn(move || {
            let settings = engine.settings();
            let result: Result<Resolved, String> = if track.is_local() {
                match track.uri.clone() {
                    Some(uri) => Ok(Resolved {
                        url: uri,
                        gain_db: 0.0,
                        duration: track.duration,
                        bitrate: 0,
                        itag: 0,
                    }),
                    None => Err("This local track has no playable URI".into()),
                }
            } else {
                let video_id = track.video_id.clone().unwrap_or_default();
                match stream::resolve_audio(&engine.http, &video_id, settings.prefer_high_quality) {
                    Ok(info) => {
                        let gain_db = if settings.normalize_loudness {
                            info.gain_db_for_target(settings.normalization_target_lufs)
                        } else {
                            0.0
                        };
                        Ok(Resolved {
                            url: info.url,
                            gain_db,
                            duration: info.duration_secs.unwrap_or(track.duration),
                            bitrate: info.bitrate,
                            itag: info.itag,
                        })
                    }
                    Err(error) => Err(error.to_string()),
                }
            };

            let (still_current, autoplay, volume) = {
                let pb = engine.playback.lock().unwrap();
                let current = pb.current.as_ref().map(|t| t.key.as_str()) == Some(track.key.as_str());
                (pb.request_seq == seq && current, !pb.paused, pb.volume)
            };
            if !still_current {
                return;
            }

            match result {
                Ok(resolved) => {
                    let speed = (settings.speed * settings.tempo).clamp(0.25, 4.0);
                    let pitch = 2.0_f32.powf(settings.pitch_semitones / 12.0).clamp(0.25, 4.0);
                    let payload = serde_json::json!({
                        "url": resolved.url,
                        "title": track.title,
                        "artist": track.artist,
                        "album": track.album.clone().unwrap_or_default(),
                        "artUrl": track.thumbnail.clone().unwrap_or_default(),
                        "durationMs": (resolved.duration.max(track.duration) as u64) * 1000,
                        "gainDb": resolved.gain_db,
                        "volume": volume,
                        "speed": speed,
                        "pitch": pitch,
                        "autoplay": autoplay,
                    });
                    {
                        let mut pb = engine.playback.lock().unwrap();
                        if pb.request_seq != seq {
                            return;
                        }
                        pb.phase = if autoplay { Phase::Playing } else { Phase::Paused };
                        pb.error = None;
                        pb.bitrate = resolved.bitrate;
                        pb.itag = resolved.itag;
                        if pb.started_at == 0 {
                            pb.started_at = now_unix();
                        }
                        if let Some(current) = pb.current.as_mut() {
                            if current.duration == 0 && resolved.duration > 0 {
                                current.duration = resolved.duration;
                            }
                        }
                        // Keep queue entry duration in sync for stats.
                        let queued_index = pb.index;
                        if let Some(queued) = pb.queue.get_mut(queued_index) {
                            if queued.key == track.key && queued.duration == 0 && resolved.duration > 0 {
                                queued.duration = resolved.duration;
                            }
                        }
                    }
                    if let Err(error) = platform::call("play", payload) {
                        let mut pb = engine.playback.lock().unwrap();
                        pb.phase = Phase::Error;
                        pb.error = Some(error.clone());
                        drop(pb);
                        engine.emit(UiEvent::PlaybackError(error));
                        return;
                    }
                    if !settings.private_session && !track.is_local() {
                        // Now-playing is best effort; failures do not stop playback.
                        let _ = scrobble::now_playing_all(&settings, &track);
                    }
                }
                Err(error) => {
                    let mut pb = engine.playback.lock().unwrap();
                    if pb.request_seq != seq {
                        return;
                    }
                    pb.phase = Phase::Error;
                    pb.error = Some(error.clone());
                    drop(pb);
                    engine.emit(UiEvent::PlaybackError(error));
                }
            }
        });
        if let Err(error) = spawned {
            log::error!("could not spawn resolver: {error}");
        }
    }

    pub fn toggle_play(self: &Arc<Self>) {
        let (paused, current, queue_len) = {
            let pb = self.playback.lock().unwrap();
            (pb.paused, pb.current.clone(), pb.queue.len())
        };
        if current.is_none() || queue_len == 0 {
            return;
        }
        if paused {
            self.resume();
        } else {
            self.pause();
        }
    }

    pub fn pause(&self) {
        {
            let mut pb = self.playback.lock().unwrap();
            pb.paused = true;
            if pb.phase == Phase::Playing {
                pb.phase = Phase::Paused;
            }
        }
        let _ = platform::call("pause", serde_json::json!({}));
        self.wake();
    }

    pub fn resume(self: &Arc<Self>) {
        let (phase, current) = {
            let mut pb = self.playback.lock().unwrap();
            if pb.current.is_none() || pb.queue.is_empty() {
                return;
            }
            let before = pb.phase;
            pb.paused = false;
            if pb.phase == Phase::Paused || pb.phase == Phase::Ended {
                pb.phase = Phase::Playing;
            }
            (before, pb.current.clone())
        };
        match phase {
            Phase::Loading => {
                // The resolver will start playback with autoplay once ready.
            }
            Phase::Error => {
                if let Some(track) = current {
                    let seq = {
                        let mut pb = self.playback.lock().unwrap();
                        pb.request_seq = pb.request_seq.wrapping_add(1);
                        pb.phase = Phase::Loading;
                        pb.error = None;
                        pb.started_at = now_unix();
                        pb.request_seq
                    };
                    self.spawn_resolve(seq, track);
                }
            }
            _ => {
                let _ = platform::call("resume", serde_json::json!({}));
            }
        }
        self.wake();
    }

    pub fn seek(&self, ms: u64) {
        let _ = platform::call("seek", serde_json::json!({ "ms": ms }));
    }

    pub fn restart_current(&self) {
        {
            let mut pb = self.playback.lock().unwrap();
            pb.paused = false;
            pb.phase = Phase::Playing;
            pb.started_at = now_unix();
        }
        let _ = platform::call("restart", serde_json::json!({}));
    }

    pub fn stop(&self) {
        {
            let mut pb = self.playback.lock().unwrap();
            pb.phase = Phase::Idle;
            pb.paused = true;
            pb.current = None;
            pb.request_seq = pb.request_seq.wrapping_add(1);
        }
        let _ = platform::call("stop", serde_json::json!({}));
        self.emit(UiEvent::PlaybackStopped);
    }

    pub fn next(self: &Arc<Self>, manual: bool) {
        let action = {
            let pb = self.playback.lock().unwrap();
            if pb.queue.is_empty() {
                return;
            }
            let len = pb.queue.len();
            if !manual && pb.repeat == RepeatMode::One && pb.current.is_some() {
                Some((None, true))
            } else if pb.shuffle && len > 1 {
                let mut pick = random_below(len);
                if pick == pb.index {
                    pick = (pick + 1 + random_below(len - 1)) % len;
                }
                Some((Some(pick), false))
            } else if pb.index + 1 < len {
                Some((Some(pb.index + 1), false))
            } else if pb.repeat == RepeatMode::All && len > 0 {
                Some((Some(0), false))
            } else if manual {
                None
            } else {
                None
            }
        };
        match action {
            Some((None, true)) => {
                let track = self.playback.lock().unwrap().current.clone();
                {
                    let mut pb = self.playback.lock().unwrap();
                    pb.started_at = now_unix();
                    pb.phase = Phase::Playing;
                    pb.paused = false;
                }
                let _ = platform::call("restart", serde_json::json!({}));
                if let Some(track) = track {
                    self.emit(UiEvent::PlaybackStarted { key: track.key });
                }
            }
            Some((Some(index), _)) => {
                self.jump_to_index(index, true);
            }
            _ => {
                if !manual {
                    let mut pb = self.playback.lock().unwrap();
                    pb.phase = Phase::Ended;
                    pb.paused = false;
                    drop(pb);
                    let _ = platform::call("stop", serde_json::json!({}));
                    self.emit(UiEvent::PlaybackStopped);
                }
            }
        }
    }

    pub fn previous(self: &Arc<Self>) {
        let target = {
            let mut pb = self.playback.lock().unwrap();
            if pb.queue.is_empty() {
                return;
            }
            if let Some(prev) = pb.history.pop() {
                Some(prev)
            } else if pb.index > 0 {
                Some(pb.index - 1)
            } else if pb.repeat == RepeatMode::All {
                Some(pb.queue.len().saturating_sub(1))
            } else {
                None
            }
        };
        match target {
            Some(index) => self.jump_to_index(index, true),
            None => {
                let has_current = self.playback.lock().unwrap().current.is_some();
                if has_current {
                    self.seek(0);
                }
            }
        }
    }

    pub fn jump_to_index(self: &Arc<Self>, index: usize, autoplay: bool) {
        let (seq, track) = {
            let mut pb = self.playback.lock().unwrap();
            if index >= pb.queue.len() {
                return;
            }
            if index != pb.index {
                let prev_index = pb.index;
                pb.history.push(prev_index);
                if pb.history.len() > 200 {
                    pb.history.remove(0);
                }
            }
            pb.index = index;
            pb.current = Some(pb.queue[index].clone());
            pb.phase = Phase::Loading;
            pb.error = None;
            pb.paused = !autoplay;
            pb.request_seq = pb.request_seq.wrapping_add(1);
            pb.started_at = now_unix();
            (pb.request_seq, pb.queue[index].clone())
        };
        self.emit(UiEvent::PlaybackStarted { key: track.key.clone() });
        self.spawn_resolve(seq, track);
    }

    pub fn play_index(self: &Arc<Self>, index: usize) {
        self.jump_to_index(index, true);
    }

    pub fn remove_from_queue(&self, index: usize) {
        let mut pb = self.playback.lock().unwrap();
        if index >= pb.queue.len() {
            return;
        }
        pb.queue.remove(index);
        pb.history.clear();
        if pb.queue.is_empty() {
            pb.current = None;
            pb.index = 0;
            pb.phase = Phase::Idle;
            drop(pb);
            let _ = platform::call("stop", serde_json::json!({}));
            return;
        }
        if index < pb.index {
            pb.index -= 1;
        } else if index == pb.index {
            pb.index = pb.index.min(pb.queue.len() - 1);
        }
    }

    pub fn clear_queue(&self) {
        let mut pb = self.playback.lock().unwrap();
        pb.queue.clear();
        pb.history.clear();
        pb.current = None;
        pb.index = 0;
        pb.phase = Phase::Idle;
        drop(pb);
        let _ = platform::call("stop", serde_json::json!({}));
    }

    pub fn add_to_queue(&self, track: Track) {
        let mut pb = self.playback.lock().unwrap();
        if pb.queue.iter().any(|t| t.key == track.key) {
            return;
        }
        pb.queue.push(track);
    }

    pub fn play_next(&self, track: Track) {
        let mut pb = self.playback.lock().unwrap();
        if pb.queue.is_empty() {
            return;
        }
        let insert_at = (pb.index + 1).min(pb.queue.len());
        pb.queue.insert(insert_at, track);
    }

    pub fn toggle_shuffle(&self) -> bool {
        let mut pb = self.playback.lock().unwrap();
        pb.shuffle = !pb.shuffle;
        pb.shuffle
    }

    pub fn cycle_repeat(&self) -> RepeatMode {
        let mut pb = self.playback.lock().unwrap();
        pb.repeat = pb.repeat.next();
        pb.repeat
    }

    pub fn set_volume(&self, volume: f32) {
        let volume = volume.clamp(0.0, 1.0);
        self.playback.lock().unwrap().volume = volume;
        let _ = platform::call("setVolume", serde_json::json!({ "volume": volume }));
    }

    pub fn apply_audio_settings(&self) {
        let settings = self.settings();
        let speed = (settings.speed * settings.tempo).clamp(0.25, 4.0);
        let pitch = 2.0_f32.powf(settings.pitch_semitones / 12.0).clamp(0.25, 4.0);
        let _ = platform::call("setPlaybackParams", serde_json::json!({ "speed": speed, "pitch": pitch }));
        let _ = platform::call("setCrossfade", serde_json::json!({ "secs": settings.crossfade_secs }));
        let _ = platform::call(
            "setEq",
            serde_json::json!({
                "enabled": settings.eq_enabled,
                "bassBoost": settings.bass_boost,
                "bands": settings.eq_bands,
            }),
        );
    }

    // ------------------------------------------------------- track finished

    pub fn handle_ended(self: &Arc<Self>) {
        let info = {
            let mut pb = self.playback.lock().unwrap();
            let current = pb.current.clone();
            let Some(track) = current else { return };
            if pb.end_handled_seq == pb.request_seq && pb.request_seq != 0 {
                return;
            }
            pb.end_handled_seq = pb.request_seq;
            pb.paused = false;
            (track, pb.started_at, pb.repeat, pb.index, pb.queue.len())
        };
        let (track, started_ts, repeat, index, len) = info;
        let settings = self.settings();
        let duration = track.duration.max(1);
        let listened = duration;

        if settings.save_history && !settings.private_session {
            let mut events = self.store.events();
            events.push(PlayEvent::from_track(&track, started_ts, listened));
            if events.len() > 20_000 {
                let excess = events.len() - 20_000;
                events.drain(0..excess);
            }
            let _ = self.store.save_events(&events);
        }

        if !settings.private_session
            && (settings.lastfm_enabled || settings.listenbrainz_enabled)
            && scrobble::qualifies_for_scrobble(listened, track.duration)
        {
            self.submit(Job::Scrobble { track: track.clone(), ts: started_ts });
        }
        if settings.discord_enabled && !settings.private_session {
            let engine = Arc::clone(self);
            let _ = thread::Builder::new().name("polarb-discord".into()).spawn(move || {
                let s = engine.settings();
                let _ = scrobble::clear_discord_presence(&engine.http, &s.discord_bridge_url);
            });
        }

        if repeat == RepeatMode::One {
            {
                let mut pb = self.playback.lock().unwrap();
                pb.started_at = now_unix();
                pb.phase = Phase::Playing;
                pb.paused = false;
                pb.request_seq = pb.request_seq.wrapping_add(1);
            }
            let _ = platform::call("restart", serde_json::json!({}));
            self.emit(UiEvent::PlaybackStarted { key: track.key });
            return;
        }

        // Advance to the next queue entry (shuffle/repeat aware).
        let next_index = {
            let pb = self.playback.lock().unwrap();
            if len == 0 {
                None
            } else if pb.shuffle && len > 1 {
                let mut pick = random_below(len);
                if pick == index {
                    pick = (pick + 1 + random_below(len - 1)) % len;
                }
                Some(pick)
            } else if index + 1 < len {
                Some(index + 1)
            } else if repeat == RepeatMode::All {
                Some(0)
            } else {
                None
            }
        };

        match next_index {
            Some(next) => self.jump_to_index(next, true),
            None => {
                {
                    let mut pb = self.playback.lock().unwrap();
                    pb.phase = Phase::Ended;
                    pb.paused = false;
                }
                let _ = platform::call("stop", serde_json::json!({}));
                self.emit(UiEvent::PlaybackStopped);
            }
        }
    }

    /// Called from the UI polling loop when Java reports the player ended but
    /// the native callback has not advanced the queue yet.
    pub fn ensure_ended_handled(self: &Arc<Self>) {
        let needs = {
            let pb = self.playback.lock().unwrap();
            pb.current.is_some()
                && matches!(pb.phase, Phase::Playing | Phase::Loading | Phase::Paused)
                && pb.end_handled_seq != pb.request_seq
        };
        if needs {
            self.handle_ended();
        }
    }
}

struct Resolved {
    url: String,
    gain_db: f32,
    duration: u32,
    bitrate: u32,
    itag: u32,
}

fn random_below(n: usize) -> usize {
    if n == 0 {
        return 0;
    }
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u64(now_unix());
    hasher.write_usize(n);
    (hasher.finish() as usize) % n
}

fn shuffle_slice<T>(items: &mut [T]) {
    let len = items.len();
    if len < 2 {
        return;
    }
    for i in (1..len).rev() {
        let j = random_below(i + 1);
        items.swap(i, j);
    }
}

pub fn pitch_factor(semitones: f32) -> f32 {
    2.0_f32.powf(semitones / 12.0).clamp(0.25, 4.0)
}

// ---------------------------------------------------------------- JNI hooks

#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_app_polarb_music_NativeBridge_nativeOnEnded(
    _env: jni::JNIEnv,
    _class: jni::objects::JClass,
) {
    if let Some(engine) = ENGINE.get() {
        let engine = Arc::clone(engine);
        let _ = thread::Builder::new().name("polarb-ended".into()).spawn(move || {
            engine.handle_ended();
        });
    }
}

#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_app_polarb_music_NativeBridge_nativeOnError(
    mut env: jni::JNIEnv,
    _class: jni::objects::JClass,
    message: jni::objects::JString,
) {
    let text = env
        .get_string(&message)
        .map(|s| String::from(s))
        .unwrap_or_else(|_| "Playback error".to_string());
    if let Some(engine) = ENGINE.get() {
        {
            let mut pb = engine.playback.lock().unwrap();
            pb.phase = Phase::Error;
            pb.paused = true;
            pb.error = Some(text.clone());
        }
        engine.emit(UiEvent::PlaybackError(text));
    }
}

// ------------------------------------------------------------------- jobs

fn yt_for(settings: &Settings) -> YtMusic {
    YtMusic::with_locale(&settings.yt_language, &settings.yt_region)
}

fn save_yt_library(engine: &Arc<Engine>, library: &YtLibrary) {
    let mut cache = engine.store.yt_cache();
    cache.library.insert(library.account_id.clone(), library.clone());
    let _ = engine.store.save_yt_cache(&cache);
}

fn run_job(engine: &Arc<Engine>, job: Job) {
    let settings = engine.settings();
    match job {
        Job::Home { account_id } => {
            let yt = yt_for(&settings);
            let account = engine
                .accounts()
                .accounts
                .into_iter()
                .find(|a| a.id == account_id);
            let result = yt.home(account.as_ref()).map_err(|e| e.to_string());
            if let Ok(shelves) = &result {
                let mut cache = engine.store.yt_cache();
                let entry = cache.library.entry(account_id.clone()).or_insert_with(|| YtLibrary {
                    account_id: account_id.clone(),
                    ..Default::default()
                });
                entry.home = shelves.clone();
                entry.synced_at = now_unix();
                let _ = engine.store.save_yt_cache(&cache);
            }
            engine.emit(UiEvent::Home { account_id, result });
        }
        Job::YtLibrary { account } => {
            let yt = yt_for(&settings);
            let result = (|| -> Result<YtLibrary, String> {
                let playlists = yt.library_playlists(&account, 4).map_err(|e| e.to_string())?;
                let liked = yt.liked_songs(&account, 8).unwrap_or_default();
                let subscriptions = yt.library_subscriptions(&account, 3).unwrap_or_default();
                let home = yt.home(Some(&account)).unwrap_or_default();
                Ok(YtLibrary {
                    account_id: account.id.clone(),
                    playlists,
                    liked,
                    subscriptions,
                    home,
                    synced_at: now_unix(),
                })
            })();
            if let Ok(library) = &result {
                save_yt_library(engine, library);
            }
            engine.emit(UiEvent::YtLibrary { account_id: account.id.clone(), result });
        }
        Job::Search { query, filter } => {
            let yt = yt_for(&settings);
            let result = yt.search(&query, filter).map_err(|e| e.to_string());
            engine.emit(UiEvent::Search { query, filter, result });
        }
        Job::Album { id } => {
            let yt = yt_for(&settings);
            let result = yt.browse_album(&id).map_err(|e| e.to_string());
            engine.emit(UiEvent::Album { id, result });
        }
        Job::Artist { id } => {
            let yt = yt_for(&settings);
            let result = yt.browse_artist(&id).map_err(|e| e.to_string());
            engine.emit(UiEvent::Artist { id, result });
        }
        Job::Playlist { id, account } => {
            let yt = yt_for(&settings);
            let result = yt.browse_playlist(&id, account.as_ref(), 6).map_err(|e| e.to_string());
            engine.emit(UiEvent::Playlist { id, result });
        }
        Job::Lyrics { track, translate, romanize, lang } => {
            let mut options = LyricsOptions::new(translate, romanize, &lang);
            options.order = settings.lyrics_order.clone();
            options.off = settings.lyrics_off.clone();
            let result = lyrics::fetch_lyrics(&engine.http, &track, &options).map_err(|e| e.to_string());
            if let Ok(Some(doc)) = &result {
                let mut cache = engine.store.lyrics_cache();
                cache.insert(track.key.clone(), doc.clone());
                let _ = engine.store.save_lyrics_cache(&cache);
            }
            engine.emit(UiEvent::Lyrics { key: track.key, result });
        }
        Job::Art { url } => {
            let mut palette_out = None;
            match engine.http.get_bytes(&url, &[h("Accept", "image/*")]) {
                Ok(bytes) => {
                    let _ = engine.store.art_put(&url, &bytes);
                    if let Some(pal) = palette::palette_from_bytes(&bytes) {
                        let mut cache = engine.store.palette_cache();
                        cache.insert(url.clone(), pal.clone());
                        let _ = engine.store.save_palette_cache(&cache);
                        palette_out = Some(pal);
                    }
                }
                Err(error) => log::warn!("art fetch failed for {url}: {error}"),
            }
            engine.emit(UiEvent::Art { url, palette: palette_out });
        }
        Job::ScanLocal => {
            let response = platform::call("scanAudio", serde_json::json!({}));
            match response {
                Ok(value) => {
                    let arr = value.as_array().cloned().unwrap_or_default();
                    let mut tracks = Vec::new();
                    for item in arr {
                        let id = item.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        let title = item.get("title").and_then(|v| v.as_str()).unwrap_or("Unknown").to_string();
                        let artist = item.get("artist").and_then(|v| v.as_str()).unwrap_or("Unknown artist").to_string();
                        let album = item.get("album").and_then(|v| v.as_str()).map(|s| s.to_string());
                        let duration = item.get("duration").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                        let uri = item.get("uri").and_then(|v| v.as_str()).map(|s| s.to_string());
                        let path = item.get("path").and_then(|v| v.as_str()).map(|s| s.to_string());
                        let mut track = Track::local(&id, &title, &artist);
                        track.album = album;
                        track.duration = duration;
                        track.uri = uri;
                        track.path = path;
                        tracks.push(track);
                    }
                    if tracks.is_empty() {
                        engine.emit(UiEvent::LocalScanned {
                            tracks,
                            error: Some("No audio files found. Grant audio permission or add files to the device.".into()),
                        });
                    } else {
                        let _ = engine.store.save_local_tracks(&tracks);
                        engine.emit(UiEvent::LocalScanned { tracks, error: None });
                    }
                }
                Err(error) => engine.emit(UiEvent::LocalScanned { tracks: Vec::new(), error: Some(error) }),
            }
        }
        Job::ImportText { input, name } => {
            let trimmed = input.trim();
            let result = if trimmed.is_empty() {
                Err("Nothing to import".to_string())
            } else if import::parse_spotify_reference(trimmed).is_some() || trimmed.starts_with("http") {
                import::import_spotify(&engine.http, trimmed).map_err(|e| e.to_string())
            } else {
                let first_line = trimmed.lines().next().unwrap_or("");
                let looks_csv = first_line.contains("Track name") || first_line.matches(',').count() >= 2;
                if looks_csv {
                    import::import_csv(trimmed, &name).map_err(|e| e.to_string())
                } else {
                    import::import_plain(trimmed, &name).map_err(|e| e.to_string())
                }
            };
            if let Ok(draft) = &result {
                let _ = engine.store.save_import_draft(draft);
            }
            engine.emit(UiEvent::ImportDraft { result });
        }
        Job::ImportYt { draft } => {
            let yt = yt_for(&settings);
            let total = draft.tracks.len();
            let mut tracks: Vec<Track> = Vec::new();
            let mut last_error: Option<String> = None;
            for (index, imported) in draft.tracks.iter().enumerate() {
                let query = imported.search_query();
                engine.emit(UiEvent::ImportYtProgress {
                    done: index,
                    total,
                    title: imported.title.clone(),
                });
                match yt.search(&query, SearchFilter::Songs) {
                    Ok(results) => {
                        if let Some(mut track) = results.songs.into_iter().next() {
                            if track.album.is_none() {
                                track.album = imported.album.clone();
                            }
                            if track.duration == 0 {
                                track.duration = imported.duration_secs();
                            }
                            tracks.push(track);
                        } else if let Some(mut track) = results.videos.into_iter().next() {
                            track.is_video = true;
                            if track.duration == 0 {
                                track.duration = imported.duration_secs();
                            }
                            tracks.push(track);
                        }
                    }
                    Err(error) => {
                        last_error = Some(error.to_string());
                    }
                }
                thread::sleep(Duration::from_millis(120));
            }
            if tracks.is_empty() {
                let reason = last_error.unwrap_or_else(|| "No tracks matched on YouTube Music".into());
                engine.emit(UiEvent::ImportYtDone { result: Err(reason) });
            } else {
                let now = now_unix();
                let id = format!("import-{}", short_hash(&format!("{}:{}:{}", draft.name, now, tracks.len())));
                let playlist = Playlist {
                    id: id.clone(),
                    title: draft.name.clone(),
                    description: draft.description.clone().or_else(|| Some(format!("Imported from {}", draft.source))),
                    thumbnail: draft.thumbnail.clone().or_else(|| tracks.first().and_then(|t| t.thumbnail.clone())),
                    owner: Some("Imported".into()),
                    source: PlaylistSource::Local,
                    remote_id: None,
                    track_count: Some(tracks.len() as u32),
                    tracks,
                    created_at: now,
                    updated_at: now,
                };
                let mut playlists = engine.store.playlists();
                playlists.retain(|p| p.id != id);
                playlists.insert(0, playlist.clone());
                let _ = engine.store.save_playlists(&playlists);
                let _ = engine.store.clear_import_draft();
                engine.emit(UiEvent::ImportYtDone { result: Ok(playlist) });
            }
        }
        Job::Recognize { token } => {
            let result = (|| -> Result<Option<RecognitionResult>, String> {
                let rec = platform::call("recordSample", serde_json::json!({ "seconds": 9 }))?;
                let path = rec
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| rec.get("error").and_then(|v| v.as_str()).unwrap_or("Recording failed").to_string())?
                    .to_string();
                let bytes = std::fs::read(&path).map_err(|e| format!("Could not read recording: {e}"))?;
                let _ = std::fs::remove_file(&path);
                scrobble::recognize_audio(&engine.http, &token, &bytes).map_err(|e| e.to_string())
            })();
            engine.emit(UiEvent::Recognize { result });
        }
        Job::RefreshAccount { account } => {
            let yt = yt_for(&settings);
            let result = yt.account_info(&account).map_err(|e| e.to_string());
            engine.emit(UiEvent::AccountInfo { id: account.id, result });
        }
        Job::LastFmToken { api_key } => {
            let fm = LastFm::new(&api_key, "", "");
            let result = fm.get_token().map_err(|e| e.to_string());
            engine.emit(UiEvent::LastFmToken { result });
        }
        Job::LastFmSession { api_key, api_secret, token } => {
            let fm = LastFm::new(&api_key, &api_secret, "");
            let result = fm.get_session(&token).map_err(|e| e.to_string());
            engine.emit(UiEvent::LastFmSession { result });
        }
        Job::ListenBrainzValidate { token } => {
            let lb = ListenBrainz::new(&token);
            let result = lb.validate_token().map_err(|e| e.to_string());
            engine.emit(UiEvent::ListenBrainz { result });
        }
        Job::NowPlaying { track } => {
            let _ = scrobble::now_playing_all(&settings, &track);
        }
        Job::Scrobble { track, ts } => {
            let errors = scrobble::scrobble_all(&settings, &track, ts);
            if !errors.is_empty() {
                let mut services: Vec<&str> = Vec::new();
                if settings.lastfm_enabled {
                    services.push("lastfm");
                }
                if settings.listenbrainz_enabled {
                    services.push("listenbrainz");
                }
                let mut pending = engine.store.pending_scrobbles();
                for service in services {
                    let id = format!("{}-{}", service, short_hash(&format!("{}:{}", track.key, ts)));
                    if pending.iter().any(|p| p.id == id) {
                        continue;
                    }
                    pending.push(PendingScrobble {
                        id,
                        ts,
                        track_key: track.key.clone(),
                        title: track.title.clone(),
                        artist: track.artist.clone(),
                        album: track.album.clone(),
                        duration: track.duration,
                        service: service.to_string(),
                    });
                }
                let _ = engine.store.save_pending_scrobbles(&pending);
                engine.emit(UiEvent::PendingChanged);
            }
            engine.emit(UiEvent::ScrobbleResult { errors });
        }
        Job::RetryPending => {
            let pending = engine.store.pending_scrobbles();
            if pending.is_empty() {
                return;
            }
            let mut keep: Vec<PendingScrobble> = Vec::new();
            let mut changed = false;
            for item in pending {
                let mut track = Track::default();
                track.key = item.track_key.clone();
                track.title = item.title.clone();
                track.artist = item.artist.clone();
                track.album = item.album.clone();
                track.duration = item.duration;
                let (enabled, ok) = match item.service.as_str() {
                    "lastfm" if settings.lastfm_enabled => (
                        true,
                        LastFm::new(&settings.lastfm_api_key, &settings.lastfm_api_secret, &settings.lastfm_session_key)
                            .scrobble(&track, item.ts)
                            .is_ok(),
                    ),
                    "listenbrainz" if settings.listenbrainz_enabled => (
                        true,
                        ListenBrainz::new(&settings.listenbrainz_token)
                            .submit_listen(&track, item.ts)
                            .is_ok(),
                    ),
                    _ => (false, false),
                };
                if enabled && !ok {
                    keep.push(item);
                } else {
                    changed = true;
                }
            }
            if changed {
                let _ = engine.store.save_pending_scrobbles(&keep);
                engine.emit(UiEvent::PendingChanged);
            }
        }
        Job::Like { account, video_id, liked } => {
            let yt = yt_for(&settings);
            let result = yt.set_like(&account, &video_id, liked);
            engine.emit(UiEvent::LikeDone {
                video_id,
                liked,
                error: result.err().map(|e| e.to_string()),
            });
        }
    }
}
