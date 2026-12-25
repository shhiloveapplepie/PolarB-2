//! Local JSON storage. Everything lives under the app's private data directory
//! (`root`); files are written atomically and corrupt files are set aside
//! instead of crashing the app.

use anyhow::{Context, Result};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::import::ImportedPlaylist;
use crate::model::*;
use crate::palette::Palette;
use crate::util::short_hash;

const ACCOUNTS: &str = "accounts.json";
const SETTINGS: &str = "settings.json";
const PLAYLISTS: &str = "playlists.json";
const EVENTS: &str = "events.json";
const PENDING: &str = "pending_scrobbles.json";
const LYRICS: &str = "lyrics_cache.json";
const PALETTES: &str = "palette_cache.json";
const YT_CACHE: &str = "yt_cache.json";
const IMPORT_DRAFT: &str = "import_draft.json";
const LOCAL_TRACKS: &str = "local_tracks.json";
const ART_DIR: &str = "art";

#[derive(Clone)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    pub fn new(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        std::fs::create_dir_all(&root).with_context(|| format!("Could not create {}", root.display()))?;
        std::fs::create_dir_all(root.join(ART_DIR)).ok();
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn read<T: DeserializeOwned + Default>(&self, name: &str) -> T {
        self.read_optional(name).unwrap_or_default()
    }

    fn read_optional<T: DeserializeOwned>(&self, name: &str) -> Option<T> {
        let path = self.path(name);
        let text = std::fs::read_to_string(&path).ok()?;
        if text.trim().is_empty() {
            return None;
        }
        match serde_json::from_str::<T>(&text) {
            Ok(value) => Some(value),
            Err(error) => {
                eprintln!("PolarB store: {} is corrupt ({error}); starting fresh", path.display());
                let backup = self.path(&format!("{name}.corrupt"));
                let _ = std::fs::copy(&path, backup);
                None
            }
        }
    }

    fn write<T: Serialize + ?Sized>(&self, name: &str, value: &T) -> Result<()> {
        let path = self.path(name);
        let tmp = self.path(&format!("{name}.tmp"));
        let data = serde_json::to_vec(value).context("Could not serialize local data")?;
        std::fs::write(&tmp, &data).with_context(|| format!("Could not write {}", tmp.display()))?;
        std::fs::rename(&tmp, &path).with_context(|| format!("Could not save {}", path.display()))?;
        Ok(())
    }

    // ---- Typed documents -------------------------------------------------

    pub fn accounts(&self) -> AccountsFile {
        self.read(ACCOUNTS)
    }

    pub fn save_accounts(&self, accounts: &AccountsFile) -> Result<()> {
        self.write(ACCOUNTS, accounts)
    }

    pub fn settings(&self) -> Settings {
        self.read(SETTINGS)
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        self.write(SETTINGS, settings)
    }

    pub fn playlists(&self) -> Vec<Playlist> {
        self.read(PLAYLISTS)
    }

    pub fn save_playlists(&self, playlists: &[Playlist]) -> Result<()> {
        self.write(PLAYLISTS, &playlists)
    }

    pub fn events(&self) -> Vec<PlayEvent> {
        self.read(EVENTS)
    }

    pub fn save_events(&self, events: &[PlayEvent]) -> Result<()> {
        self.write(EVENTS, &events)
    }

    pub fn pending_scrobbles(&self) -> Vec<PendingScrobble> {
        self.read(PENDING)
    }

    pub fn save_pending_scrobbles(&self, pending: &[PendingScrobble]) -> Result<()> {
        self.write(PENDING, pending)
    }

    pub fn lyrics_cache(&self) -> HashMap<String, LyricsDoc> {
        self.read(LYRICS)
    }

    pub fn save_lyrics_cache(&self, cache: &HashMap<String, LyricsDoc>) -> Result<()> {
        self.write(LYRICS, cache)
    }

    pub fn palette_cache(&self) -> HashMap<String, Palette> {
        self.read(PALETTES)
    }

    pub fn save_palette_cache(&self, cache: &HashMap<String, Palette>) -> Result<()> {
        self.write(PALETTES, cache)
    }

    pub fn yt_cache(&self) -> YtCache {
        self.read(YT_CACHE)
    }

    pub fn save_yt_cache(&self, cache: &YtCache) -> Result<()> {
        self.write(YT_CACHE, cache)
    }

    pub fn import_draft(&self) -> Option<ImportedPlaylist> {
        self.read_optional(IMPORT_DRAFT)
    }

    pub fn save_import_draft(&self, draft: &ImportedPlaylist) -> Result<()> {
        self.write(IMPORT_DRAFT, draft)
    }

    pub fn local_tracks(&self) -> Vec<Track> {
        let tracks: Vec<Track> = self.read(LOCAL_TRACKS);
        tracks.into_iter().filter(|track| track.is_local()).collect()
    }

    pub fn save_local_tracks(&self, tracks: &[Track]) -> Result<()> {
        self.write(LOCAL_TRACKS, tracks)
    }

    pub fn clear_import_draft(&self) -> Result<()> {
        let path = self.path(IMPORT_DRAFT);
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error).context("Could not clear the import draft"),
        }
    }

    // ---- Album art disk cache -------------------------------------------

    fn art_path(&self, url: &str) -> PathBuf {
        self.root.join(ART_DIR).join(format!("{}.img", short_hash(url)))
    }

    pub fn art_get(&self, url: &str) -> Option<Vec<u8>> {
        std::fs::read(self.art_path(url)).ok().filter(|bytes| !bytes.is_empty())
    }

    pub fn art_put(&self, url: &str, bytes: &[u8]) -> Result<()> {
        if bytes.is_empty() || bytes.len() > 6 * 1024 * 1024 {
            return Ok(());
        }
        let path = self.art_path(url);
        let tmp = path.with_extension("img.tmp");
        std::fs::write(&tmp, bytes).with_context(|| format!("Could not write {}", tmp.display()))?;
        std::fs::rename(&tmp, &path).with_context(|| format!("Could not save {}", path.display()))?;
        Ok(())
    }

    /// Total bytes of cached artwork; useful for a Settings "clear cache" button.
    pub fn art_cache_bytes(&self) -> u64 {
        let Ok(entries) = std::fs::read_dir(self.root.join(ART_DIR)) else { return 0 };
        entries
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| entry.metadata().ok())
            .filter(|metadata| metadata.is_file())
            .map(|metadata| metadata.len())
            .sum()
    }

    pub fn clear_art_cache(&self) -> Result<()> {
        let dir = self.root.join(ART_DIR);
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Account;

    fn temp_store(name: &str) -> (Store, PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "polarb-store-test-{}-{}-{}",
            name,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let store = Store::new(&root).unwrap();
        (store, root)
    }

    #[test]
    fn round_trips_documents() {
        let (store, root) = temp_store("roundtrip");

        assert_eq!(store.settings().player_style, "vinyl");
        let mut settings = store.settings();
        settings.player_style = "orbit".into();
        settings.font_scale = 1.15;
        store.save_settings(&settings).unwrap();
        assert_eq!(store.settings().player_style, "orbit");
        assert!((store.settings().font_scale - 1.15).abs() < 0.001);

        let accounts = AccountsFile {
            accounts: vec![Account {
                id: "a1".into(),
                name: "Listener".into(),
                cookie: "SAPISID=1; __Secure-3PAPISID=2; __Secure-3PSID=3".into(),
                added_at: 10,
                ..Default::default()
            }],
            active_id: Some("a1".into()),
        };
        store.save_accounts(&accounts).unwrap();
        let loaded = store.accounts();
        assert_eq!(loaded.active().unwrap().name, "Listener");

        let mut playlist = Playlist {
            id: "local:1".into(),
            title: "Favorites".into(),
            source: PlaylistSource::Local,
            ..Default::default()
        };
        playlist.tracks.push(Track::local("1", "Song", "Artist"));
        store.save_playlists(&[playlist]).unwrap();
        assert_eq!(store.playlists()[0].tracks.len(), 1);

        let events = vec![PlayEvent {
            ts: 123,
            track_key: "yt:x".into(),
            title: "Song".into(),
            artist: "Artist".into(),
            listened_secs: 90,
            ..Default::default()
        }];
        store.save_events(&events).unwrap();
        assert_eq!(store.events().len(), 1);

        let mut lyrics = LyricsDoc {
            track_key: "yt:x".into(),
            source: "LRCLIB".into(),
            synced: true,
            ..Default::default()
        };
        lyrics.lines.push(LyricLine {
            time_ms: Some(1000),
            text: "Hello".into(),
            ..Default::default()
        });
        let mut cache = HashMap::new();
        cache.insert("yt:x".into(), lyrics);
        store.save_lyrics_cache(&cache).unwrap();
        assert_eq!(store.lyrics_cache()["yt:x"].lines.len(), 1);

        let mut palettes = HashMap::new();
        palettes.insert("yt:x".into(), Palette::default());
        store.save_palette_cache(&palettes).unwrap();
        assert_eq!(store.palette_cache().len(), 1);

        let mut yt_cache = YtCache::default();
        yt_cache.library.insert(
            "a1".into(),
            YtLibrary {
                account_id: "a1".into(),
                liked: vec![Track::yt("v", "T", "A")],
                ..Default::default()
            },
        );
        store.save_yt_cache(&yt_cache).unwrap();
        assert_eq!(store.yt_cache().library["a1"].liked.len(), 1);

        let draft = ImportedPlaylist {
            name: "Draft".into(),
            tracks: vec![crate::import::ImportedTrack {
                title: "T".into(),
                artist: "A".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        store.save_import_draft(&draft).unwrap();
        assert_eq!(store.import_draft().unwrap().tracks.len(), 1);
        store.clear_import_draft().unwrap();
        assert!(store.import_draft().is_none());

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn corrupt_file_falls_back_and_is_backed_up() {
        let (store, root) = temp_store("corrupt");
        std::fs::write(root.join("settings.json"), "{ not json").unwrap();
        let settings = store.settings();
        assert_eq!(settings.theme, "dark");
        assert!(root.join("settings.json.corrupt").exists());
        // Saving afterwards heals the main file.
        store.save_settings(&settings).unwrap();
        assert_eq!(store.settings().theme, "dark");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn art_cache_round_trip() {
        let (store, root) = temp_store("art");
        let url = "https://i.ytimg.com/vi/x/hqdefault.jpg";
        assert!(store.art_get(url).is_none());
        store.art_put(url, &[1, 2, 3, 4]).unwrap();
        assert_eq!(store.art_get(url).unwrap(), vec![1, 2, 3, 4]);
        assert_eq!(store.art_cache_bytes(), 4);
        store.clear_art_cache().unwrap();
        assert!(store.art_get(url).is_none());
        let _ = std::fs::remove_dir_all(root);
    }
}
