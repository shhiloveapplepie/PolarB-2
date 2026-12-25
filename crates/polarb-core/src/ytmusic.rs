//! YouTube Music InnerTube client (WEB_REMIX) used for search, browsing and the
//! signed-in library. Account calls use the user's own session cookie and a
//! SAPISIDHASH authorization header; nothing is sent anywhere else.

use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::collections::HashSet;

use crate::http::{h, Headers, Http};
use crate::model::*;
use crate::util::*;

pub const YTM_ORIGIN: &str = "https://music.youtube.com";
pub const WEB_REMIX_VERSION: &str = "1.20261213.16.00";
pub const WEB_REMIX_KEY: &str = "AIzaSyC9XL3ZjWddXya6X74dJoCTL-WEYFDNX30";
pub const WEB_REMIX_CLIENT_NAME: &str = "67";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchFilter {
    Songs,
    Videos,
    Albums,
    Artists,
    Playlists,
}

impl SearchFilter {
    pub fn param(self) -> &'static str {
        match self {
            SearchFilter::Songs => "EgWKAQIIAWoKEAkQBRAKEAMQBA%3D%3D",
            SearchFilter::Videos => "EgWKAQIQAWoKEAkQChAFEAMQBA%3D%3D",
            SearchFilter::Albums => "EgWKAQIYAWoKEAkQChAFEAMQBA%3D%3D",
            SearchFilter::Artists => "EgWKAQIgAWoKEAkQBRAKEAMQBA%3D%3D",
            SearchFilter::Playlists => "EgWKAQIoAWoKEAkQChAFEAMQBA%3D%3D",
        }
    }
}

#[derive(Clone)]
pub struct YtMusic {
    http: Http,
    pub language: String,
    pub region: String,
}

impl Default for YtMusic {
    fn default() -> Self {
        Self::new()
    }
}

impl YtMusic {
    pub fn new() -> Self {
        Self {
            http: Http::new(),
            language: "en".into(),
            region: "US".into(),
        }
    }

    pub fn with_locale(language: &str, region: &str) -> Self {
        Self {
            http: Http::new(),
            language: language.to_string(),
            region: region.to_string(),
        }
    }

    pub fn http(&self) -> &Http {
        &self.http
    }

    // ------------------------------------------------------------------
    // Transport / auth
    // ------------------------------------------------------------------

    fn base_headers(&self) -> Headers {
        vec![
            h("X-Goog-Api-Key", WEB_REMIX_KEY),
            h("X-YouTube-Client-Name", WEB_REMIX_CLIENT_NAME),
            h("X-YouTube-Client-Version", WEB_REMIX_VERSION),
            h("Origin", YTM_ORIGIN),
            h("Referer", format!("{YTM_ORIGIN}/")),
            h("Accept-Language", format!("{}-{},{};q=0.8", self.language, self.region, self.language)),
        ]
    }

    fn auth_headers(&self, account: &Account) -> Result<Headers> {
        let cookie = normalize_cookie_input(&account.cookie);
        validate_cookie(&cookie).map_err(|message| anyhow!(message))?;
        let sapisid = sapisid_from_cookie(&cookie).ok_or_else(|| anyhow!("The account cookie is missing SAPISID"))?;
        let timestamp = now_unix();
        let mut headers = self.base_headers();
        headers.push(h("Cookie", cookie));
        headers.push(h("Authorization", sapisid_authorization(&sapisid, YTM_ORIGIN, timestamp)));
        headers.push(h("X-Origin", YTM_ORIGIN));
        headers.push(h("X-Goog-AuthUser", "0"));
        Ok(headers)
    }

    fn context(&self) -> Value {
        json!({
            "client": {
                "clientName": "WEB_REMIX",
                "clientVersion": WEB_REMIX_VERSION,
                "hl": self.language,
                "gl": self.region,
            }
        })
    }

    fn request(&self, endpoint: &str, mut payload: Value, account: Option<&Account>) -> Result<Value> {
        let url = format!("{YTM_ORIGIN}/youtubei/v1/{endpoint}?prettyPrint=false");
        let headers = match account {
            Some(account) => self.auth_headers(account)?,
            None => self.base_headers(),
        };
        let object = payload
            .as_object_mut()
            .ok_or_else(|| anyhow!("Invalid YouTube Music request payload"))?;
        object.insert("context".into(), self.context());
        let data = self.http.post_json(&url, &headers, &payload)?;
        if let Some(error) = data.get("error") {
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("YouTube Music returned an error");
            return Err(anyhow!("{message}"));
        }
        Ok(data)
    }

    /// Identify the signed-in account behind a cookie.
    pub fn account_info(&self, account: &Account) -> Result<AccountInfo> {
        let data = self.request("account/account_menu", json!({}), Some(account))?;
        let header = first_node(&data, "activeAccountHeaderRenderer")
            .ok_or_else(|| anyhow!("YouTube Music did not return account details. The cookie may have expired."))?;
        let name = text_of(header.get("accountName").unwrap_or(&Value::Null));
        let handle = header.get("channelHandle").map(text_of).filter(|value| !value.is_empty());
        let photo = header
            .get("accountPhoto")
            .and_then(best_thumbnail)
            .or_else(|| best_thumbnail(header));
        if name.is_empty() {
            return Err(anyhow!("The cookie is valid but no account name was found."));
        }
        Ok(AccountInfo {
            name,
            handle,
            photo,
        })
    }

