//! PolarB core: pure-Rust data models, YouTube Music InnerTube client, audio
//! stream resolution, lyrics, imports, scrobbling, stats and local storage.
//! No Android types live here, so everything is testable on a normal desktop.

pub mod http;
pub mod import;
pub mod lrc;
pub mod lyrics;
pub mod lyrics_format;
pub mod lyrics_sources;
pub mod model;
pub mod palette;
pub mod scrobble;
pub mod stats;
pub mod store;
pub mod stream;
pub mod util;
pub mod ytmusic;

pub use http::Http;
pub use store::Store;

/// Version reported to ListenBrainz / Discord and shown in Settings.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
