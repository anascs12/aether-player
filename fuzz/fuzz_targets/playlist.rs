#![no_main]
//! M3U/M3U8/PLS parsing of untrusted playlist files: never panics and
//! never yields more entries than input lines.
use aether_core::playlist::{is_hls, parse_m3u, parse_pls};
use libfuzzer_sys::fuzz_target;
use std::path::Path;

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    let lines = text.lines().count();
    let base = Some(Path::new("/media/list"));
    let _ = is_hls(&text);
    assert!(parse_m3u(&text, base).len() <= lines);
    assert!(parse_m3u(&text, None).len() <= lines);
    assert!(parse_pls(&text, base).len() <= lines);
});