    // ------------------------------------------------------------------
    // Search
    // ------------------------------------------------------------------

    pub fn search(&self, query: &str, filter: SearchFilter) -> Result<SearchResults> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(SearchResults::default());
        }
        let data = self.request(
            "search",
            json!({ "query": query, "params": filter.param() }),
            None,
        )?;
        let mut results = SearchResults::default();
        match filter {
            SearchFilter::Songs => results.songs = parse_track_rows(&data, false),
            SearchFilter::Videos => results.videos = parse_track_rows(&data, true),
            SearchFilter::Albums => results.albums = parse_cards(&data, Some(YtCardKind::Album)),
            SearchFilter::Artists => results.artists = parse_cards(&data, Some(YtCardKind::Artist)),
            SearchFilter::Playlists => results.playlists = parse_cards(&data, Some(YtCardKind::Playlist)),
        }
        Ok(results)
    }

    // ------------------------------------------------------------------
    // Browse: album / artist / playlist
    // ------------------------------------------------------------------

    pub fn browse_album(&self, browse_id: &str) -> Result<Album> {
        let data = self.request("browse", json!({ "browseId": browse_id }), None)?;
        let header = first_node(&data, "musicResponsiveHeaderRenderer")
            .or_else(|| first_node(&data, "musicDetailHeaderRenderer"))
            .or_else(|| first_node(&data, "musicVisualHeaderRenderer"))
            .ok_or_else(|| anyhow!("Album details were not found"))?;
        let title = header.get("title").map(text_of).unwrap_or_default();
        if title.is_empty() {
            return Err(anyhow!("Album not found or unavailable in your region."));
        }
        let subtitle = header.get("subtitle").map(text_of).unwrap_or_default();
        let subtitle_parts = split_meta(&subtitle);
        let year = subtitle_parts.iter().find_map(|part| parse_year(part));
        let strapline = header.get("straplineTextOne").cloned().unwrap_or(Value::Null);
        let artists = artist_refs_from(&strapline);
        let mut artist = artists.iter().map(|a| a.name.clone()).collect::<Vec<_>>().join(", ");
        if artist.is_empty() {
            artist = subtitle_parts
                .iter()
                .find(|part| parse_year(part).is_none() && !part.eq_ignore_ascii_case("album") && !part.eq_ignore_ascii_case("single") && !part.eq_ignore_ascii_case("ep"))
                .cloned()
                .unwrap_or_else(|| "Unknown artist".into());
        }
        let artist_id = artists.iter().find_map(|a| a.id.clone());
        let thumbnail = best_thumbnail(header);
        let description = first_node(&data, "musicDescriptionShelfRenderer")
            .and_then(|node| node.get("description"))
            .map(text_of)
            .filter(|value| !value.is_empty());

        let mut tracks = Vec::new();
        let mut seen = HashSet::new();
        let mut nodes: Vec<&Value> = Vec::new();
        for shelf in collect_nodes(&data, "musicShelfRenderer", 8) {
            // Only album track shelves have playable rows; related shelves on
            // album pages are two-row carousels.
            for row in collect_nodes(shelf, "musicResponsiveListItemRenderer", 300) {
                nodes.push(row);
            }
        }
        for row in nodes {
            let Some(video_id) = extract_video_id(row) else { continue };
            if !seen.insert(video_id.clone()) {
                continue;
            }
            let mut track = row_to_track(row, &video_id, Some(&title), Some(&artist), false);
            if track.artist == "Unknown artist" {
                track.artist = artist.clone();
                track.artists = artists.clone();
            }
            track.album_id = Some(browse_id.to_string());
            track.artist_id = track.artist_id.clone().or_else(|| artist_id.clone());
            track.track_no = Some((tracks.len() + 1) as u32);
            tracks.push(track);
        }
        Ok(Album {
            id: browse_id.to_string(),
            title,
            artist,
            artist_id,
            artists,
            year,
            thumbnail,
            description,
            tracks,
        })
    }

    pub fn browse_artist(&self, browse_id: &str) -> Result<ArtistPage> {
        let data = self.request("browse", json!({ "browseId": browse_id }), None)?;
        let header = first_node(&data, "musicImmersiveHeaderRenderer")
            .or_else(|| first_node(&data, "musicVisualHeaderRenderer"))
            .or_else(|| first_node(&data, "musicResponsiveHeaderRenderer"))
            .ok_or_else(|| anyhow!("Artist details were not found"))?;
        let name = header.get("title").map(text_of).unwrap_or_default();
        if name.is_empty() {
            return Err(anyhow!("Artist not found or unavailable in your region."));
        }
        let description = header
            .get("description")
            .map(text_of)
            .filter(|value| !value.is_empty())
            .or_else(|| {
                first_node(&data, "musicDescriptionShelfRenderer")
                    .and_then(|node| node.get("description"))
                    .map(text_of)
                    .filter(|value| !value.is_empty())
            });
        let thumbnail = best_thumbnail(header);
        let banner = header
            .get("banner")
            .and_then(best_thumbnail)
            .or_else(|| header.get("backgroundImage").and_then(best_thumbnail))
            .or_else(|| header.get("background").and_then(best_thumbnail))
            .or_else(|| first_node(&data, "musicVisualHeaderRenderer").and_then(|node| node.get("foregroundThumbnail")).and_then(best_thumbnail))
            .or_else(|| first_node(&data, "musicImmersiveHeaderRenderer").and_then(|node| node.get("backgroundImage")).and_then(best_thumbnail));
        let listeners = header
            .get("monthlyListenerCount")
            .map(text_of)
            .filter(|value| !value.is_empty())
            .or_else(|| {
                header.get("subtitle").map(text_of).filter(|value| {
                    let lower = value.to_lowercase();
                    lower.contains("monthly") || lower.contains("subscriber") || lower.contains("listener")
                })
            });

        let mut page = ArtistPage {
            id: browse_id.to_string(),
            name,
            description,
            thumbnail,
            banner,
            listeners,
            ..Default::default()
        };

        // Top songs shelf.
        for shelf in collect_nodes(&data, "musicShelfRenderer", 12) {
            let shelf_title = shelf.get("title").map(text_of).unwrap_or_default().to_lowercase();
            if shelf_title.contains("top") || shelf_title.contains("popular") || shelf_title.contains("song") {
                for row in collect_nodes(shelf, "musicResponsiveListItemRenderer", 40) {
                    let Some(video_id) = extract_video_id(row) else { continue };
                    if page.top_songs.iter().any(|t| t.video_id.as_deref() == Some(video_id.as_str())) {
                        continue;
                    }
                    let mut track = row_to_track(row, &video_id, None, Some(&page.name), false);
                    if track.artist == "Unknown artist" {
                        track.artist = page.name.clone();
                    }
                    track.artist_id = track.artist_id.clone().or_else(|| Some(browse_id.to_string()));
                    if track.artists.iter().all(|a| a.id.as_deref() != Some(browse_id)) {
                        track.artists.insert(0, ArtistRef { name: page.name.clone(), id: Some(browse_id.to_string()) });
                    }
                    page.top_songs.push(track);
                }
            }
        }

        // Carousels: albums, singles, playlists, related artists, videos.
        for carousel in collect_nodes(&data, "musicCarouselShelfRenderer", 24) {
            let shelf_title = carousel
                .get("header")
                .and_then(|header| header.get("musicCarouselShelfBasicHeaderRenderer"))
                .and_then(|header| header.get("title"))
                .map(text_of)
                .unwrap_or_default();
            let lower = shelf_title.to_lowercase();
            let is_singles = lower.contains("single");
            let is_related = lower.contains("similar") || lower.contains("fans might") || lower.contains("related");
            let Some(contents) = carousel.get("contents").and_then(Value::as_array) else { continue };
            for item in contents {
                let Some(card) = parse_card_from_node(item) else { continue };
                match card.kind {
                    YtCardKind::Album => {
                        if is_singles {
                            push_unique(&mut page.singles, card);
                        } else {
                            push_unique(&mut page.albums, card);
                        }
                    }
                    YtCardKind::Artist => {
                        if is_related
                            || card.id != browse_id
                            || lower.contains("collab")
                            || lower.contains("appears")
                        {
                            push_unique(&mut page.related, card);
                        }
                    }
                    YtCardKind::Playlist => {
                        if lower.contains("playlist") || lower.contains("mix") {
                            push_unique(&mut page.playlists, card);
                        }
                    }
                    YtCardKind::Video | YtCardKind::Song => {
                        if lower.contains("video") {
                            push_unique(&mut page.videos, card);
                        }
                    }
                    _ => {}
                }
            }
        }
        if let Some(shelf) = first_node(&data, "musicShelfRenderer") {
            // Some artist pages expose "Videos" as a regular shelf instead.
            let shelf_title = shelf.get("title").map(text_of).unwrap_or_default().to_lowercase();
            if shelf_title.contains("video") {
                for row in collect_nodes(shelf, "musicResponsiveListItemRenderer", 20) {
                    if let Some(video_id) = extract_video_id(row) {
                        let card = YtCard {
                            id: video_id.clone(),
                            video_id: Some(video_id),
                            title: row_columns(row).first().cloned().unwrap_or_default(),
                            subtitle: row_columns(row).get(1).cloned().unwrap_or_default(),
                            thumbnail: best_thumbnail(row),
                            kind: YtCardKind::Video,
                        };
                        if !card.title.is_empty() {
                            push_unique(&mut page.videos, card);
                        }
                    }
                }
            }
        }
        page.albums.truncate(24);
        page.singles.truncate(16);
        page.related.truncate(16);
        page.playlists.truncate(12);
        page.videos.truncate(12);
        Ok(page)
    }

    pub fn browse_playlist(&self, id_or_browse: &str, account: Option<&Account>, max_pages: usize) -> Result<Playlist> {
        let browse_id = if id_or_browse.starts_with("VL") {
            id_or_browse.to_string()
        } else {
            format!("VL{id_or_browse}")
        };
        let first = self.request("browse", json!({ "browseId": browse_id }), account)?;
        let header = first_node(&first, "musicResponsiveHeaderRenderer")
            .or_else(|| first_node(&first, "musicEditablePlaylistDetailHeaderRenderer"))
            .or_else(|| first_node(&first, "musicDetailHeaderRenderer"))
            .ok_or_else(|| anyhow!("Playlist not found or is private."))?;
        let header = if header.get("header").is_some() {
            header.get("header").unwrap_or(header)
        } else {
            header
        };
        let title = header.get("title").map(text_of).unwrap_or_else(|| "Playlist".into());
        let description = header
            .get("description")
            .map(text_of)
            .filter(|value| !value.is_empty())
            .or_else(|| {
                first_node(&first, "musicDescriptionShelfRenderer")
                    .and_then(|node| node.get("description"))
                    .map(text_of)
                    .filter(|value| !value.is_empty())
            });
        let thumbnail = best_thumbnail(header);
        let (owner, parsed_count) = playlist_header_info(header);

        let mut tracks = Vec::new();
        let mut seen = HashSet::new();
        let mut response = first;
        let mut page = 0usize;
        loop {
            let rows = collect_nodes(&response, "musicResponsiveListItemRenderer", 600);
            let mut added = 0usize;
            for row in rows {
                let Some(video_id) = extract_video_id(row) else { continue };
                if !seen.insert(video_id.clone()) {
                    continue;
                }
                let track = row_to_track(row, &video_id, None, None, false);
                if track.title.is_empty() {
                    continue;
                }
                tracks.push(track);
                added += 1;
            }
            page += 1;
            if page >= max_pages.max(1) || added == 0 {
                break;
            }
            let Some(token) = continuation_token(&response) else { break };
            match self.request("browse", json!({ "continuation": token }), account) {
                Ok(next) => response = next,
                Err(_) => break,
            }
        }
        Ok(Playlist {
            id: format!("ytm:{}", strip_vl(&browse_id)),
            title,
            description,
            thumbnail,
            owner,
            source: PlaylistSource::YouTube,
            remote_id: Some(strip_vl(&browse_id).to_string()),
            track_count: Some(parsed_count.unwrap_or(tracks.len() as u32).max(tracks.len() as u32)),
            tracks,
            created_at: 0,
            updated_at: now_unix(),
        })
    }

    // ------------------------------------------------------------------
    // Signed-in library
    // ------------------------------------------------------------------

    pub fn library_playlists(&self, account: &Account, max_pages: usize) -> Result<Vec<YtCard>> {
        let mut response = self.request("browse", json!({ "browseId": "FEmusic_liked_playlists" }), Some(account))?;
        let mut cards: Vec<YtCard> = Vec::new();
        let mut page = 0usize;
        loop {
            let found = parse_cards(&response, Some(YtCardKind::Playlist));
            let mut added = 0usize;
            for card in found {
                if card.title.eq_ignore_ascii_case("new playlist") || card.id.is_empty() {
                    continue;
                }
                if !cards.iter().any(|existing| existing.id == card.id) {
                    cards.push(card);
                    added += 1;
                }
            }
            page += 1;
            if page >= max_pages.max(1) || added == 0 {
                break;
            }
            let Some(token) = continuation_token(&response) else { break };
            match self.request("browse", json!({ "continuation": token }), Some(account)) {
                Ok(next) => response = next,
                Err(_) => break,
            }
        }
        Ok(cards)
    }

    pub fn liked_songs(&self, account: &Account, max_pages: usize) -> Result<Vec<Track>> {
        let mut response = self.request("browse", json!({ "browseId": "FEmusic_liked_videos" }), Some(account))?;
        let mut tracks: Vec<Track> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut page = 0usize;
        loop {
            let mut added = 0usize;
            for row in collect_nodes(&response, "musicResponsiveListItemRenderer", 500) {
                let Some(video_id) = extract_video_id(row) else { continue };
                if !seen.insert(video_id.clone()) {
                    continue;
                }
                let track = row_to_track(row, &video_id, None, None, false);
                if track.title.is_empty() || track.title.eq_ignore_ascii_case("shuffle all") {
                    continue;
                }
                tracks.push(track);
                added += 1;
            }
            page += 1;
            if page >= max_pages.max(1) || added == 0 {
                break;
            }
            let Some(token) = continuation_token(&response) else { break };
            match self.request("browse", json!({ "continuation": token }), Some(account)) {
                Ok(next) => response = next,
                Err(_) => break,
            }
        }
        Ok(tracks)
    }

    pub fn library_subscriptions(&self, account: &Account, max_pages: usize) -> Result<Vec<YtCard>> {
        let mut response = self.request("browse", json!({ "browseId": "FEmusic_library_corpus_artists" }), Some(account))?;
        let mut cards: Vec<YtCard> = Vec::new();
        let mut page = 0usize;
        loop {
            let mut added = 0usize;
            for card in parse_cards(&response, Some(YtCardKind::Artist)) {
                if card.kind != YtCardKind::Artist || !card.id.starts_with("UC") {
                    continue;
                }
                if !cards.iter().any(|existing| existing.id == card.id) {
                    cards.push(card);
                    added += 1;
                }
            }
            page += 1;
            if page >= max_pages.max(1) || added == 0 {
                break;
            }
            let Some(token) = continuation_token(&response) else { break };
            match self.request("browse", json!({ "continuation": token }), Some(account)) {
                Ok(next) => response = next,
                Err(_) => break,
            }
        }
        Ok(cards)
    }

    pub fn home(&self, account: Option<&Account>) -> Result<Vec<YtHomeShelf>> {
        let data = self.request("browse", json!({ "browseId": "FEmusic_home" }), account)?;
        let mut shelves: Vec<YtHomeShelf> = Vec::new();
        for carousel in collect_nodes(&data, "musicCarouselShelfRenderer", 30) {
            let header = carousel
                .get("header")
                .and_then(|header| header.get("musicCarouselShelfBasicHeaderRenderer"));
            let title = header
                .and_then(|header| header.get("title"))
                .map(text_of)
                .unwrap_or_default();
            if title.is_empty() {
                continue;
            }
            let subtitle = header
                .and_then(|header| header.get("subtitle"))
                .map(text_of)
                .filter(|value| !value.is_empty());
            let mut items: Vec<YtCard> = Vec::new();
            if let Some(contents) = carousel.get("contents").and_then(Value::as_array) {
                for item in contents {
                    if let Some(card) = parse_card_from_node(item) {
                        if card.title.is_empty() || (card.id.is_empty() && card.video_id.is_none()) {
                            continue;
                        }
                        push_unique(&mut items, card);
                        if items.len() >= 24 {
                            break;
                        }
                    }
                }
            }
            if !items.is_empty() {
                shelves.push(YtHomeShelf { title, subtitle, items });
            }
            if shelves.len() >= 12 {
                break;
            }
        }
        Ok(shelves)
    }

    /// Like / unlike a song on the signed-in YouTube Music account.
    pub fn set_like(&self, account: &Account, video_id: &str, liked: bool) -> Result<()> {
        let endpoint = if liked { "like/like" } else { "like/removelike" };
        let data = self.request(endpoint, json!({ "target": { "videoId": video_id } }), Some(account))?;
        if let Some(error) = data.get("error") {
            return Err(anyhow!("YouTube Music rejected the like: {error}"));
        }
        Ok(())
    }
}

