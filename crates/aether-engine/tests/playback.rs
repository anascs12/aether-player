//! End-to-end engine tests on the synthetic fixtures (`scripts/gen-fixtures.sh`).
//! The UI is simulated by polling events and calling `Presenter::update`
//! like a repaint loop. Audio goes to the real default device when one
//! exists (muted), otherwise the engine's null sink paces playback.

use aether_core::media::MediaSource;
use aether_core::player::{Command, Event, SeekMode, TrackId, TrackKind};
use aether_core::state::PlaybackState;
use aether_core::time::MediaTime;
use aether_engine::{Engine, EngineConfig};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn fixture(name: &str) -> Option<PathBuf> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/generated")
        .join(name);
    if p.exists() {
        Some(p)
    } else {
        eprintln!("skipping: fixture {name} missing (run scripts/gen-fixtures.sh)");
        None
    }
}

struct Harness {
    engine: Engine,
    log: Vec<Event>,
    frames_seen: Vec<(u64, MediaTime)>,
}

impl Harness {
    fn new(hwaccel: bool) -> Self {
        let cfg = EngineConfig {
            volume: 0.0,
            muted: true,
            hwaccel,
            ..EngineConfig::default()
        };
        let engine = Engine::new(cfg, Arc::new(|| {})).expect("engine");
        Self {
            engine,
            log: Vec::new(),
            frames_seen: Vec::new(),
        }
    }

    fn open(&self, path: &PathBuf, autoplay: bool) {
        self.engine.send(Command::Open {
            source: MediaSource::file(path),
            start_at: None,
            autoplay,
        });
    }

