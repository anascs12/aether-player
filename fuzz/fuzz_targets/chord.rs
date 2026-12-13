#![no_main]
//! Shortcut chords from the settings file: parse → display → parse is
//! stable.
use aether_core::keymap::Chord;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(s) = std::str::from_utf8(data) else { return };
    let Some(c) = Chord::parse(s) else { return };
    let shown = c.to_string();
    assert_eq!(Chord::parse(&shown), Some(c), "{s:?} -> {shown:?}");
});
