//! Backend-independent model of Aether Player.
//!
//! Nothing in this crate touches FFmpeg, audio devices or the GPU, so it is
//! fully unit-testable: time arithmetic, clocks, the playback state machine,
//! the UI↔engine protocol, playlists, settings, key bindings and file-name
//! heuristics.

pub mod clock;
pub mod episode;
pub mod keymap;
pub mod media;
pub mod player;
pub mod playlist;
pub mod settings;
pub mod state;
pub mod time;

pub use media::MediaSource;
pub use player::{Command, Event, MediaInfo, TrackId, TrackInfo, TrackKind};
pub use state::PlaybackState;
pub use time::MediaTime;

/// Application name (branding is configurable at build time).
pub const APP_NAME: &str = match option_env!("AETHER_APP_NAME") {
    Some(n) => n,
    None => "Aether Player",
};

/// Reverse-DNS application id used for config directories and desktop integration.
pub const APP_ID: &str = "io.github.anascs12.Aether";
