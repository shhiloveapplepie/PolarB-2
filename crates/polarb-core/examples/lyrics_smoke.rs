use polarb_core::lyrics::{fetch_lyrics, provider_order, LyricsOptions};
use polarb_core::model::Track;
use polarb_core::Http;

fn main() {
    let http = Http::new();
    let tests = [
        Track::yt("dQw4w9WgXcQ", "Never Gonna Give You Up", "Rick Astley"),
        Track::yt("kffacxfA7G4", "Baby", "Justin Bieber"),
        Track::yt("", "晴天", "周杰伦"),
    ];
    for mut track in tests {
        if track.key == "yt:" {
            track.key = "local:qingtian".into();
        }
        println!("== {} — {} ({})", track.title, track.artist, track.key);
        for provider in provider_order("") {
            let mut options = LyricsOptions::default();
            options.order = provider.id().to_string();
            let doc = match fetch_lyrics(&http, &track, &options) {
                Ok(Some(doc)) => doc,
                Ok(None) => {
                    println!("  {:<24} none", provider.label());
                    continue;
                }
                Err(error) => {
                    println!("  {:<24} ERR {error}", provider.label());
                    continue;
                }
            };
            let words: usize = doc.lines.iter().map(|l| l.words.len()).sum();
            let timed = doc.lines.iter().filter(|l| l.time_ms.is_some()).count();
            let first = doc.lines.iter().find(|l| !l.text.is_empty()).map(|l| l.text.chars().take(24).collect::<String>()).unwrap_or_default();
            println!("  {:<24} source={} lines={} timed={} words={} synced={} first={:?}", provider.label(), doc.source, doc.lines.len(), timed, words, doc.synced, first);
        }
    }
}