// ----------------------------------------------------------------------
// Parsing helpers
// ----------------------------------------------------------------------

fn split_meta(text: &str) -> Vec<String> {
    text.split(['•', '·'])
        .map(|part| clean_text(part))
        .filter(|part| !part.is_empty())
        .collect()
}

fn parse_year(text: &str) -> Option<u32> {
    text.split(|c: char| !c.is_ascii_digit())
        .filter(|token| token.len() == 4)
        .find_map(|token| {
            let year: u32 = token.parse().ok()?;
            (1900..=2100).contains(&year).then_some(year)
        })
}

fn row_columns(row: &Value) -> Vec<String> {
    let mut cols = Vec::new();
    if let Some(columns) = row.get("flexColumns").and_then(Value::as_array) {
        for column in columns {
            let value = column
                .get("musicResponsiveListItemFlexColumnRenderer")
                .and_then(|renderer| renderer.get("text"))
                .cloned()
                .unwrap_or(Value::Null);
            cols.push(text_of(&value));
        }
    }
    cols
}

fn row_fixed_text(row: &Value) -> String {
    let mut out = String::new();
    if let Some(columns) = row.get("fixedColumns").and_then(Value::as_array) {
        for column in columns {
            if let Some(value) = column.get("musicResponsiveListItemFixedColumnRenderer").and_then(|renderer| renderer.get("text")) {
                out.push(' ');
                out.push_str(&text_of(value));
            }
        }
    }
    out
}

