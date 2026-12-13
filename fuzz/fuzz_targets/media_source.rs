#![no_main]
//! URL/path validation: never panics, and every accepted source survives a
//! round trip through `to_uri`, with credentials removed for network URLs.
use aether_core::media::MediaSource;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(s) = std::str::from_utf8(data) else { return };
    let Ok(src) = MediaSource::parse(s) else { return };
    let _ = src.display_name();
    let _ = src.key();
    let _ = src.to_ffmpeg_url();
    let uri = src.to_uri();
    match &src {
        MediaSource::File(p) if p.is_absolute() => {
            assert_eq!(MediaSource::parse(&uri).ok(), Some(src.clone()), "{uri}");
        }
        MediaSource::File(_) => {}
        MediaSource::Url(_) => {
            assert!(MediaSource::parse(&uri).is_ok(), "{s:?} -> {uri:?}");
            // No userinfo may remain in the authority part.
            let authority = uri
                .split_once("://")
                .map_or("", |(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or(""));
            assert!(!authority.contains('@'), "{s:?} -> {uri:?}");
            // What is shown on screen is the same credential-free URI.
            assert_eq!(src.location_for_display(), uri);
        }
    }
});
