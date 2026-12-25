//! Live smoke test for the core network clients. Run with:
//! `cargo run -p polarb-core --example smoke`
//! It uses only public endpoints (no account cookie needed).

use anyhow::Result;
use polarb_core::import::import_spotify;
use polarb_core::lyrics::{fetch_lyrics, LyricsOptions};
use polarb_core::model::Track;
use polarb_core::stream::resolve_audio;
use polarb_core::ytmusic::{SearchFilter, YtMusic};
use polarb_core::Http;

fn main() -> Result<()> {
    let yt = YtMusic::new();
    let http = Http::new();

    let results = yt.search("never gonna give you up", SearchFilter::Songs)?;
    let song = results
        .songs
        .first()
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("no songs returned"))?;
    println!("search songs: {} first: {} — {} ({}) video_id={:?}", results.songs.len(), song.title, song.artist, song.duration, song.video_id);
    println!("  thumbnail: {:?}", song.thumbnail);

    let video_id = song.video_id.clone().unwrap();
    match resolve_audio(&http, &video_id, true) {
        Ok(stream) => println!(
            "stream: itag={} mime={} bitrate={} dur={:?} loudness_db={:?} abs={:?} gain@-14={:.2} url_len={}",
            stream.itag,
            stream.mime,
            stream.bitrate,
            stream.duration_secs,
            stream.loudness_db,
            stream.absolute_lufs,
            stream.gain_db_for_target(-14.0),
            stream.url.len()
        ),
        Err(error) => println!("stream ERROR: {error}"),
    }

    let albums = yt.search("abbey road", SearchFilter::Albums)?;
    println!("search albums: {}", albums.albums.len());
    if let Some(card) = albums.albums.first() {
        println!("  album card: {} | {} | {}", card.title, card.subtitle, card.id);
        match yt.browse_album(&card.id) {
            Ok(album) => {
                println!(
                    "album: {} — {} year={:?} tracks={} first={:?}",
                    album.title,
                    album.artist,
                    album.year,
                    album.tracks.len(),
                    album.tracks.first().map(|t| (&t.title, t.duration, t.track_no))
                );
            }
            Err(error) => println!("  album ERROR: {error}"),
        }
    }

    let artists = yt.search("rick astley", SearchFilter::Artists)?;
    println!("search artists: {}", artists.artists.len());
    if let Some(card) = artists.artists.first() {
        println!("  artist card: {} | {} | {}", card.title, card.subtitle, card.id);
        match yt.browse_artist(&card.id) {
            Ok(page) => println!(
                "artist: {} top_songs={} albums={} singles={} related={} videos={} desc={:?}",
                page.name,
                page.top_songs.len(),
                page.albums.len(),
                page.singles.len(),
                page.related.len(),
                page.videos.len(),
                page.description.map(|d| d.chars().take(60).collect::<String>())
            ),
            Err(error) => println!("  artist ERROR: {error}"),
        }
    }

    let playlists = yt.search("lofi", SearchFilter::Playlists)?;
    println!("search playlists: {}", playlists.playlists.len());
    if let Some(card) = playlists.playlists.first() {
        println!("  playlist card: {} | {} | {} | {:?}", card.title, card.subtitle, card.id, card.kind);
        match yt.browse_playlist(&card.id, None, 1) {
            Ok(playlist) => println!(
                "playlist: {} owner={:?} count={:?} tracks={} first={:?}",
                playlist.title,
                playlist.owner,
                playlist.track_count,
                playlist.tracks.len(),
                playlist.tracks.first().map(|t| (&t.title, &t.artist, t.duration))
            ),
            Err(error) => println!("  playlist ERROR: {error}"),
        }
    }

    match yt.home(None) {
        Ok(shelves) => {
            println!("home shelves: {}", shelves.len());
            for shelf in shelves.iter().take(5) {
                println!("  shelf '{}' items={} first={:?}", shelf.title, shelf.items.len(), shelf.items.first().map(|i| (&i.title, i.kind)));
            }
        }
        Err(error) => println!("home ERROR: {error}"),
    }

    match fetch_lyrics(&http, &Track::yt(&video_id, &song.title, &song.artist), &LyricsOptions::default()) {
        Ok(Some(doc)) => println!(
            "lyrics: source={} synced={} instrumental={} lines={} first={:?}",
            doc.source,
            doc.synced,
            doc.instrumental,
            doc.lines.len(),
            doc.lines.first().map(|l| (l.time_ms, &l.text))
        ),
        Ok(None) => println!("lyrics: none"),
        Err(error) => println!("lyrics ERROR: {error}"),
    }

    // A stable public playlist. If Spotify changes markup, report instead of failing.
    let spotify_url = "https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M";
    match import_spotify(&http, spotify_url) {
        Ok(playlist) => println!(
            "spotify: '{}' source={} tracks={} first={:?} warning={:?}",
            playlist.name,
            playlist.source,
            playlist.tracks.len(),
            playlist.tracks.first().map(|t| (&t.title, &t.artist, t.duration_ms)),
            playlist.warning
        ),
        Err(error) => println!("spotify ERROR: {error}"),
    }

    // Translation/romanization live check on a Japanese line.
    let mut doc = polarb_core::model::LyricsDoc {
        track_key: "test".into(),
        source: "test".into(),
        synced: false,
        instrumental: false,
        lines: vec![
            polarb_core::model::LyricLine { time_ms: None, text: "君の名前を呼ぶよ".into(), translation: None, romanization: None },
            polarb_core::model::LyricLine { time_ms: None, text: "風が吹いている".into(), translation: None, romanization: None },
        ],
        fetched_at: 0,
    };
    match polarb_core::lyrics::enrich_doc(&http, &mut doc, &LyricsOptions::new(true, true, "en")) {
        Ok(()) => println!(
            "translate/romanize: {:?}",
            doc.lines.iter().map(|l| (&l.translation, &l.romanization)).collect::<Vec<_>>()
        ),
        Err(error) => println!("translate ERROR: {error}"),
    }

    Ok(())
}