fn extract_video_id(node: &Value) -> Option<String> {
    if let Some(id) = node.get("playlistItemData").and_then(|data| data.get("videoId")).and_then(Value::as_str) {
        if !id.is_empty() {
            return Some(id.to_string());
        }
    }
    if let Some(id) = node
        .get("overlay")
        .and_then(|overlay| overlay.get("musicItemThumbnailOverlayRenderer"))
        .and_then(|overlay| overlay.get("content"))
        .and_then(|content| content.get("musicPlayButtonRenderer"))
        .and_then(|button| button.get("playNavigationEndpoint"))
        .and_then(|endpoint| endpoint.get("watchEndpoint"))
        .and_then(|watch| watch.get("videoId"))
        .and_then(Value::as_str)
    {
        if !id.is_empty() {
            return Some(id.to_string());
        }
    }
    if let Some(id) = node
        .get("navigationEndpoint")
        .and_then(|endpoint| endpoint.get("watchEndpoint"))
        .and_then(|watch| watch.get("videoId"))
        .and_then(Value::as_str)
    {
        if !id.is_empty() {
            return Some(id.to_string());
        }
    }
    if let Some(columns) = node.get("flexColumns").and_then(Value::as_array) {
        for column in columns {
            let runs = column
                .get("musicResponsiveListItemFlexColumnRenderer")
                .and_then(|renderer| renderer.get("text"))
                .and_then(|text| text.get("runs"))
                .and_then(Value::as_array);
            if let Some(runs) = runs {
                for run in runs {
                    if let Some(id) = run
                        .get("navigationEndpoint")
                        .and_then(|endpoint| endpoint.get("watchEndpoint"))
                        .and_then(|watch| watch.get("videoId"))
                        .and_then(Value::as_str)
                    {
                        if !id.is_empty() {
                            return Some(id.to_string());
                        }
                    }
                }
            }
        }
    }
    None
}

