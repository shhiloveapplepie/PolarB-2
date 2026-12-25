use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;
use polarb_core::import::ImportedPlaylist;
use polarb_core::model::*;
use polarb_core::palette::Palette;
use polarb_core::scrobble::{LastFm, RecognitionResult};
use polarb_core::stats::StatsSummary;
use polarb_core::store::Store;
use polarb_core::util::{now_unix, short_hash, validate_cookie, normalize_cookie_input};
use polarb_core::ytmusic::SearchFilter;
use serde_json::Value;

use crate::engine::{Engine, Job, Phase, UiEvent};
use crate::platform;
use crate::theme::{self, Theme};
use crate::widgets::ArtCache;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Home,
    Search,
    Library,
    Stats,
    Settings,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Detail {
    Album(String),
    Artist(String),
    RemotePlaylist(String),
    LocalPlaylist(String),
    Import,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NpView {
    Art,
    Lyrics,
    Queue,
    Audio,
}

pub struct SearchState {
    pub query: String,
    pub filter: SearchFilter,
    pub loading: bool,
    pub error: Option<String>,
    pub results: Option<SearchResults>,
}

impl Default for SearchState {
    fn default() -> Self {
        Self {
            query: String::new(),
            filter: SearchFilter::Songs,
            loading: false,
            error: None,
            results: None,
        }
    }
}

pub struct LyricsState {
    pub key: Option<String>,
    pub doc: Option<LyricsDoc>,
    pub loading: bool,
    pub error: Option<String>,
    pub none: bool,
    pub options_sig: (bool, bool, String),
}

impl Default for LyricsState {
    fn default() -> Self {
        Self {
            key: None,
            doc: None,
            loading: false,
            error: None,
            none: false,
            options_sig: (false, false, String::new()),
        }
    }
}

#[derive(Default)]
pub struct ImportState {
    pub busy: bool,
    pub progress: Option<(usize, usize, String)>,
    pub error: Option<String>,
    pub local_matches: Option<Vec<polarb_core::import::ImportMatch>>,
    pub creating_local: bool,
}

#[derive(Default)]
pub struct RecognitionState {
    pub busy: bool,
    pub result: Option<RecognitionResult>,
    pub error: Option<String>,
    pub none: bool,
}

#[derive(Default, Clone)]
pub struct PollState {
    pub ready: bool,
    pub playing: bool,
    pub buffering: bool,
    pub ended: bool,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub gain_db: f64,
    pub error: String,
    pub epoch: u64,
}

pub struct Toast {
    pub text: String,
    pub error: bool,
    pub created: f64,
}

pub struct PolarBApp {
    pub engine: Arc<Engine>,
    pub rx: Receiver<UiEvent>,
    pub store: Store,

    pub settings: Settings,
    pub accounts: AccountsFile,
    pub playlists: Vec<Playlist>,
    pub events: Vec<PlayEvent>,
    pub pending: Vec<PendingScrobble>,
    pub lyrics_cache: HashMap<String, LyricsDoc>,
    pub palette_cache: HashMap<String, Palette>,
    pub local_tracks: Vec<Track>,
    pub yt_cache: YtCache,
    pub local_liked: HashSet<String>,
    pub yt_liked: HashSet<String>,

    pub palette: Palette,
    pub palette_url: Option<String>,
    pub palette_requested: HashSet<String>,
    pub theme: Theme,

    pub tab: Tab,
    pub detail: Option<Detail>,
    pub wide: bool,
    pub insets: [f32; 4],
    pub insets_checked: bool,
    pub tz_offset: i64,

    pub home: Option<Vec<YtHomeShelf>>,
    pub home_loading: bool,
    pub home_error: Option<String>,
    pub home_for: Option<String>,
    pub yt_library: Option<YtLibrary>,
    pub yt_library_loading: bool,
    pub yt_library_error: Option<String>,
    pub yt_library_for: Option<String>,
    pub search: SearchState,

    pub album: Option<Album>,
    pub artist: Option<ArtistPage>,
    pub remote_playlist: Option<Playlist>,
    pub detail_loading: bool,
    pub detail_error: Option<String>,
    pub detail_id: Option<String>,

    pub poll: PollState,
    pub last_poll_error: String,
    pub player_visible: bool,
    pub np_view: NpView,
    pub seek_drag: Option<u64>,
    pub track_menu: Option<Track>,
    pub track_menu_from_playlist: Option<String>,
    pub art_cache: ArtCache,
    pub lyrics: LyricsState,

    pub pending_lastfm_auth: Option<(String, String)>,
    pub fm_busy: bool,
    pub lb_busy: bool,
    pub account_busy: bool,

    pub import: ImportState,
    pub recognition: RecognitionState,

    pub stats: Option<StatsSummary>,
    pub stats_dirty: bool,
    pub stats_computed: Instant,

    pub toasts: Vec<Toast>,
    pub onboarding_page: usize,
    pub show_onboarding: bool,
    pub first_frame: bool,
    pub last_bridge_poll: Instant,
    pub last_poll_at: Instant,
    pub account_edit_note: Option<String>,
    pub import_draft: Option<ImportedPlaylist>,
    pub theme_key: Option<(String, String, bool, f32, [u8; 3], [u8; 3])>,
}

impl PolarBApp {
    pub fn new(cc: &eframe::CreationContext<'_>, store: Store) -> Self {
        theme::install_fonts(&cc.egui_ctx);
        let (tx, rx) = mpsc::channel::<UiEvent>();
        let engine = Engine::new(store.clone(), tx);
        engine.set_ctx(cc.egui_ctx.clone());

        let settings = store.settings();
        let accounts = store.accounts();
        let playlists = store.playlists();
        let events = store.events();
        let pending = store.pending_scrobbles();
        let lyrics_cache = store.lyrics_cache();
        let palette_cache = store.palette_cache();
        let local_tracks = store.local_tracks();
        let yt_cache = store.yt_cache();

        let local_liked = liked_from_playlists(&playlists);
        let yt_liked = accounts
            .active()
            .and_then(|a| yt_cache.library.get(&a.id))
            .map(|lib| lib.liked.iter().map(|t| t.key.clone()).collect())
            .unwrap_or_default();

        let palette = Palette::default();
        let theme = Theme::from_settings(&settings, &palette);
        let show_onboarding = !settings.onboarding_done;

        let mut app = Self {
            engine,
            rx,
            store,
            settings,
            accounts,
            playlists,
            events,
            pending,
            lyrics_cache,
            palette_cache,
            local_tracks,
            yt_cache,
            local_liked,
            yt_liked,
            palette,
            palette_url: None,
            palette_requested: HashSet::new(),
            theme,
            tab: Tab::Home,
            detail: None,
            wide: false,
            insets: [0.0; 4],
            insets_checked: false,
            tz_offset: 0,
            home: None,
            home_loading: false,
            home_error: None,
            home_for: None,
            yt_library: None,
            yt_library_loading: false,
            yt_library_error: None,
            yt_library_for: None,
            search: SearchState::default(),
            album: None,
            artist: None,
            remote_playlist: None,
            detail_loading: false,
            detail_error: None,
            detail_id: None,
            poll: PollState::default(),
            last_poll_error: String::new(),
            player_visible: false,
            np_view: NpView::Art,
            seek_drag: None,
            track_menu: None,
            track_menu_from_playlist: None,
            art_cache: ArtCache::new(),
            lyrics: LyricsState::default(),
            pending_lastfm_auth: None,
            fm_busy: false,
            lb_busy: false,
            account_busy: false,
            import: ImportState::default(),
            recognition: RecognitionState::default(),
            stats: None,
            stats_dirty: true,
            stats_computed: Instant::now() - Duration::from_secs(30),
            toasts: Vec::new(),
            onboarding_page: 0,
            show_onboarding,
            first_frame: true,
            last_bridge_poll: Instant::now() - Duration::from_secs(1),
            last_poll_at: Instant::now(),
            account_edit_note: None,
            import_draft: None,
            theme_key: None,
        };

        if let Some(draft) = app.store.import_draft() {
            app.import.error = None;
            app.import_draft = Some(draft);
        }

        // Load cached home / library for the active account, then refresh.
        let account_id = app.active_cache_key();
        if let Some(shelves) = app.cached_home(&account_id) {
            app.home = Some(shelves);
            app.home_for = Some(account_id.clone());
        }
        if let Some(acc) = app.accounts.active() {
            if let Some(lib) = app.yt_cache.library.get(&acc.id).cloned() {
                app.yt_liked = lib.liked.iter().map(|t| t.key.clone()).collect();
                app.yt_library = Some(lib);
                app.yt_library_for = Some(acc.id.clone());
            }
        }
        app.submit_home();
        if let Some(acc) = app.active_account_with_cookie() {
            app.load_yt_library(&acc);
        }
        app.engine.submit(Job::RetryPending);
        app
    }

    pub fn submit_home(&mut self) {
        let account_id = self.active_cache_key();
        if self.home_for.as_deref() != Some(account_id.as_str()) {
            self.home = self.cached_home(&account_id);
            self.home_for = Some(account_id.clone());
        }
        self.home_loading = true;
        self.home_error = None;
        self.engine.submit(Job::Home { account_id });
    }

    pub fn active_cache_key(&self) -> String {
        self.accounts
            .active()
            .map(|a| a.id.clone())
            .unwrap_or_else(|| "anon".into())
    }

    fn cached_home(&self, key: &str) -> Option<Vec<YtHomeShelf>> {
        self.yt_cache
            .library
            .get(key)
            .map(|lib| lib.home.clone())
            .filter(|shelves| !shelves.is_empty())
    }

    pub fn active_account_with_cookie(&self) -> Option<Account> {
        self.accounts
            .active()
            .filter(|a| !a.cookie.trim().is_empty())
            .cloned()
    }

    pub fn load_yt_library(&mut self, account: &Account) {
        self.yt_library_loading = true;
        self.yt_library_error = None;
        if self.yt_library_for.as_deref() != Some(account.id.as_str()) {
            self.yt_library = self.yt_cache.library.get(&account.id).cloned();
            self.yt_library_for = Some(account.id.clone());
        }
        self.engine.submit(Job::YtLibrary { account: account.clone() });
    }

    pub fn persist_settings(&mut self) {
        self.engine.save_settings(&self.settings);
    }

    pub fn save_playlists(&self) {
        let _ = self.store.save_playlists(&self.playlists);
    }

    pub fn reload_library_data(&mut self) {
        self.events = self.store.events();
        self.pending = self.store.pending_scrobbles();
        self.playlists = self.store.playlists();
        self.local_liked = liked_from_playlists(&self.playlists);
        self.stats_dirty = true;
    }

    pub fn toast(&mut self, text: impl Into<String>) {
        self.toasts.push(Toast { text: text.into(), error: false, created: self.now_ui() });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
        self.engine.wake();
    }

    pub fn toast_error(&mut self, text: impl Into<String>) {
        self.toasts.push(Toast { text: text.into(), error: true, created: self.now_ui() });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
        self.engine.wake();
    }

    fn now_ui(&self) -> f64 {
        self.engine
            .ctx
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(|ctx| ctx.input(|i| i.time)))
            .unwrap_or(0.0)
    }

    // ------------------------------------------------------------- playback

    pub fn current_track(&self) -> Option<Track> {
        self.engine.playback.lock().unwrap().current.clone()
    }

    pub fn playback_phase(&self) -> Phase {
        self.engine.playback.lock().unwrap().phase
    }

    pub fn play_tracks(&mut self, tracks: Vec<Track>, start: usize, context: &str, shuffle: bool) {
        if tracks.is_empty() {
            return;
        }
        platform::request_notifications();
        self.engine.start_queue(tracks, start, context, shuffle);
    }

    pub fn play_one(&mut self, track: Track, context: &str) {
        self.play_tracks(vec![track], 0, context, false);
    }

    // ------------------------------------------------------------- likes

    pub fn is_liked(&self, track: &Track) -> bool {
        self.local_liked.contains(&track.key) || self.yt_liked.contains(&track.key)
    }

    pub fn toggle_like(&mut self, track: &Track) {
        let now_liked = !self.is_liked(track);
        let idx = self.playlists.iter().position(|p| p.id == "liked");
        let mut playlist = if let Some(i) = idx {
            self.playlists[i].clone()
        } else {
            Playlist {
                id: "liked".into(),
                title: "Liked Songs".into(),
                description: Some("Songs you love".into()),
                owner: Some("You".into()),
                source: PlaylistSource::Local,
                created_at: now_unix(),
                updated_at: now_unix(),
                ..Default::default()
            }
        };
        playlist.tracks.retain(|t| t.key != track.key);
        if now_liked {
            playlist.tracks.insert(0, track.clone());
        }
        playlist.track_count = Some(playlist.tracks.len() as u32);
        playlist.updated_at = now_unix();
        if playlist.thumbnail.is_none() {
            playlist.thumbnail = playlist.tracks.first().and_then(|t| t.thumbnail.clone());
        }
        if let Some(i) = idx {
            self.playlists[i] = playlist;
        } else {
            self.playlists.insert(0, playlist);
        }
        self.save_playlists();
        self.local_liked = liked_from_playlists(&self.playlists);

        if !track.is_local() {
            if let Some(video_id) = track.video_id.clone() {
                if now_liked {
                    self.yt_liked.insert(track.key.clone());
                } else {
                    self.yt_liked.remove(&track.key);
                }
                if let Some(acc) = self.active_account_with_cookie() {
                    self.engine.submit(Job::Like {
                        account: acc,
                        video_id,
                        liked: now_liked,
                    });
                }
            }
        }
        self.toast(if now_liked { "Added to Liked Songs" } else { "Removed from Liked Songs" });
    }

    // -------------------------------------------------------------- search

    pub fn run_search(&mut self, query: String, filter: SearchFilter) {
        let query = query.trim().to_string();
        if query.is_empty() {
            return;
        }
        self.search.query = query.clone();
        self.search.filter = filter;
        self.search.loading = true;
        self.search.error = None;
        self.search.results = None;
        self.engine.submit(Job::Search { query, filter });
    }

    pub fn search_prompt(&mut self, filter: SearchFilter) {
        if let Some(query) = platform::prompt(
            "Search YouTube Music",
            "Songs, videos, albums, artists or playlists",
            &self.search.query,
            false,
        ) {
            self.tab = Tab::Search;
            self.detail = None;
            self.run_search(query, filter);
        }
    }

    // -------------------------------------------------------------- detail

    pub fn open_artist_for(&mut self, name: &str, id: Option<&str>) {
        if let Some(id) = id.filter(|id| !id.trim().is_empty()) {
            self.open_detail(Detail::Artist(id.to_string()));
            return;
        }
        let query = name.trim();
        if query.is_empty() { return; }
        self.tab = Tab::Search;
        self.search.filter = SearchFilter::Artists;
        self.run_search(query.to_string(), SearchFilter::Artists);
        self.toast(format!("Searching for {query}"));
    }

    pub fn open_detail(&mut self, detail: Detail) {
        self.detail_error = None;
        self.detail_loading = false;
        self.detail_id = None;
        match &detail {
            Detail::Album(id) => {
                self.album = None;
                self.detail_loading = true;
                self.detail_id = Some(id.clone());
                self.engine.submit(Job::Album { id: id.clone() });
            }
            Detail::Artist(id) => {
                self.artist = None;
                self.detail_loading = true;
                self.detail_id = Some(id.clone());
                self.engine.submit(Job::Artist { id: id.clone() });
            }
            Detail::RemotePlaylist(id) => {
                self.remote_playlist = None;
                self.detail_loading = true;
                self.detail_id = Some(id.clone());
                self.engine.submit(Job::Playlist {
                    id: id.clone(),
                    account: self.active_account_with_cookie(),
                });
            }
            Detail::LocalPlaylist(_) | Detail::Import => {}
        }
        self.detail = Some(detail);
    }

    pub fn back(&mut self) {
        if self.detail.is_some() {
            self.detail = None;
            self.detail_error = None;
            self.detail_loading = false;
            self.album = None;
            self.artist = None;
            self.remote_playlist = None;
            self.detail_id = None;
        }
    }

    pub fn detail_title(&self) -> String {
        match &self.detail {
            Some(Detail::Album(_id)) => self.album.as_ref().map(|a| a.title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| "Album".into()),
            Some(Detail::Artist(_id)) => self.artist.as_ref().map(|a| a.name.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| "Artist".into()),
            Some(Detail::RemotePlaylist(_id)) => self.remote_playlist.as_ref().map(|p| p.title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| "Playlist".into()),
            Some(Detail::LocalPlaylist(id)) => self.playlist_by_id(id).map(|p| p.title.clone()).unwrap_or_else(|| "Playlist".into()),
            Some(Detail::Import) => "Import".into(),
            None => String::new(),
        }
    }

    pub fn playlist_by_id(&self, id: &str) -> Option<Playlist> {
        self.playlists.iter().find(|p| p.id == id).cloned()
    }

    pub fn create_playlist_flow(&mut self) {
        if let Some(name) = platform::prompt("New playlist", "Give your playlist a name", "", false) {
            let name = name.trim().to_string();
            if name.is_empty() {
                return;
            }
            let now = now_unix();
            let playlist = Playlist {
                id: format!("pl-{}", short_hash(&format!("{name}:{now}"))),
                title: name,
                owner: Some("You".into()),
                source: PlaylistSource::Local,
                created_at: now,
                updated_at: now,
                ..Default::default()
            };
            let id = playlist.id.clone();
            self.playlists.insert(0, playlist);
            self.save_playlists();
            self.toast("Playlist created");
            self.open_detail(Detail::LocalPlaylist(id));
        }
    }

    pub fn add_to_playlist_flow(&mut self, track: Track) {
        let entries: Vec<(usize, String)> = self
            .playlists
            .iter()
            .enumerate()
            .filter(|(_, p)| p.id != "liked")
            .map(|(i, p)| (i, p.title.clone()))
            .collect();
        let names: Vec<String> = entries.iter().map(|(_, t)| t.clone()).collect();
        let list = if names.is_empty() {
            "No playlists yet".to_string()
        } else {
            names
                .iter()
                .enumerate()
                .map(|(i, n)| format!("{}. {}", i + 1, n))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let message = format!("{list}\n\nEnter a number, or type a new playlist name.");
        let Some(answer) = platform::prompt("Add to playlist", &message, "1", false) else {
            return;
        };
        let answer = answer.trim();
        if let Ok(n) = answer.parse::<usize>() {
            if n >= 1 && n <= entries.len() {
                let index = entries[n - 1].0;
                let exists = self.playlists[index].tracks.iter().any(|t| t.key == track.key);
                if exists {
                    self.toast("Already in this playlist");
                } else {
                    self.playlists[index].tracks.push(track.clone());
                    self.playlists[index].track_count = Some(self.playlists[index].tracks.len() as u32);
                    self.playlists[index].updated_at = now_unix();
                    if self.playlists[index].thumbnail.is_none() {
                        self.playlists[index].thumbnail = track.thumbnail.clone();
                    }
                    let title = self.playlists[index].title.clone();
                    self.save_playlists();
                    self.toast(format!("Added to {title}"));
                }
                return;
            }
        }
        if answer.is_empty() {
            return;
        }
        let now = now_unix();
        let mut playlist = Playlist {
            id: format!("pl-{}", short_hash(&format!("{}:{}", answer, now))),
            title: answer.to_string(),
            owner: Some("You".into()),
            source: PlaylistSource::Local,
            created_at: now,
            updated_at: now,
            thumbnail: track.thumbnail.clone(),
            ..Default::default()
        };
        playlist.tracks.push(track);
        playlist.track_count = Some(1);
        self.playlists.insert(0, playlist);
        self.save_playlists();
        self.toast(format!("Added to {answer}"));
    }

    pub fn remove_from_playlist(&mut self, playlist_id: &str, track_key: &str) {
        if let Some(index) = self.playlists.iter().position(|p| p.id == playlist_id) {
            self.playlists[index].tracks.retain(|t| t.key != track_key);
            self.playlists[index].track_count = Some(self.playlists[index].tracks.len() as u32);
            self.playlists[index].updated_at = now_unix();
            self.save_playlists();
            self.local_liked = liked_from_playlists(&self.playlists);
        }
    }

    // ------------------------------------------------------------ accounts

    pub fn add_account_cookie(&mut self, raw: String) {
        if raw.trim().is_empty() {
            self.toast_error("No cookies were found. Sign in again or paste the Cookie header.");
            return;
        }
        if let Err(error) = validate_cookie(&raw) {
            let retry = platform::prompt(
                "Cookie incomplete",
                &format!("{error}\n\nPaste the complete Cookie header from a signed-in music.youtube.com session."),
                &raw,
                false,
            );
            if let Some(retry) = retry {
                if retry.trim() != raw.trim() {
                    self.add_account_cookie(retry);
                }
            }
            return;
        }
        let cookie = normalize_cookie_input(&raw);
        let id = format!("yt-{}", short_hash(&cookie));
        let mut accounts = self.accounts.clone();
        if let Some(existing) = accounts.accounts.iter_mut().find(|a| a.id == id) {
            existing.cookie = cookie;
        } else {
            accounts.accounts.push(Account {
                id: id.clone(),
                name: "YouTube Music".into(),
                handle: None,
                photo: None,
                cookie,
                added_at: now_unix(),
            });
        }
        accounts.active_id = Some(id);
        self.accounts = accounts;
        self.engine.save_accounts(&self.accounts);
        self.account_edit_note = None;
        self.after_account_change();
        if let Some(acc) = self.active_account_with_cookie() {
            self.engine.submit(Job::RefreshAccount { account: acc });
        }
        self.toast("Signed in. Loading your YouTube Music library…");
    }

    pub fn add_account_with_login(&mut self) {
        platform::start_login();
        self.toast("Finish signing in, then tap Done");
    }

    pub fn switch_account(&mut self, id: Option<String>) {
        let mut accounts = self.accounts.clone();
        accounts.active_id = id;
        self.accounts = accounts;
        self.engine.save_accounts(&self.accounts);
        self.after_account_change();
        if let Some(acc) = self.active_account_with_cookie() {
            self.engine.submit(Job::RefreshAccount { account: acc });
        }
    }

    pub fn remove_account(&mut self, id: &str) {
        if !platform::confirm("Remove account", "This deletes the stored cookies for this account from PolarB.") {
            return;
        }
        let mut accounts = self.accounts.clone();
        accounts.accounts.retain(|a| a.id != id);
        if accounts.active_id.as_deref() == Some(id) {
            accounts.active_id = accounts.accounts.first().map(|a| a.id.clone());
        }
        self.accounts = accounts;
        self.engine.save_accounts(&self.accounts);
        self.after_account_change();
    }

    fn after_account_change(&mut self) {
        self.yt_library = None;
        self.yt_library_for = None;
        self.yt_library_error = None;
        self.yt_liked.clear();
        self.search.results = None;
        self.home = None;
        self.home_for = None;
        self.submit_home();
        if let Some(acc) = self.active_account_with_cookie() {
            if let Some(lib) = self.yt_cache.library.get(&acc.id).cloned() {
                self.yt_liked = lib.liked.iter().map(|t| t.key.clone()).collect();
                self.yt_library = Some(lib);
                self.yt_library_for = Some(acc.id.clone());
            }
            self.load_yt_library(&acc);
        }
    }

    // ------------------------------------------------------------ import

    pub fn import_prompt_link(&mut self) {
        if let Some(input) = platform::prompt(
            "Import from Spotify or text",
            "Paste a Spotify playlist/album/track link, an Exportify CSV, or a list with one song per line (Artist - Title).",
            "",
            false,
        ) {
            if input.trim().is_empty() {
                return;
            }
            self.import.busy = true;
            self.import.error = None;
            self.import.local_matches = None;
            self.import.progress = None;
            self.engine.submit(Job::ImportText {
                input,
                name: "Imported playlist".into(),
            });
        }
    }

    pub fn import_show_draft(&mut self, draft: ImportedPlaylist) {
        self.import_draft = Some(draft);
    }

    pub fn import_create_yt(&mut self) {
        let Some(draft) = self.import_draft.clone() else {
            return;
        };
        if draft.tracks.is_empty() {
            self.import.error = Some("The imported playlist has no tracks".into());
            return;
        }
        self.import.error = None;
        self.import.local_matches = None;
        self.import.progress = Some((0, draft.tracks.len(), String::new()));
        self.engine.submit(Job::ImportYt { draft });
    }

    pub fn import_match_local(&mut self) {
        let Some(draft) = self.import_draft.clone() else {
            return;
        };
        if self.local_tracks.is_empty() {
            self.toast_error("Scan your local music first (Library → Local files)");
            return;
        }
        let matches = polarb_core::import::match_to_local(&draft.tracks, &self.local_tracks);
        let found = matches.iter().filter(|m| m.local_index.is_some()).count();
        self.toast(format!("Matched {found} of {} tracks locally", draft.tracks.len()));
        self.import.local_matches = Some(matches);
    }

    pub fn import_create_local(&mut self) {
        let Some(draft) = self.import_draft.clone() else {
            return;
        };
        let Some(matches) = self.import.local_matches.clone() else {
            self.toast_error("Match against local files first");
            return;
        };
        let mut tracks = Vec::new();
        let mut seen = HashSet::new();
        for m in matches {
            if let Some(index) = m.local_index {
                if let Some(track) = self.local_tracks.get(index) {
                    if seen.insert(track.key.clone()) {
                        tracks.push(track.clone());
                    }
                }
            }
        }
        if tracks.is_empty() {
            self.toast_error("No local matches to add");
            return;
        }
        let now = now_unix();
        let playlist = Playlist {
            id: format!("import-{}", short_hash(&format!("{}:{}", draft.name, now))),
            title: draft.name.clone(),
            description: Some("Imported and matched to local files".into()),
            owner: Some("Imported".into()),
            source: PlaylistSource::Local,
            thumbnail: tracks.first().and_then(|t| t.thumbnail.clone()),
            track_count: Some(tracks.len() as u32),
            tracks,
            created_at: now,
            updated_at: now,
            remote_id: None,
        };
        let id = playlist.id.clone();
        self.playlists.insert(0, playlist);
        self.save_playlists();
        self.import_draft = None;
        self.import.local_matches = None;
        self.import.busy = false;
        let _ = self.store.clear_import_draft();
        self.toast("Local playlist created from imports");
        self.open_detail(Detail::LocalPlaylist(id));
    }

    pub fn discard_import_draft(&mut self) {
        self.import_draft = None;
        self.import.local_matches = None;
        self.import.error = None;
        let _ = self.store.clear_import_draft();
    }

    // -------------------------------------------------------- recognition

    pub fn start_recognition(&mut self) {
        if self.recognition.busy {
            return;
        }
        let token = self.settings.audd_token.trim().to_string();
        if token.is_empty() {
            if let Some(tok) = platform::prompt(
                "AudD API token needed",
                "Song recognition uses the AudD music recognition API. Enter your token (audd.io).",
                "",
                true,
            ) {
                let tok = tok.trim().to_string();
                if tok.is_empty() {
                    return;
                }
                self.settings.audd_token = tok.clone();
                self.persist_settings();
                self.begin_recognition(tok);
            }
        } else {
            self.begin_recognition(token);
        }
    }

    fn begin_recognition(&mut self, token: String) {
        self.recognition.busy = true;
        self.recognition.result = None;
        self.recognition.error = None;
        self.recognition.none = false;
        self.engine.submit(Job::Recognize { token });
    }

    pub fn cancel_recognition(&mut self) {
        self.recognition.busy = false;
        self.recognition.error = None;
    }

    // ------------------------------------------------------------ lyrics

    pub fn ensure_lyrics(&mut self) {
        let current = self.current_track();
        let Some(track) = current else {
            return;
        };
        let sig = (
            self.settings.lyrics_translate,
            self.settings.lyrics_romanize,
            self.settings.lyrics_target_lang.clone(),
        );
        if self.lyrics.key.as_deref() != Some(track.key.as_str()) || self.lyrics.options_sig != sig {
            self.lyrics = LyricsState {
                key: Some(track.key.clone()),
                options_sig: sig.clone(),
                ..Default::default()
            };
            if let Some(doc) = self.lyrics_cache.get(&track.key).cloned() {
                let has_needed = (!sig.0 || doc.has_translation()) && (!sig.1 || doc.has_romanization());
                if has_needed {
                    self.lyrics.doc = Some(doc);
                    return;
                }
            }
            self.lyrics.loading = true;
            self.engine.submit(Job::Lyrics {
                track,
                translate: sig.0,
                romanize: sig.1,
                lang: sig.2,
            });
        }
    }

    pub fn refetch_lyrics(&mut self) {
        self.lyrics.key = None;
        self.lyrics.doc = None;
        self.lyrics.error = None;
        self.lyrics.none = false;
        self.ensure_lyrics();
    }

    // ------------------------------------------------------------- update

    fn update_poll(&mut self, value: Value) {
        let ready = value.get("ready").and_then(Value::as_bool).unwrap_or(false);
        let playing = value.get("playing").and_then(Value::as_bool).unwrap_or(false);
        let buffering = value.get("buffering").and_then(Value::as_bool).unwrap_or(false);
        let ended = value.get("ended").and_then(Value::as_bool).unwrap_or(false);
        let position_ms = value.get("positionMs").and_then(Value::as_u64).unwrap_or(0);
        let duration_ms = value.get("durationMs").and_then(Value::as_u64).unwrap_or(0);
        let gain_db = value.get("gainDb").and_then(Value::as_f64).unwrap_or(0.0);
        let error = value.get("error").and_then(Value::as_str).unwrap_or("").to_string();
        let epoch = value.get("epoch").and_then(Value::as_u64).unwrap_or(0);

        let new_epoch = epoch != self.poll.epoch;
        self.poll = PollState { ready, playing, buffering, ended, position_ms, duration_ms, gain_db, error: error.clone(), epoch };
        self.last_poll_at = Instant::now();

        if new_epoch {
            self.seek_drag = None;
            self.last_poll_error.clear();
        }

        {
            let mut pb = self.engine.playback.lock().unwrap();
            if pb.current.is_none() {
                return;
            }
            if playing && pb.phase != Phase::Playing && !pb.paused {
                pb.phase = Phase::Playing;
            }
            if playing && pb.paused {
                // Resumed from the system notification / headset / car.
                pb.paused = false;
                pb.phase = Phase::Playing;
            }
            if ended && matches!(pb.phase, Phase::Playing | Phase::Paused | Phase::Loading) {
                let current_is_some = pb.current.is_some();
                drop(pb);
                if current_is_some {
                    self.engine.ensure_ended_handled();
                }
                return;
            }
            if !error.is_empty() && pb.phase != Phase::Error {
                pb.phase = Phase::Error;
                pb.paused = true;
                pb.error = Some(error.clone());
                drop(pb);
                if self.last_poll_error != error {
                    self.last_poll_error = error.clone();
                    self.toast_error(format!("Playback error: {error}"));
                }
            }
        }
    }

    fn handle_bridge_events(&mut self) {
        for event in platform::poll_events() {
            let kind = event.get("type").and_then(Value::as_str).unwrap_or("");
            match kind {
                "login_cookie" => {
                    let cookie = event.get("cookie").and_then(Value::as_str).unwrap_or("").to_string();
                    self.add_account_cookie(cookie);
                }
                "login_error" => {
                    let message = event.get("message").and_then(Value::as_str).unwrap_or("Sign in failed");
                    self.toast_error(message);
                }
                "picked" => {
                    let uris = event
                        .get("uris")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let mut added = 0;
                    for uri in uris {
                        let Some(uri) = uri.as_str() else { continue };
                        if let Ok(meta) = platform::call("queryAudio", serde_json::json!({ "uri": uri })) {
                            if meta.get("error").is_some() {
                                continue;
                            }
                            let title = meta.get("title").and_then(Value::as_str).unwrap_or("Local track").to_string();
                            let artist = meta.get("artist").and_then(Value::as_str).unwrap_or("Unknown artist").to_string();
                            let album = meta.get("album").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
                            let duration = meta.get("duration").and_then(Value::as_u64).unwrap_or(0) as u32;
                            let id = format!("file-{}", short_hash(uri));
                            if self.local_tracks.iter().any(|t| t.key == format!("local:{id}")) {
                                continue;
                            }
                            let mut track = Track::local(&id, &title, &artist);
                            track.album = album;
                            track.duration = duration;
                            track.uri = Some(uri.to_string());
                            self.local_tracks.push(track);
                            added += 1;
                        }
                    }
                    if added > 0 {
                        let _ = self.store.save_local_tracks(&self.local_tracks);
                        self.toast(format!("Added {added} local track(s)"));
                    }
                }
                "toast" => {
                    let message = event.get("message").and_then(Value::as_str).unwrap_or("").to_string();
                    if !message.is_empty() {
                        self.toast(message);
                    }
                }
                "pick_error" => {
                    let message = event.get("message").and_then(Value::as_str).unwrap_or("Could not open the file picker");
                    self.toast_error(message.to_string());
                }
                _ => {}
            }
        }
    }

    fn handle_event(&mut self, event: UiEvent) {
        match event {
            UiEvent::Toast(text) => self.toast(text),
            UiEvent::Error(text) => self.toast_error(text),
            UiEvent::Home { account_id, result } => {
                let current = self.active_cache_key();
                if account_id == current {
                    self.home_loading = false;
                    match result {
                        Ok(shelves) => {
                            self.home = Some(shelves);
                            self.home_error = None;
                        }
                        Err(error) => {
                            self.home_error = Some(error);
                        }
                    }
                }
            }
            UiEvent::YtLibrary { account_id, result } => {
                if self.accounts.active().map(|a| a.id.as_str()) == Some(account_id.as_str()) {
                    self.yt_library_loading = false;
                    match result {
                        Ok(library) => {
                            self.yt_liked = library.liked.iter().map(|t| t.key.clone()).collect();
                            self.yt_library = Some(library);
                            self.yt_library_error = None;
                        }
                        Err(error) => {
                            self.yt_library_error = Some(error);
                        }
                    }
                }
            }
            UiEvent::Search { query, filter, result } => {
                if self.search.query == query && self.search.filter == filter {
                    self.search.loading = false;
                    match result {
                        Ok(results) => {
                            self.search.results = Some(results);
                            self.search.error = None;
                        }
                        Err(error) => {
                            self.search.error = Some(error);
                            self.search.results = None;
                        }
                    }
                }
            }
            UiEvent::Album { id, result } => {
                if self.detail_id.as_deref() == Some(id.as_str()) {
                    self.detail_loading = false;
                    match result {
                        Ok(album) => {
                            self.album = Some(album);
                            self.detail_error = None;
                        }
                        Err(error) => self.detail_error = Some(error),
                    }
                }
            }
            UiEvent::Artist { id, result } => {
                if self.detail_id.as_deref() == Some(id.as_str()) {
                    self.detail_loading = false;
                    match result {
                        Ok(artist) => {
                            self.artist = Some(artist);
                            self.detail_error = None;
                        }
                        Err(error) => self.detail_error = Some(error),
                    }
                }
            }
            UiEvent::Playlist { id, result } => {
                if self.detail_id.as_deref() == Some(id.as_str()) {
                    self.detail_loading = false;
                    match result {
                        Ok(playlist) => {
                            self.remote_playlist = Some(playlist);
                            self.detail_error = None;
                        }
                        Err(error) => self.detail_error = Some(error),
                    }
                }
            }
            UiEvent::Lyrics { key, result } => {
                if let Ok(Some(doc)) = &result {
                    self.lyrics_cache.insert(key.clone(), doc.clone());
                }
                if self.lyrics.key.as_deref() == Some(key.as_str()) {
                    self.lyrics.loading = false;
                    match result {
                        Ok(Some(doc)) => {
                            self.lyrics.doc = Some(doc);
                            self.lyrics.none = false;
                            self.lyrics.error = None;
                        }
                        Ok(None) => {
                            self.lyrics.doc = None;
                            self.lyrics.none = true;
                            self.lyrics.error = None;
                        }
                        Err(error) => {
                            self.lyrics.doc = None;
                            self.lyrics.error = Some(error);
                        }
                    }
                }
            }
            UiEvent::Art { url, palette } => {
                self.art_cache.on_art_event(&url, &self.store);
                self.palette_requested.remove(&url);
                if let Some(pal) = palette {
                    self.palette_cache.insert(url.clone(), pal.clone());
                    if self.palette_url.as_deref() == Some(url.as_str()) {
                        self.palette = pal;
                    }
                }
            }
            UiEvent::LocalScanned { tracks, error } => {
                match error {
                    Some(error) => self.toast_error(error),
                    None => {
                        let count = tracks.len();
                        self.local_tracks = tracks;
                        self.toast(format!("Found {count} local tracks"));
                    }
                }
            }
            UiEvent::ImportDraft { result } => {
                self.import.busy = false;
                match result {
                    Ok(draft) => {
                        let warning = draft.warning.clone();
                        let count = draft.tracks.len();
                        self.import.error = None;
                        self.import.local_matches = None;
                        self.import_draft = Some(draft);
                        if let Some(warning) = warning {
                            self.toast(warning);
                        }
                        self.toast(format!("Imported {count} tracks. Choose how to add them."));
                    }
                    Err(error) => {
                        self.import.error = Some(error.clone());
                        self.toast_error(error);
                    }
                }
            }
            UiEvent::ImportYtProgress { done, total, title } => {
                self.import.progress = Some((done, total, title));
            }
            UiEvent::ImportYtDone { result } => {
                self.import.progress = None;
                match result {
                    Ok(playlist) => {
                        let id = playlist.id.clone();
                        self.reload_library_data();
                        self.import_draft = None;
                        self.import.local_matches = None;
                        self.import.busy = false;
                        self.import.error = None;
                        let title = playlist.title.clone();
                        self.toast(format!("Created “{title}” with {} tracks", playlist.tracks.len()));
                        let _ = id;
                        self.tab = Tab::Library;
                        self.open_detail(Detail::LocalPlaylist(playlist.id));
                    }
                    Err(error) => {
                        self.import.error = Some(error.clone());
                        self.toast_error(error);
                    }
                }
            }
            UiEvent::Recognize { result } => {
                self.recognition.busy = false;
                match result {
                    Ok(Some(found)) => {
                        self.recognition.result = Some(found);
                        self.recognition.none = false;
                        self.recognition.error = None;
                    }
                    Ok(None) => {
                        self.recognition.result = None;
                        self.recognition.none = true;
                        self.recognition.error = None;
                    }
                    Err(error) => {
                        self.recognition.result = None;
                        self.recognition.error = Some(error.clone());
                        self.toast_error(error);
                    }
                }
            }
            UiEvent::PlaybackError(error) => {
                self.last_poll_error = error.clone();
                self.toast_error(format!("Playback error: {error}"));
            }
            UiEvent::PlaybackStarted { key } => {
                self.seek_drag = None;
                self.last_poll_error.clear();
                self.lyrics.key = None;
                self.lyrics.doc = None;
                self.lyrics.error = None;
                self.lyrics.none = false;
                if self.player_visible && self.np_view == NpView::Lyrics {
                    self.ensure_lyrics();
                }
                let _ = key;
                self.reload_library_data();
            }
            UiEvent::PlaybackStopped => {
                self.seek_drag = None;
                self.reload_library_data();
            }
            UiEvent::AccountInfo { id, result } => {
                self.account_busy = false;
                if let Ok(info) = result {
                    let mut accounts = self.accounts.clone();
                    if let Some(account) = accounts.accounts.iter_mut().find(|a| a.id == id) {
                        account.name = info.name;
                        account.handle = info.handle;
                        account.photo = info.photo;
                    }
                    self.accounts = accounts;
                    self.engine.save_accounts(&self.accounts);
                }
            }
            UiEvent::LastFmToken { result } => {
                self.fm_busy = false;
                match result {
                    Ok(token) => {
                        if let Some((api_key, api_secret)) = self.pending_lastfm_auth.clone() {
                            self.pending_lastfm_auth = Some((api_key.clone(), api_secret.clone()));
                            platform::open_url(&LastFm::auth_url(&api_key, &token));
                            if platform::confirm(
                                "Authorize Last.fm",
                                "Approve PolarB in the browser, then return here and tap OK to finish connecting.",
                            ) {
                                self.fm_busy = true;
                                self.engine.submit(Job::LastFmSession { api_key, api_secret, token });
                            } else {
                                self.pending_lastfm_auth = None;
                            }
                        }
                    }
                    Err(error) => {
                        self.pending_lastfm_auth = None;
                        self.toast_error(format!("Last.fm: {error}"));
                    }
                }
            }
            UiEvent::LastFmSession { result } => {
                self.fm_busy = false;
                self.pending_lastfm_auth = None;
                match result {
                    Ok(session) => {
                        self.settings.lastfm_session_key = session.session_key;
                        self.settings.lastfm_username = session.username.clone();
                        self.settings.lastfm_enabled = true;
                        self.persist_settings();
                        self.toast(format!("Connected to Last.fm as {}", session.username));
                    }
                    Err(error) => self.toast_error(format!("Last.fm sign-in failed: {error}")),
                }
            }
            UiEvent::ListenBrainz { result } => {
                self.lb_busy = false;
                match result {
                    Ok(user) if user.valid => {
                        self.settings.listenbrainz_username = user.user_name.clone();
                        self.settings.listenbrainz_enabled = true;
                        self.persist_settings();
                        self.toast(format!("Connected to ListenBrainz as {}", user.user_name));
                    }
                    Ok(user) => {
                        self.settings.listenbrainz_enabled = false;
                        self.persist_settings();
                        let message = user.message.unwrap_or_else(|| "ListenBrainz rejected this token".into());
                        self.toast_error(message);
                    }
                    Err(error) => self.toast_error(format!("ListenBrainz: {error}")),
                }
            }
            UiEvent::PendingChanged => {
                self.pending = self.store.pending_scrobbles();
            }
            UiEvent::ScrobbleResult { errors } => {
                if !errors.is_empty() {
                    self.pending = self.store.pending_scrobbles();
                }
            }
            UiEvent::LikeDone { liked, error, .. } => {
                if let Some(error) = error {
                    self.toast_error(format!("YouTube Music like failed: {error}"));
                    let _ = liked;
                }
            }
        }
    }

    fn refresh_palette_for_current(&mut self) {
        let url = self.current_track().and_then(|t| t.artwork_url().map(str::to_string));
        if self.palette_url == url {
            return;
        }
        self.palette_url = url.clone();
        match url {
            Some(url) => {
                if let Some(pal) = self.palette_cache.get(&url).cloned() {
                    self.palette = pal;
                } else {
                    self.palette = Palette::default();
                    if self.palette_requested.insert(url.clone()) {
                        self.engine.submit(Job::Art { url });
                    }
                }
            }
            None => {
                self.palette = Palette::default();
            }
        }
    }

    fn refresh_theme(&mut self, ctx: &egui::Context) {
        let new_theme = Theme::from_settings(&self.settings, &self.palette);
        let style_key = (
            self.settings.theme.clone(),
            self.settings.accent.clone(),
            self.settings.dynamic_colors,
            self.settings.font_scale,
            self.palette.primary,
            self.palette.secondary,
        );
        if self.first_frame || self.theme_key != Some(style_key.clone()) {
            theme::apply_style(ctx, &new_theme, &self.settings);
            self.theme_key = Some(style_key);
        }
        self.theme = new_theme;
    }
}

fn liked_from_playlists(playlists: &[Playlist]) -> HashSet<String> {
    playlists
        .iter()
        .find(|p| p.id == "liked")
        .map(|p| p.tracks.iter().map(|t| t.key.clone()).collect())
        .unwrap_or_default()
}

impl PolarBApp {
    pub fn has_loaded_insets(&self) -> bool {
        self.insets_checked
    }

    pub fn tick(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.wide = ctx.content_rect().width() >= 840.0;
        if !self.insets_checked || self.first_frame {
            self.insets = platform::insets();
            self.insets_checked = true;
            self.tz_offset = platform::tz_offset_secs();
        }

        while let Ok(event) = self.rx.try_recv() {
            self.handle_event(event);
        }

        if self.last_bridge_poll.elapsed() >= Duration::from_millis(220) {
            self.last_bridge_poll = Instant::now();
            let value = platform::poll();
            self.update_poll(value);
            self.handle_bridge_events();
        }

        let phase = self.playback_phase();
        let active = matches!(phase, Phase::Playing | Phase::Loading) || self.poll.playing || self.poll.buffering;
        ctx.request_repaint_after(Duration::from_millis(if active { 120 } else { 300 }));

        let now = self.now_ui();
        self.toasts.retain(|toast| now - toast.created < 3.8);

        self.refresh_palette_for_current();
        self.refresh_theme(&ctx);

        if self.stats_dirty && (self.tab == Tab::Stats || self.stats.is_none()) {
            self.stats = Some(polarb_core::stats::compute_stats(&self.events, self.tz_offset, now_unix(), 30));
            self.stats_dirty = false;
            self.stats_computed = Instant::now();
        }

        if self.player_visible && self.np_view == NpView::Lyrics {
            self.ensure_lyrics();
        }

        self.first_frame = false;
        crate::screens::render(self, ui);
    }
}

impl eframe::App for PolarBApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.tick(ui);
    }
}
