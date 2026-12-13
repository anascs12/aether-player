//! Engine configuration, derived from the user's settings.

use aether_core::player::{AudioDsp, Deinterlace};
use aether_core::settings::{HwDecode, ReplayGainMode, Settings, Subtitles};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub struct EngineConfig {
    pub hwaccel: bool,
    /// 0 = automatic.
    pub decoder_threads: u32,
    pub audio_device: Option<String>,
    pub volume: f32,
    pub muted: bool,
    pub pitch_correction: bool,
    pub deinterlace: Deinterlace,
    pub dsp: AudioDsp,
    pub replaygain: ReplayGainMode,
    pub subtitles: Subtitles,
    pub preferred_audio_languages: Vec<String>,
    pub network_timeout: Duration,
    pub network_reconnect: bool,
    pub user_agent: Option<String>,
    /// How much a network stream buffers before (re)starting.
    pub network_caching: Duration,
    /// Upper bound for demuxed-but-undecoded data.
    pub max_queue_bytes: usize,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self::from_settings(&Settings::default())
    }
}

impl EngineConfig {
    pub fn from_settings(s: &Settings) -> Self {
        Self {
            hwaccel: s.video.hardware_decoding == HwDecode::Auto,
            decoder_threads: s.advanced.decoder_threads,
            audio_device: s.audio.device.clone(),
            volume: s.audio.volume,
            muted: s.audio.muted,
            pitch_correction: s.playback.pitch_correction,
            deinterlace: s.video.deinterlace,
            dsp: AudioDsp {
                eq_enabled: s.audio.eq_enabled,
                eq_bands: s.audio.eq_bands,
                eq_preamp: s.audio.eq_preamp,
                balance: s.audio.balance,
                channel_mode: s.audio.channel_mode,
                normalize: s.audio.normalize,
                replaygain_db: 0.0,
            },
            replaygain: s.audio.replaygain,
            subtitles: s.subtitles.clone(),
            preferred_audio_languages: s.audio.preferred_languages.clone(),
            network_timeout: Duration::from_secs(u64::from(s.network.timeout_s.max(1))),
            network_reconnect: s.network.reconnect,
            user_agent: s
                .network
                .user_agent
                .clone()
                .filter(|u| !u.trim().is_empty()),
            network_caching: Duration::from_millis(u64::from(s.network.caching_ms)),
            max_queue_bytes: (s.advanced.max_packet_queue_mb.clamp(8, 1024) as usize) << 20,
        }
    }
}

/// Parses a ReplayGain tag value such as `"-6.48 dB"` into decibels.
pub fn parse_replaygain(v: &str) -> Option<f32> {
    let t = v.trim();
    let num = t
        .strip_suffix("dB")
        .or_else(|| t.strip_suffix("db"))
        .unwrap_or(t)
        .trim();
    num.parse::<f32>()
        .ok()
        .filter(|g| g.is_finite() && g.abs() <= 60.0)
}

/// Gain to apply for `mode` given the media's tags (track gain falls back
/// to album gain and vice versa, as foobar2000 and VLC do).
pub fn replaygain_db(mode: ReplayGainMode, tags: &[(String, String)]) -> f32 {
    let get = |k: &str| {
        tags.iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(k))
            .and_then(|(_, v)| parse_replaygain(v))
    };
    let (track, album) = (get("REPLAYGAIN_TRACK_GAIN"), get("REPLAYGAIN_ALBUM_GAIN"));
    match mode {
        ReplayGainMode::Off => 0.0,
        ReplayGainMode::Track => track.or(album).unwrap_or(0.0),
        ReplayGainMode::Album => album.or(track).unwrap_or(0.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaygain_tags() {
        assert_eq!(parse_replaygain("-6.48 dB"), Some(-6.48));
        assert_eq!(parse_replaygain("+2.5dB"), Some(2.5));
        assert_eq!(parse_replaygain("loud"), None);
        let tags = vec![("replaygain_album_gain".to_owned(), "-3 dB".to_owned())];
        assert_eq!(replaygain_db(ReplayGainMode::Track, &tags), -3.0);
        assert_eq!(replaygain_db(ReplayGainMode::Off, &tags), 0.0);
    }

    #[test]
    fn defaults_follow_settings() {
        let c = EngineConfig::default();
        assert!(c.hwaccel);
        assert_eq!(c.max_queue_bytes, 64 << 20);
    }
}