fn artist_refs_from(value: &Value) -> Vec<ArtistRef> {
    let mut artists = Vec::new();
    if let Some(runs) = value.get("runs").and_then(Value::as_array) {
        for run in runs {
            let name = run.get("text").and_then(Value::as_str).map(clean_text).unwrap_or_default();
            let id = run
                .get("navigationEndpoint")
                .and_then(|endpoint| endpoint.get("browseEndpoint"))
                .and_then(|browse| browse.get("browseId"))
                .and_then(Value::as_str)
                .filter(|id| id.starts_with("UC"))
                .map(ToString::to_string);
            if let Some(id) = id {
                if !name.is_empty() && !artists.iter().any(|artist: &ArtistRef| artist.id.as_deref() == Some(id.as_str())) {
                    artists.push(ArtistRef { name, id: Some(id) });
                }
            }
        }
    }
    artists
}

fn row_to_track(
    row: &Value,
    video_id: &str,
    album_hint: Option<&str>,
    artist_hint: Option<&str>,
    is_video: bool,
) -> Track {
    let cols = row_columns(row);
    let title = cols.first().cloned().unwrap_or_default();
    let metadata = cols.get(1).cloned().unwrap_or_default();
    let fixed = row_fixed_text(row);
    let parts = split_meta(&metadata);

    let mut artists: Vec<ArtistRef> = Vec::new();
    if let Some(columns) = row.get("flexColumns").and_then(Value::as_array) {
        for column in columns.iter().take(2) {
            if let Some(text) = column
                .get("musicResponsiveListItemFlexColumnRenderer")
                .and_then(|renderer| renderer.get("text"))
            {
                for artist in artist_refs_from(text) {
                    if !artists.iter().any(|existing| existing.id == artist.id) {
                        artists.push(artist);
                    }
                }
            }
        }
    }
    let mut artist = artists.iter().map(|a| a.name.clone()).collect::<Vec<_>>().join(", ");
    if artist.is_empty() {
        // Use the first metadata segment, but not a bare year or duration.
        artist = parts
            .iter()
            .find(|part| parse_year(part).is_none() && find_duration(part).is_none() && !part.eq_ignore_ascii_case("song") && !part.eq_ignore_ascii_case("video") && !part.eq_ignore_ascii_case("album"))
            .cloned()
            .or_else(|| artist_hint.map(ToString::to_string))
            .unwrap_or_else(|| "Unknown artist".into());
    }
    if artists.is_empty() && artist != "Unknown artist" {
        artists.push(ArtistRef {
            name: artist.clone(),
            id: None,
        });
    }
    let artist_id = artists.iter().find_map(|artist| artist.id.clone());

    // Different YouTube layouts put the duration in a fixed column or in the
    // fourth flex column, so scan every column after the title.
    let meta_scan = cols.iter().skip(1).cloned().collect::<Vec<_>>().join(" ");
    let duration = find_duration(&format!("{meta_scan} {fixed}")).unwrap_or(0);
    let album = album_hint.map(ToString::to_string).or_else(|| {
        if parts.len() >= 3 {
            let candidate = &parts[1];
            if parse_year(candidate).is_none() && find_duration(candidate).is_none() {
                Some(candidate.clone())
            } else {
                None
            }
        } else {
            None
        }
    });
    let thumbnail = best_thumbnail(row).or_else(|| Some(video_thumb(video_id)));
    let mut track = Track::yt(video_id, &title, &artist);
    track.artists = artists;
    track.album = album;
    track.artist_id = artist_id;
    track.duration = duration;
    track.thumbnail = thumbnail;
    track.is_video = is_video;
    track
}

