#![no_main]
//! File-name heuristics and small text parsers: episode numbers, natural
//! sort (must be a consistent ordering), clock times and percent-decoding.
use aether_core::episode::parse_episode;
use aether_core::media::{natural_cmp, percent_decode};
use aether_core::time::MediaTime;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    let (a, b) = text.split_at(text.char_indices().nth(text.chars().count() / 2).map_or(text.len(), |(i, _)| i));
    let _ = parse_episode(a);
    let _ = percent_decode(&text);
    if let Some(t) = MediaTime::parse_clock(&text) {
        // Negative values are allowed only with an explicit leading '-'
        // (e.g. "-0:05" for relative jumps).
        assert!(t >= MediaTime::ZERO || text.trim().starts_with('-'), "{text:?} -> {t:?}");
    }
    assert_eq!(natural_cmp(a, b), natural_cmp(b, a).reverse(), "{a:?} vs {b:?}");
    assert_eq!(natural_cmp(a, a), std::cmp::Ordering::Equal);
});