    /// Pumps events and repaints until `pred` matches an event.
    fn wait_for(&mut self, timeout: Duration, pred: impl Fn(&Event) -> bool) -> Option<Event> {
        let end = Instant::now() + timeout;
        while Instant::now() < end {
            while let Some(ev) = self.engine.poll_event() {
                self.log.push(ev.clone());
                if pred(&ev) {
                    return Some(ev);
                }
            }
            let u = self.engine.presenter().update(Instant::now());
            if let Some(f) = u.frame
                && self.frames_seen.last().is_none_or(|(id, _)| *id != f.id)
            {
                self.frames_seen.push((f.id, f.pts));
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        None
    }

    fn wait_state(&mut self, s: PlaybackState, timeout: Duration) -> bool {
        self.wait_for(timeout, |e| *e == Event::StateChanged(s))
            .is_some()
    }

    fn pump(&mut self, d: Duration) {
        let _ = self.wait_for(d, |_| false);
    }

    fn opened(&mut self) -> Box<aether_core::player::MediaInfo> {
        match self.wait_for(Duration::from_secs(10), |e| {
            matches!(e, Event::MediaOpened(_))
        }) {
            Some(Event::MediaOpened(info)) => info,
            _ => panic!("media not opened: {:?}", self.log),
        }
    }

    fn seek_and_wait(&mut self, ms: i64, mode: SeekMode) {
        self.engine.send(Command::Seek {
            target: MediaTime::from_millis(ms),
            mode,
        });
        let t = MediaTime::from_millis(ms);
        assert!(
            self.wait_for(
                Duration::from_secs(5),
                |e| matches!(e, Event::SeekCompleted(x) if *x == t)
            )
            .is_some(),
            "seek to {ms} ms did not complete"
        );
        self.pump(Duration::from_millis(100));
    }
}

#[test]
fn plays_video_and_audio_to_the_end() {
    let Some(p) = fixture("h264_aac.mp4") else {
        return;
    };
    let mut h = Harness::new(false);
    h.engine.send(Command::SetSpeed(4.0));
    h.open(&p, true);
    let info = h.opened();
    assert_eq!(info.tracks_of(TrackKind::Video).count(), 1);
    assert_eq!(info.tracks_of(TrackKind::Audio).count(), 1);
    let dur = info.duration.unwrap().as_secs_f64();
    assert!((dur - 10.0).abs() < 0.1, "duration {dur}");
    assert!(info.seekable);
    assert!(h.wait_state(PlaybackState::Playing, Duration::from_secs(5)));
    let started = Instant::now();
    assert!(
        h.wait_for(Duration::from_secs(20), |e| *e == Event::EndOfMedia)
            .is_some(),
        "no EOF: {:?}",
        h.log.last()
    );
    let took = started.elapsed().as_secs_f64();
    assert!(
        h.log.contains(&Event::StateChanged(PlaybackState::Ended))
            || h.wait_state(PlaybackState::Ended, Duration::from_secs(1))
    );
    // 10 s at 4× ≈ 2.5 s (+ preroll); far longer means timing is broken.
    assert!((1.8..6.0).contains(&took), "playback took {took:.2}s");
    let positions: Vec<f64> = h
        .log
        .iter()
        .filter_map(|e| {
            if let Event::Position { position, .. } = e {
                Some(position.as_secs_f64())
            } else {
                None
            }
        })
        .collect();
    assert!(positions.len() > 10);
    assert!(
        positions.windows(2).all(|w| w[1] + 0.05 >= w[0]),
        "position went backwards: {positions:?}"
    );
    assert!(
        *positions.last().unwrap() > 9.5,
        "ended at {:?}",
        positions.last()
    );
    // 300 frames at 4× on a 2 ms repaint loop: most are shown, some dropped.
    assert!(
        h.frames_seen.len() > 60,
        "only {} frames presented",
        h.frames_seen.len()
    );
    let backwards: Vec<_> = h
        .frames_seen
        .windows(2)
        .filter(|w| w[1].1 <= w[0].1)
        .map(|w| (w[0], w[1]))
        .collect();
    assert!(
        backwards.is_empty(),
        "frames out of order (id, pts): {backwards:?}"
    );
}

#[test]
fn exact_seek_and_frame_step_while_paused() {
    let Some(p) = fixture("h264_aac.mp4") else {
        return;
    };
    let mut h = Harness::new(false);
    h.open(&p, false);
    assert!(
        h.wait_state(PlaybackState::Paused, Duration::from_secs(10)),
        "{:?}",
        h.log
    );
    h.seek_and_wait(5_000, SeekMode::Exact);
    let f = h
        .engine
        .presenter()
        .current_frame()
        .expect("frame after seek");
    let pts = f.pts.as_secs_f64();
    assert!((5.0..5.034).contains(&pts), "exact seek landed at {pts}");
    // Step two frames forward (30 fps).
    h.engine.send(Command::StepFrame);
    h.pump(Duration::from_millis(150));
    h.engine.send(Command::StepFrame);
    h.pump(Duration::from_millis(150));
    let f2 = h.engine.presenter().current_frame().unwrap();
    let d = f2.pts.as_secs_f64() - pts;
    assert!((d - 2.0 / 30.0).abs() < 0.005, "stepped {d}s");
    // Still paused, and the clock follows the stepped frame.
    let u = h.engine.presenter().update(Instant::now());
    assert!(!u.running);
    assert_eq!(u.position, Some(f2.pts));
    // Keyframe seek lands on or before the target.
    h.seek_and_wait(2_500, SeekMode::Keyframe);
    let k = h
        .engine
        .presenter()
        .current_frame()
        .unwrap()
        .pts
        .as_secs_f64();
    assert!(k <= 2.5 + 0.034, "keyframe seek at {k}");
}

#[test]
fn sidecar_and_embedded_subtitles_render() {
    let Some(p) = fixture("h264_aac.mp4") else {
        return;
    };
    if fixture("h264_aac.srt").is_none() {
        return;
    }
    let mut h = Harness::new(false);
    h.open(&p, false);
    let info = h.opened();
    let ext: Vec<_> = info.tracks_of(TrackKind::Subtitle).collect();
    assert_eq!(ext.len(), 1, "sidecar subtitle auto-loaded");
    assert_eq!(ext[0].id, TrackId::External(0));
    let sel = match h.wait_for(Duration::from_secs(2), |e| {
        matches!(e, Event::TracksSelected { .. })
    }) {
        Some(Event::TracksSelected { subtitle, .. }) => subtitle,
        other => panic!("no selection event: {other:?}"),
    };
    assert_eq!(
        sel,
        Some(TrackId::External(0)),
        "external subtitles enabled by default"
    );
    assert!(h.wait_state(PlaybackState::Paused, Duration::from_secs(5)));
    h.seek_and_wait(1_000, SeekMode::Exact);
    let o = h
        .engine
        .presenter()
        .subtitles((1280, 720))
        .expect("subtitle at 1 s");
    if aether_ffmpeg::libass_available() {
        assert!(o.width > 50 && o.height > 10, "{}x{}", o.width, o.height);
        assert!(o.y > 360, "bottom-aligned, y = {}", o.y);
        assert_eq!(o.rgba.len(), (o.width * o.height * 4) as usize);
        assert!(
            o.rgba.chunks(4).any(|px| px[3] > 200),
            "has opaque glyph pixels"
        );
    } else {
        assert_eq!(o.text, vec!["Hello from Aether subtitles".to_owned()]);
    }
    // Subtitle delay shifts the timeline: at 1 s with +2 s delay nothing shows.
    h.engine
        .send(Command::SetSubtitleDelay(MediaTime::from_millis(2_000)));
    h.pump(Duration::from_millis(60));
    assert!(h.engine.presenter().subtitles((1280, 720)).is_none());
    h.engine.send(Command::SetSubtitleDelay(MediaTime::ZERO));
    h.engine.send(Command::SelectSubtitle(None));
    h.pump(Duration::from_millis(60));
    assert!(h.engine.presenter().subtitles((1280, 720)).is_none());

    // Embedded tracks: select the SRT stream of with_subs.mkv.
    let Some(p2) = fixture("with_subs.mkv") else {
        return;
    };
    h.open(&p2, false);
    let info = h.opened();
    let subs: Vec<_> = info.tracks_of(TrackKind::Subtitle).map(|t| t.id).collect();
    assert_eq!(subs.len(), 2, "{subs:?}");
    assert!(h.wait_state(PlaybackState::Paused, Duration::from_secs(5)));
    h.engine.send(Command::SelectSubtitle(Some(subs[0])));
    h.seek_and_wait(3_500, SeekMode::Exact);
    let o = h
        .engine
        .presenter()
        .subtitles((1280, 720))
        .expect("embedded subtitle at 3.5 s");
    if aether_ffmpeg::libass_available() {
        assert!(o.height > 40, "two rows of text: {}", o.height);
    } else {
        assert_eq!(o.text, vec!["Second line\nwith two rows".to_owned()]);
    }
    // ASS track: both the bottom "Default" and the top-aligned "Top" line.
    h.engine.send(Command::SelectSubtitle(Some(subs[1])));
    h.seek_and_wait(2_000, SeekMode::Exact);
    let o = h
        .engine
        .presenter()
        .subtitles((1280, 720))
        .expect("ASS subtitle at 2 s");
    if aether_ffmpeg::libass_available() {
        assert!(o.y < 100, "top-aligned line included, y = {}", o.y);
        assert!(o.y + o.height as i32 > 600, "bottom line included");
    }
}

#[test]
fn audio_only_plays_to_the_end() {
    let Some(p) = fixture("tone.flac") else {
        return;
    };
    let mut h = Harness::new(false);
    h.engine.send(Command::SetSpeed(4.0));
    h.open(&p, true);
    let info = h.opened();
    assert!(info.is_audio_only());
    let t0 = Instant::now();
    assert!(
        h.wait_for(Duration::from_secs(10), |e| *e == Event::EndOfMedia)
            .is_some()
    );
    let took = t0.elapsed().as_secs_f64();
    assert!((0.8..4.0).contains(&took), "5 s at 4× took {took:.2}s");
}

#[test]
fn switches_audio_tracks_and_ab_loops() {
    let Some(p) = fixture("multi_audio.mkv") else {
        return;
    };
    let mut h = Harness::new(false);
    h.open(&p, true);
    let info = h.opened();
    let audio: Vec<_> = info.tracks_of(TrackKind::Audio).map(|t| t.id).collect();
    assert_eq!(audio.len(), 2);
    assert!(h.wait_state(PlaybackState::Playing, Duration::from_secs(5)));
    h.engine.send(Command::SelectAudio(Some(audio[1])));
    let sel = h.wait_for(Duration::from_secs(5), |e| {
        matches!(e, Event::TracksSelected { .. })
    });
    assert_eq!(
        sel,
        Some(Event::TracksSelected {
            audio: Some(audio[1]),
            subtitle: None
        })
    );
    // A-B loop between 1 s and 1.5 s: position must stay inside for 2 s.
    h.engine.send(Command::SetAbLoop(Some((
        MediaTime::from_millis(1_000),
        MediaTime::from_millis(1_500),
    ))));
    h.engine.send(Command::Seek {
        target: MediaTime::from_millis(1_000),
        mode: SeekMode::Exact,
    });
    h.pump(Duration::from_millis(2_000));
    let late: Vec<f64> = h
        .log
        .iter()
        .rev()
        .take(15)
        .filter_map(|e| {
            if let Event::Position { position, .. } = e {
                Some(position.as_secs_f64())
            } else {
                None
            }
        })
        .collect();
    assert!(!late.is_empty());
    assert!(
        late.iter().all(|p| (0.99..1.6).contains(p)),
        "outside A-B range: {late:?}"
    );
    assert!(!h.log.contains(&Event::EndOfMedia));
}

#[test]
fn reports_errors_for_bad_input() {
    let Some(p) = fixture("garbage.mp4") else {
        return;
    };
    let mut h = Harness::new(false);
    h.open(&p, true);
    assert!(
        h.wait_for(Duration::from_secs(5), |e| matches!(e, Event::Error(_)))
            .is_some()
    );
    assert!(
        h.log.contains(&Event::StateChanged(PlaybackState::Error))
            || h.wait_state(PlaybackState::Error, Duration::from_secs(1))
    );
    // The engine stays usable afterwards.
    let Some(ok) = fixture("tone.wav") else {
        return;
    };
    h.open(&ok, false);
    assert!(h.wait_state(PlaybackState::Paused, Duration::from_secs(5)));
}

#[test]
fn hardware_decoding_falls_back_cleanly() {
    let Some(p) = fixture("h264_aac.mp4") else {
        return;
    };
    let mut h = Harness::new(true);
    h.open(&p, true);
    let hw = h.wait_for(Duration::from_secs(10), |e| {
        matches!(e, Event::HardwareDecoding(_))
    });
    eprintln!("hardware decoding: {hw:?}");
    assert!(hw.is_some(), "decoder reported");
    h.pump(Duration::from_millis(500));
    assert!(
        h.frames_seen.len() > 5,
        "frames decoded with hwaccel enabled: {}",
        h.frames_seen.len()
    );
    h.engine.send(Command::Stop);
    assert!(h.wait_state(PlaybackState::Stopped, Duration::from_secs(5)));
    assert!(h.engine.presenter().current_frame().is_none());
}

#[test]
fn default_embedded_subtitle_renders_without_reselecting() {
    let Some(p) = fixture("with_subs.mkv") else {
        return;
    };
    let mut h = Harness::new(false);
    h.open(&p, false);
    let _ = h.opened();
    let sel = match h.wait_for(Duration::from_secs(2), |e| {
        matches!(e, Event::TracksSelected { .. })
    }) {
        Some(Event::TracksSelected { subtitle, .. }) => subtitle,
        other => panic!("no selection event: {other:?}"),
    };
    assert!(sel.is_some(), "an embedded subtitle is enabled by default");
    assert!(h.wait_state(PlaybackState::Paused, Duration::from_secs(5)));
    h.seek_and_wait(1_200, SeekMode::Exact);
    assert!(
        h.engine.presenter().subtitles((1280, 720)).is_some(),
        "subtitle at 1.2 s"
    );
}

#[test]
fn default_subtitle_survives_playing_then_seeking() {
    let Some(p) = fixture("with_subs.mkv") else {
        return;
    };
    let mut h = Harness::new(false);
    h.open(&p, true);
    let _ = h.opened();
    assert!(h.wait_state(PlaybackState::Playing, Duration::from_secs(5)));
    h.pump(Duration::from_millis(1500));
    h.engine.send(Command::Pause);
    assert!(h.wait_state(PlaybackState::Paused, Duration::from_secs(5)));
    h.seek_and_wait(1_200, SeekMode::Exact);
    assert!(
        h.engine.presenter().subtitles((810, 456)).is_some(),
        "subtitle at 1.2 s after playing"
    );
}

#[test]
fn subtitles_show_while_presenting_frames() {
    // Mirrors the UI: present frames and query subtitles every ~16 ms.
    let Some(p) = fixture("with_subs.mkv") else {
        return;
    };
    let mut h = Harness::new(true);
    h.open(&p, true);
    let _ = h.opened();
    let start = std::time::Instant::now();
    let mut seen = false;
    while start.elapsed() < Duration::from_millis(2500) {
        h.pump(Duration::from_millis(16));
        let _ = h.engine.presenter().update(std::time::Instant::now());
        if h.engine.presenter().subtitles((810, 456)).is_some() {
            seen = true;
            break;
        }
    }
    let positions: Vec<f64> = h
        .log
        .iter()
        .filter_map(|e| match e {
            Event::Position { position, .. } => Some(position.as_secs_f64()),
            _ => None,
        })
        .collect();
    assert!(
        seen,
        "a subtitle appears during the first 2.5 s of playback; positions: {positions:?}"
    );
}

/// Plays `interlaced.ts` (MPEG-2, top field first) and returns how many
/// presented pictures are still flagged as interlaced, out of how many.
fn interlaced_frames(mode: aether_core::player::Deinterlace) -> Option<(usize, usize)> {
    let p = fixture("interlaced.ts")?;
    let cfg = EngineConfig {
        volume: 0.0,
        muted: true,
        hwaccel: false,
        deinterlace: mode,
        ..EngineConfig::default()
    };
    let engine = Engine::new(cfg, Arc::new(|| {})).expect("engine");
    engine.send(Command::SetSpeed(4.0));
    engine.send(Command::Open {
        source: MediaSource::file(&p),
        start_at: None,
        autoplay: true,
    });
    let (mut total, mut interlaced, mut last_id) = (0, 0, None);
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        let mut done = false;
        while let Some(ev) = engine.poll_event() {
            done |= ev == Event::EndOfMedia;
            assert!(!matches!(ev, Event::Error(_)), "engine error: {ev:?}");
        }
        if let Some(f) = engine.presenter().update(Instant::now()).frame
            && last_id != Some(f.id)
        {
            last_id = Some(f.id);
            total += 1;
            interlaced += usize::from(f.frame.video_info().interlaced);
        }
        if done {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    Some((interlaced, total))
}

#[test]
fn deinterlaces_flagged_frames() {
    use aether_core::player::Deinterlace;
    let Some((left, total)) = interlaced_frames(Deinterlace::Off) else {
        return;
    };
    // Control: without the filter the decoder's interlaced flag survives,
    // so the check below is meaningful.
    assert!(total > 5, "only {total} frames presented");
    assert_eq!(left, total, "fixture frames should be flagged interlaced");
    let (left, total) = interlaced_frames(Deinterlace::Auto).unwrap();
    assert!(total > 5, "only {total} frames presented with bwdif");
    assert_eq!(left, 0, "{left} of {total} frames still interlaced");
}