fn parse_track_rows(data: &Value, is_video: bool) -> Vec<Track> {
    let mut tracks = Vec::new();
    let mut seen = HashSet::new();
    for row in collect_nodes(data, "musicResponsiveListItemRenderer", 80) {
        let Some(video_id) = extract_video_id(row) else { continue };
        if !seen.insert(video_id.clone()) {
            continue;
        }
        let track = row_to_track(row, &video_id, None, None, is_video);
        if track.title.is_empty() {
            continue;
        }
        tracks.push(track);
        if tracks.len() >= 30 {
            break;
        }
    }
    tracks
}

fn browse_prefix_for(browse_id: &str) -> YtCardKind {
    if browse_id.starts_with("MPRE") {
        YtCardKind::Album
    } else if browse_id.starts_with("UC") {
        YtCardKind::Artist
    } else if browse_id.starts_with("VL") || browse_id.starts_with("PL") || browse_id == "LM" {
        YtCardKind::Playlist
    } else if browse_id.starts_with("RD") {
        YtCardKind::Mix
    } else {
        YtCardKind::Other
    }
}

fn page_type_kind(node: &Value) -> Option<YtCardKind> {
    let page_type = first_node(node, "browseEndpointContextMusicConfig")
        .and_then(|config| config.get("pageType"))
        .and_then(Value::as_str)?;
    match page_type {
        "MUSIC_PAGE_TYPE_ALBUM" => Some(YtCardKind::Album),
        "MUSIC_PAGE_TYPE_ARTIST" => Some(YtCardKind::Artist),
        "MUSIC_PAGE_TYPE_PLAYLIST" | "MUSIC_PAGE_TYPE_AUDIO_PLAYLIST" => Some(YtCardKind::Playlist),
        "MUSIC_PAGE_TYPE_AUDIOBOOK" => Some(YtCardKind::Other),
        _ => None,
    }
}

fn find_prefixed_browse_id(node: &Value) -> Option<String> {
    for endpoint in collect_nodes(node, "browseEndpoint", 40) {
        if let Some(id) = endpoint.get("browseId").and_then(Value::as_str) {
            if id.starts_with("MPRE") || id.starts_with("UC") || id.starts_with("VL") || id.starts_with("PL") {
                return Some(id.to_string());
            }
        }
    }
    None
}

