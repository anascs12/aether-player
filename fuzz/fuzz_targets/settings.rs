#![no_main]
//! Settings files are user-editable: loading never panics, validation
//! leaves values in range, and a loaded file saves and reloads unchanged.
use aether_core::settings::Settings;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else { return };
    let Ok(s) = Settings::from_toml(text) else { return };
    assert!((0.0..=1.5).contains(&s.audio.volume));
    assert!((0.25..=4.0).contains(&s.playback.default_speed));
    let saved = s.to_toml().expect("valid settings must serialise");
    let again = Settings::from_toml(&saved).expect("saved settings must load");
    assert_eq!(again, s);
});