fn parse_card_from_node(node: &Value) -> Option<YtCard> {
    let (renderer, is_two_row) = if let Some(inner) = node.get("musicTwoRowItemRenderer") {
        (inner, true)
    } else if let Some(inner) = node.get("musicResponsiveListItemRenderer") {
        (inner, false)
    } else if node.get("title").is_some() || node.get("flexColumns").is_some() {
        (node, node.get("title").is_some())
    } else {
        return None;
    };

    let (title, subtitle, mut browse_id, video_id) = if is_two_row {
        let title = renderer.get("title").map(text_of).unwrap_or_default();
        let subtitle = renderer.get("subtitle").map(text_of).unwrap_or_default();
        let browse_id = renderer
            .get("navigationEndpoint")
            .and_then(|endpoint| endpoint.get("browseEndpoint"))
            .and_then(|browse| browse.get("browseId"))
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let video_id = renderer
            .get("navigationEndpoint")
            .and_then(|endpoint| endpoint.get("watchEndpoint"))
            .and_then(|watch| watch.get("videoId"))
            .and_then(Value::as_str)
            .map(ToString::to_string);
        (title, subtitle, browse_id, video_id)
    } else {
        let cols = row_columns(renderer);
        let title = cols.first().cloned().unwrap_or_default();
        let subtitle = cols
            .iter()
            .skip(1)
            .filter(|value| !value.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join(" • ");
        let browse_id = renderer
            .get("navigationEndpoint")
            .and_then(|endpoint| endpoint.get("browseEndpoint"))
            .and_then(|browse| browse.get("browseId"))
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .or_else(|| {
                renderer
                    .get("flexColumns")
                    .and_then(Value::as_array)
                    .and_then(|columns| columns.first())
                    .and_then(|column| column.get("musicResponsiveListItemFlexColumnRenderer"))
                    .and_then(|column| column.get("text"))
                    .and_then(|text| text.get("runs"))
                    .and_then(Value::as_array)
                    .and_then(|runs| {
                        runs.iter().find_map(|run| {
                            run.get("navigationEndpoint")
                                .and_then(|endpoint| endpoint.get("browseEndpoint"))
                                .and_then(|browse| browse.get("browseId"))
                                .and_then(Value::as_str)
                                .map(ToString::to_string)
                        })
                    })
            });
        let video_id = extract_video_id(renderer);
        (title, subtitle, browse_id, video_id)
    };

    if title.is_empty() {
        return None;
    }
    let page_kind = page_type_kind(renderer);
    if browse_id.is_none() {
        browse_id = find_prefixed_browse_id(renderer).filter(|id| {
            // For a row with a playable video, don't hijack an artist link.
            video_id.is_none() || page_kind.is_some() || id.starts_with("MPRE") || id.starts_with("VL")
        });
    }
    let mut kind = match &browse_id {
        Some(id) => browse_prefix_for(id),
        None => YtCardKind::Other,
    };
    if kind == YtCardKind::Other {
        if let Some(page_kind) = page_kind {
            kind = page_kind;
        } else if video_id.is_some() {
            kind = if is_two_row { YtCardKind::Video } else { YtCardKind::Song };
        }
    }
    if kind == YtCardKind::Other && !is_two_row && video_id.is_some() {
        kind = YtCardKind::Song;
    }
    if let Some(id) = &browse_id {
        if id.starts_with("RD") {
            kind = YtCardKind::Mix;
        }
    }
    let thumbnail = best_thumbnail(renderer);
    let id = browse_id
        .or_else(|| video_id.clone())
        .unwrap_or_default();
    Some(YtCard {
        id,
        title,
        subtitle,
        thumbnail,
        kind,
        video_id,
    })
}

fn parse_cards(data: &Value, expected: Option<YtCardKind>) -> Vec<YtCard> {
    let mut cards: Vec<YtCard> = Vec::new();
    // Responsive rows are the primary search result shape.
    for row in collect_nodes(data, "musicResponsiveListItemRenderer", 120) {
        if let Some(card) = parse_card_from_node(row) {
            if expected.map(|kind| card.kind == kind || (kind == YtCardKind::Playlist && card.kind == YtCardKind::Mix)).unwrap_or(true) {
                push_unique(&mut cards, card);
            }
        }
    }
    // Two-row cards appear in additions and continuation grids.
    for row in collect_nodes(data, "musicTwoRowItemRenderer", 120) {
        if let Some(card) = parse_card_from_node(row) {
            if expected.map(|kind| card.kind == kind || (kind == YtCardKind::Playlist && card.kind == YtCardKind::Mix)).unwrap_or(true) {
                push_unique(&mut cards, card);
            }
        }
    }
    cards
}

fn push_unique(cards: &mut Vec<YtCard>, card: YtCard) {
    if card.title.is_empty() {
        return;
    }
    let duplicate = cards.iter().any(|existing| {
        (!card.id.is_empty() && existing.id == card.id)
            || (card.video_id.is_some() && existing.video_id == card.video_id && card.kind == existing.kind)
    });
    if !duplicate {
        cards.push(card);
    }
}

fn is_generic_playlist_word(word: &str) -> bool {
    matches!(
        word.trim().to_ascii_lowercase().as_str(),
        "playlist"
            | "public"
            | "private"
            | "unlisted"
            | "community playlist"
            | "auto-generated"
            | "auto generated"
            | "user playlist"
            | "podcast"
            | "audiobook"
            | "album"
            | "single"
            | "ep"
            | "mix"
    )
}

fn looks_like_count_or_stat(part: &str) -> bool {
    let lower = part.to_lowercase();
    let first = lower.chars().find(|c| !c.is_whitespace()).unwrap_or(' ');
    first.is_ascii_digit()
        || lower.contains("song")
        || lower.contains("view")
        || lower.contains("play")
        || lower.contains("like")
        || lower.contains("hour")
        || lower.contains("minute")
        || lower.contains("updated")
        || lower.contains("subscriber")
}

/// Number immediately before the word "song"/"songs" in e.g. "26 songs • 1 hour".
fn count_songs_in(text: &str) -> Option<u32> {
    let lower = text.to_lowercase();
    let before = lower.split("song").next()?;
    if before.len() == lower.len() {
        return None;
    }
    let digits: String = before
        .chars()
        .rev()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit() || *c == ',')
        .filter(|c| c.is_ascii_digit())
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    digits.parse().ok()
}

/// Extract owner and song count from the many header fields YouTube uses for
/// playlists (the same data moves between `subtitle`, `straplineTextOne` and
/// `secondSubtitle` across layout experiments).
fn playlist_header_info(header: &Value) -> (Option<String>, Option<u32>) {
    let text_fields = ["subtitle", "straplineTextOne", "straplineTextTwo", "secondSubtitle", "description"];
    let mut owner: Option<String> = None;
    let mut count: Option<u32> = None;
    for field in text_fields {
        let Some(value) = header.get(field) else { continue };
        let text = text_of(value);
        if text.is_empty() {
            continue;
        }
        if count.is_none() {
            count = count_songs_in(&text);
        }
        if owner.is_none() {
            for part in split_meta(&text) {
                if is_generic_playlist_word(&part) || looks_like_count_or_stat(&part) {
                    continue;
                }
                owner = Some(part);
                break;
            }
        }
    }
    (owner, count)
}

fn continuation_token(data: &Value) -> Option<String> {
    for node in collect_nodes(data, "continuationItemRenderer", 6) {
        if let Some(token) = first_node(node, "continuationCommand")
            .and_then(|command| command.get("token"))
            .and_then(Value::as_str)
        {
            if !token.is_empty() {
                return Some(token.to_string());
            }
        }
    }
    None
}

fn strip_vl(browse_id: &str) -> &str {
    browse_id.strip_prefix("VL").unwrap_or(browse_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_params_are_stable() {
        assert_eq!(SearchFilter::Songs.param(), "EgWKAQIIAWoKEAkQBRAKEAMQBA%3D%3D");
        assert_eq!(SearchFilter::Artists.param(), "EgWKAQIgAWoKEAkQBRAKEAMQBA%3D%3D");
    }

    #[test]
    fn parses_a_row() {
        let row = json!({
            "playlistItemData": {"videoId": "abc123"},
            "flexColumns": [
                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "My Song"}]}}},
                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [
                    {"text": "The Artist", "navigationEndpoint": {"browseEndpoint": {"browseId": "UCartist"}}},
                    {"text": " • Album Name • 3:45"}
                ]}}}
            ],
            "thumbnail": {"musicThumbnailRenderer": {"thumbnail": {"thumbnails": [
                {"url": "https://yt3.googleusercontent.com/a=w60-h60", "width": 60, "height": 60},
                {"url": "https://yt3.googleusercontent.com/a=w544-h544", "width": 544, "height": 544}
            ]}}}
        });
        let track = row_to_track(&row, "abc123", None, None, false);
        assert_eq!(track.title, "My Song");
        assert_eq!(track.artist, "The Artist");
        assert_eq!(track.artist_id.as_deref(), Some("UCartist"));
        assert_eq!(track.album.as_deref(), Some("Album Name"));
        assert_eq!(track.duration, 225);
        assert_eq!(track.thumbnail.as_deref(), Some("https://yt3.googleusercontent.com/a=w1000-h1000-l90-rj"));
    }

    #[test]
    fn parses_two_row_album_card() {
        let node = json!({"musicTwoRowItemRenderer": {
            "title": {"runs": [{"text": "Dream Album"}]},
            "subtitle": {"runs": [{"text": "Album • 2025"}]},
            "navigationEndpoint": {"browseEndpoint": {"browseId": "MPREb_test"}},
            "thumbnailRenderer": {"musicThumbnailRenderer": {"thumbnail": {"thumbnails": [{"url": "https://yt3.googleusercontent.com/x=w60-h60", "width": 60, "height": 60}]}}}
        }});
        let card = parse_card_from_node(&node).unwrap();
        assert_eq!(card.kind, YtCardKind::Album);
        assert_eq!(card.id, "MPREb_test");
        assert_eq!(card.title, "Dream Album");
    }

    #[test]
    fn parses_album_row_duration_from_fixed_column_runs() {
        let row = json!({
            "playlistItemData": {"videoId": "45cYwDMibGo"},
            "flexColumns": [
                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "Come Together (2019 Mix)"}]}}},
                {"musicResponsiveListItemFlexColumnRenderer": {"text": {}}},
                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "354M plays"}]}}}
            ],
            "fixedColumns": [
                {"musicResponsiveListItemFixedColumnRenderer": {"text": {"runs": [{"text": "4:21"}], "accessibility": {"accessibilityData": {"label": "4 minutes, 21 seconds"}}}}}
            ]
        });
        let track = row_to_track(&row, "45cYwDMibGo", Some("Abbey Road"), Some("The Beatles"), false);
        assert_eq!(track.duration, 261);
        assert_eq!(track.title, "Come Together (2019 Mix)");
    }

    #[test]
    fn year_detection() {
        assert_eq!(parse_year("Album • 2024"), Some(2024));
        assert_eq!(parse_year("2024"), Some(2024));
        assert_eq!(parse_year("Album • 24"), None);
    }
}
