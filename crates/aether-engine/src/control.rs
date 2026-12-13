//! The control thread: owns the playback state machine and the current
//! session, executes commands, and runs a 20 ms housekeeping tick
//! (preroll/buffering, end-of-media, A-B repeat, position and stats events).

use crate::config::EngineConfig;
use crate::presenter::Presenter;
use crate::queue::lock;
use crate::session::{
    EventSink, ExtAudio, Opened, PendingInput, Shared, make_shared, pick_subtitle, probe,
    track_from,
};
use crate::subs::load_external;
use aether_audio::AudioOutput;
use aether_core::media::MediaSource;
use aether_core::player::{Command, Event, MediaInfo, PlaybackStats, SeekMode, TrackId, TrackKind};
use aether_core::state::{PlaybackState, StateInput};
use aether_core::time::MediaTime;
use aether_ffmpeg::{Input, Interrupt, MediaKind, OpenOptions};
use crossbeam_channel::{Receiver, bounded};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub(crate) enum Msg {
    Cmd(Command),
    Config(Box<EngineConfig>),
}

const TICK: Duration = Duration::from_millis(20);
const POSITION_EVERY: Duration = Duration::from_millis(100);
const LOCAL_PREROLL_TIMEOUT: Duration = Duration::from_secs(3);
const MIN_AUDIO_PREROLL: Duration = Duration::from_millis(120);

struct Opening {
    interrupt: Interrupt,
    rx: Receiver<Result<Opened, String>>,
    source: MediaSource,
    start_at: Option<MediaTime>,
    autoplay: bool,
}

struct Preroll {
    since: Instant,
    /// Re-buffering a network stream (reported to the UI).
    buffering: bool,
    last_report: Instant,
}

struct Session {
    sh: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
    info: MediaInfo,
    preroll: Option<Preroll>,
    last_pos: Instant,
    last_stats: Instant,
    last_decoded: u64,
    ab: Option<(MediaTime, MediaTime)>,
    stepped: bool,
    report_seek: Option<MediaTime>,
    next_external: usize,
    audio_sel: Option<TrackId>,
    sub_sel: Option<TrackId>,
    last_device_retry: Option<Instant>,
}

pub(crate) struct Control {
    rx: Receiver<Msg>,
    sink: EventSink,
    presenter: Arc<Presenter>,
    cfg: EngineConfig,
    audio: Option<Arc<AudioOutput>>,
    state: PlaybackState,
    opening: Option<Opening>,
    session: Option<Session>,
    speed: f64,
}

fn spawn(name: &str, f: impl FnOnce() + Send + 'static) -> Option<JoinHandle<()>> {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(f)
        .map_err(|e| tracing::error!("cannot start thread {name}: {e}"))
        .ok()
}

impl Control {
    pub(crate) fn new(
        rx: Receiver<Msg>,
        sink: EventSink,
        presenter: Arc<Presenter>,
        cfg: EngineConfig,
    ) -> Self {
        Self {
            rx,
            sink,
            presenter,
            cfg,
            audio: None,
            state: PlaybackState::Idle,
            opening: None,
            session: None,
            speed: 1.0,
        }
    }

    pub(crate) fn run(mut self) {
        loop {
            let rx = self.rx.clone();
            let open_rx = self
                .opening
                .as_ref()
                .map_or_else(crossbeam_channel::never, |o| o.rx.clone());
            let timeout = if self.session.is_some() || self.opening.is_some() {
                TICK
            } else {
                Duration::from_millis(250)
            };
            crossbeam_channel::select! {
                recv(rx) -> m => match m {
                    Ok(Msg::Cmd(Command::Shutdown)) | Err(_) => break,
                    Ok(Msg::Cmd(c)) => self.command(c),
                    Ok(Msg::Config(c)) => self.configure(*c),
                },
                recv(open_rx) -> r => {
                    let r = r.unwrap_or_else(|_| Err("Opening failed unexpectedly.".into()));
                    self.opened(r);
                },
                default(timeout) => {},
            }
            self.tick();
        }
        self.cancel_opening();
        self.close_session();
    }

    fn emit(&self, ev: Event) {
        self.sink.emit(ev);
    }

    fn set_state(&mut self, input: StateInput) {
        match self.state.apply(input) {
            Ok(true) => self.emit(Event::StateChanged(self.state)),
            Ok(false) => {}
            Err(e) => tracing::debug!("{e}"),
        }
    }

    fn command(&mut self, c: Command) {
        tracing::debug!("command {c:?}");
        match c {
            Command::Open {
                source,
                start_at,
                autoplay,
            } => self.open(source, start_at, autoplay),
            Command::Play => self.play(),
            Command::Pause => self.pause(),
            Command::TogglePause => {
                if self.state == PlaybackState::Playing {
                    self.pause()
                } else {
                    self.play()
                }
            }
            Command::Stop => self.stop(),
            Command::Seek { target, mode } => self.seek_cmd(target, mode),
            Command::SeekRelative { delta, mode } => {
                if let Some(p) = self.position() {
                    self.seek_cmd(p + delta, mode);
                }
            }
            Command::StepFrame => self.step(),
            Command::SetVolume(v) => {
                self.cfg.volume = if v.is_finite() {
                    v.clamp(0.0, 1.5)
                } else {
                    1.0
                };
                if let Some(o) = &self.audio {
                    o.set_volume(self.cfg.volume);
                }
            }
            Command::SetMuted(m) => {
                self.cfg.muted = m;
                if let Some(o) = &self.audio {
                    o.set_muted(m);
                }
            }
            Command::SetSpeed(s) => self.set_speed(s),
            Command::SelectAudio(id) => self.select_audio(id, true),
            Command::SelectSubtitle(id) => self.select_subtitle(id, true),
            Command::AddSubtitleFile(p) => self.add_subtitle(&p),
            Command::AddAudioFile(p) => self.add_audio(&p),
            Command::SetAudioDelay(d) => {
                if let Some(s) = &self.session {
                    let d = d.clamp_to(
                        MediaTime::from_millis(-30_000),
                        MediaTime::from_millis(30_000),
                    );
                    lock(&s.sh.clock).audio_delay = d;
                }
            }
            Command::SetSubtitleDelay(d) => {
                if let Some(s) = &self.session {
                    let d = d.clamp_to(
                        MediaTime::from_millis(-600_000),
                        MediaTime::from_millis(600_000),
                    );
                    s.sh.sub_delay_us.store(d.as_micros(), Ordering::Relaxed);
                }
            }
            Command::SetAudioDsp(d) => {
                self.cfg.dsp = d;
                self.apply_dsp();
            }
            Command::SetAudioDevice(name) => {
                self.cfg.audio_device = name;
                self.reopen_device();
            }
            Command::SetDeinterlace(d) => {
                self.cfg.deinterlace = d;
                if let Some(s) = &self.session {
                    *lock(&s.sh.deinterlace) = d;
                    s.sh.deint_gen.fetch_add(1, Ordering::AcqRel);
                }
            }
            Command::SetAbLoop(ab) => {
                if let Some(s) = self.session.as_mut() {
                    s.ab = ab.filter(|(a, b)| b > a);
                }
            }
            Command::SetPitchCorrection(p) => {
                self.cfg.pitch_correction = p;
                if let Some(s) = &self.session {
                    s.sh.pitch_correction.store(p, Ordering::Relaxed);
                }
            }
            Command::Shutdown => {}
        }
    }

    fn configure(&mut self, cfg: EngineConfig) {
        let old = std::mem::replace(&mut self.cfg, cfg);
        if let Some(o) = &self.audio {
            o.set_volume(self.cfg.volume);
            o.set_muted(self.cfg.muted);
        }
        if old.dsp != self.cfg.dsp || old.replaygain != self.cfg.replaygain {
            self.apply_dsp();
        }
        if let Some(s) = &self.session {
            if old.subtitles != self.cfg.subtitles {
                lock(&s.sh.subs).set_style(&self.cfg.subtitles);
            }
            if old.deinterlace != self.cfg.deinterlace {
                *lock(&s.sh.deinterlace) = self.cfg.deinterlace;
                s.sh.deint_gen.fetch_add(1, Ordering::AcqRel);
            }
            s.sh.pitch_correction
                .store(self.cfg.pitch_correction, Ordering::Relaxed);
        }
        if old.audio_device != self.cfg.audio_device {
            self.reopen_device();
        }
    }

    fn apply_dsp(&self) {
        if let Some(s) = &self.session {
            let mut d = self.cfg.dsp.clone();
            d.replaygain_db = crate::config::replaygain_db(self.cfg.replaygain, &s.info.metadata);
            *lock(&s.sh.dsp) = d;
            s.sh.dsp_gen.fetch_add(1, Ordering::AcqRel);
        }
    }

    fn set_speed(&mut self, s: f64) {
        let s = if s.is_finite() {
            s.clamp(0.25, 4.0)
        } else {
            1.0
        };
        self.speed = s;
        if let Some(se) = &self.session {
            se.sh.speed_bits.store(s.to_bits(), Ordering::Relaxed);
            lock(&se.sh.clock).set_speed(s, Instant::now());
        }
    }

    // ---- opening ---------------------------------------------------------

    fn cancel_opening(&mut self) {
        if let Some(o) = self.opening.take() {
            o.interrupt.trigger();
        }
    }

    fn open(&mut self, source: MediaSource, start_at: Option<MediaTime>, autoplay: bool) {
        self.cancel_opening();
        self.close_session();
        self.set_state(StateInput::Open);
        let interrupt = Interrupt::new();
        let (tx, rx) = bounded(1);
        let (cfg, src, it, sink) = (
            self.cfg.clone(),
            source.clone(),
            interrupt.clone(),
            self.sink.clone(),
        );
        let open_audio = self.audio.is_none().then(|| self.cfg.audio_device.clone());
        let started = spawn("aether-open", move || {
            let r = probe(&src, &cfg, it, open_audio);
            let _ = tx.send(r);
            sink.wake();
        });
        if started.is_none() {
            self.set_state(StateInput::Fail);
            self.emit(Event::Error("Could not start the media opener.".into()));
            return;
        }
        self.opening = Some(Opening {
            interrupt,
            rx,
            source,
            start_at,
            autoplay,
        });
    }

    fn opened(&mut self, r: Result<Opened, String>) {
        let Some(op) = self.opening.take() else {
            return;
        };
        let mut o = match r {
            Ok(o) => o,
            Err(msg) => {
                tracing::warn!("{msg}");
                self.set_state(StateInput::Fail);
                self.emit(Event::Error(msg));
                return;
            }
        };
        if let Some(res) = o.audio_out.take() {
            match res {
                Ok(out) => self.audio = Some(Arc::new(out)),
                Err(e) => self.emit(Event::Warning(format!("No audio output: {e}"))),
            }
        }
        let out = if o.audio_stream.is_some() {
            self.audio.clone()
        } else {
            None
        };
        if let Some(out) = &out {
            out.flush();
            out.set_paused(true);
            out.set_expect_data(false);
            out.set_volume(self.cfg.volume);
            out.set_muted(self.cfg.muted);
        }
        let sh = make_shared(
            &mut o,
            &self.cfg,
            out,
            op.source.is_network(),
            self.speed,
            self.sink.clone(),
        );
        // Auto-loaded sidecar subtitles use External(0..n); later additions follow.
        let next_external = lock(&sh.subs).externals.len();
        let sub = pick_subtitle(
            &o.info.tracks,
            &self.cfg.subtitles.preferred_languages,
            self.cfg.subtitles.enabled_by_default,
        );
        // Known before the demuxer starts, so it never discards the packets
        // of the track that is about to be shown.
        *lock(&sh.sub_sel) = sub;
        let mut threads = Vec::new();
        let input = o.input;
        let shc = Arc::clone(&sh);
        threads.extend(spawn("aether-demux", move || crate::demux::run(shc, input)));
        if let Some(v) = sh.video_stream {
            let shc = Arc::clone(&sh);
            threads.extend(spawn("aether-video", move || crate::video::run(shc, v)));
        }
        let shc = Arc::clone(&sh);
        threads.extend(spawn("aether-audio", move || crate::audio::run(shc)));

        let audio_sel = *lock(&sh.audio_sel);
        let info = o.info;
        self.presenter.set_session(Some(Arc::clone(&sh)));
        let now = Instant::now();
        self.session = Some(Session {
            sh,
            threads,
            info: info.clone(),
            preroll: Some(Preroll {
                since: now,
                buffering: false,
                last_report: now,
            }),
            last_pos: now,
            last_stats: now,
            last_decoded: 0,
            ab: None,
            stepped: false,
            report_seek: None,
            next_external,
            audio_sel,
            sub_sel: None,
            last_device_retry: None,
        });
        self.emit(Event::MediaOpened(Box::new(info.clone())));
        self.select_subtitle(sub, false);
        self.emit(Event::TracksSelected {
            audio: audio_sel,
            subtitle: sub,
        });
        self.set_state(StateInput::Opened {
            autoplay: op.autoplay,
        });
        if let Some(t) = op
            .start_at
            .filter(|t| *t > MediaTime::ZERO && info.seekable)
        {
            self.seek(t, SeekMode::Exact);
        }
    }

    fn close_session(&mut self) {
        let Some(s) = self.session.take() else { return };
        self.presenter.set_session(None);
        s.sh.abort.store(true, Ordering::Release);
        s.sh.interrupt.trigger();
        s.sh.video_q.wake();
        s.sh.audio_q.wake();
        s.sh.frames.wake();
        for t in s.threads {
            if t.join().is_err() {
                tracing::error!("a playback thread panicked");
            }
        }
        if let Some(o) = s.sh.output() {
            o.set_paused(true);
            o.set_expect_data(false);
            let _g = lock(&s.sh.audio_gate);
            o.flush();
        }
    }

    // ---- transport ---------------------------------------------------------

    fn start_running(&self) {
        let Some(s) = &self.session else { return };
        let now = Instant::now();
        if let Some(o) = s.sh.output() {
            o.set_paused(false);
            o.set_expect_data(true);
        }
        lock(&s.sh.clock).resume(now);
    }

    fn stop_running(&self) {
        let Some(s) = &self.session else { return };
        let out = s.sh.output();
        lock(&s.sh.clock).pause(out.as_deref(), Instant::now());
        if let Some(o) = out {
            o.set_paused(true);
            o.set_expect_data(false);
        }
    }

    fn position(&self) -> Option<MediaTime> {
        let s = self.session.as_ref()?;
        let out = s.sh.output();
        let p = lock(&s.sh.clock).get(out.as_deref(), Instant::now());
        Some(match s.info.duration {
            Some(d) => p.clamp_to(MediaTime::ZERO, d),
            None => p.max(MediaTime::ZERO),
        })
    }

    fn play(&mut self) {
        match self.state {
            PlaybackState::Opening => {
                if let Some(o) = self.opening.as_mut() {
                    o.autoplay = true;
                }
            }
            PlaybackState::Ended => {
                self.seek(MediaTime::ZERO, SeekMode::Exact);
                self.set_state(StateInput::Play);
            }
            PlaybackState::Paused => {
                if self.session.as_ref().is_some_and(|s| s.stepped)
                    && let Some(p) = self.position()
                {
                    // Audio buffered before stepping is stale: resync exactly.
                    self.seek(p, SeekMode::Exact);
                }
                self.set_state(StateInput::Play);
                if self.session.as_ref().is_some_and(|s| s.preroll.is_none()) {
                    self.start_running();
                }
            }
            _ => {}
        }
    }

    fn pause(&mut self) {
        match self.state {
            PlaybackState::Opening => {
                if let Some(o) = self.opening.as_mut() {
                    o.autoplay = false;
                }
            }
            PlaybackState::Playing => {
                self.stop_running();
                self.set_state(StateInput::Pause);
            }
            _ => {}
        }
    }

    fn stop(&mut self) {
        self.cancel_opening();
        self.close_session();
        self.set_state(StateInput::Stop);
    }

    fn seek_cmd(&mut self, target: MediaTime, mode: SeekMode) {
        let Some(s) = &self.session else { return };
        if !s.info.seekable {
            self.emit(Event::Warning("This media is not seekable.".into()));
            return;
        }
        self.seek(target, mode);
    }

    /// Flushes the pipeline and restarts it at `target`.
    fn seek(&mut self, target: MediaTime, mode: SeekMode) {
        let Some(s) = self.session.as_mut() else {
            return;
        };
        let sh = &s.sh;
        let target = match s.info.duration {
            Some(d) => target.clamp_to(MediaTime::ZERO, d),
            None => target.max(MediaTime::ZERO),
        };
        let serial = sh.serial.fetch_add(1, Ordering::AcqRel) + 1;
        *lock(&sh.exact) = (serial, (mode == SeekMode::Exact).then_some(target));
        sh.video_q.clear();
        sh.audio_q.clear();
        sh.frames.flush();
        let out = sh.output();
        if let Some(o) = &out {
            let _g = lock(&sh.audio_gate);
            o.flush();
            o.set_paused(true);
            o.set_expect_data(false);
        }
        sh.demux_eof.store(false, Ordering::Release);
        sh.last_video_end_us
            .store(target.as_micros(), Ordering::Release);
        sh.last_audio_end_us
            .store(target.as_micros(), Ordering::Release);
        *lock(&sh.seek) = Some(crate::session::SeekReq { target, serial });
        {
            let now = Instant::now();
            let mut c = lock(&sh.clock);
            c.pause(None, now);
            c.set(target, now);
        }
        let now = Instant::now();
        s.preroll = Some(Preroll {
            since: now,
            buffering: false,
            last_report: now,
        });
        s.stepped = false;
        s.report_seek = Some(target);
        self.emit(Event::Position {
            position: target,
            buffered: None,
        });
        if self.state == PlaybackState::Ended {
            self.set_state(StateInput::Seeked);
        }
    }

    fn step(&mut self) {
        if self
            .session
            .as_ref()
            .is_none_or(|s| s.sh.video_stream.is_none())
        {
            return;
        }
        if self.state == PlaybackState::Playing {
            self.pause();
        }
        if self.state != PlaybackState::Paused {
            return;
        }
        if let Some(pts) = self.presenter.step()
            && let Some(s) = self.session.as_mut()
        {
            lock(&s.sh.clock).set(pts, Instant::now());
            s.stepped = true;
            self.emit(Event::Position {
                position: pts,
                buffered: None,
            });
        }
    }

    // ---- tracks --------------------------------------------------------------

    fn has_track(&self, id: TrackId, kind: TrackKind) -> bool {
        self.session
            .as_ref()
            .is_some_and(|s| s.info.tracks.iter().any(|t| t.id == id && t.kind == kind))
    }

    fn emit_selection(&self) {
        if let Some(s) = &self.session {
            self.emit(Event::TracksSelected {
                audio: s.audio_sel,
                subtitle: s.sub_sel,
            });
        }
    }

    fn select_audio(&mut self, id: Option<TrackId>, announce: bool) {
        if id.is_some_and(|i| !self.has_track(i, TrackKind::Audio)) {
            return;
        }
        if id.is_some() && self.audio.is_none() {
            match AudioOutput::open(
                self.cfg.audio_device.as_deref(),
                self.cfg.volume,
                self.cfg.muted,
            ) {
                Ok(o) => self.audio = Some(Arc::new(o)),
                Err(e) => self.emit(Event::Warning(format!("No audio output: {e}"))),
            }
        }
        let Some(s) = self.session.as_mut() else {
            return;
        };
        if s.audio_sel == id {
            return;
        }
        s.audio_sel = id;
        *lock(&s.sh.audio_sel) = id;
        *lock(&s.sh.audio_out) = if id.is_some() {
            self.audio.clone()
        } else {
            None
        };
        s.sh.audio_dead.store(false, Ordering::Release);
        s.sh.routing_gen.fetch_add(1, Ordering::AcqRel);
        if announce {
            self.emit_selection();
        }
        if let Some(p) = self.position()
            && self.state.is_loaded()
        {
            self.seek(p, SeekMode::Exact);
        }
    }

    fn select_subtitle(&mut self, id: Option<TrackId>, announce: bool) {
        if id.is_some_and(|i| !self.has_track(i, TrackKind::Subtitle)) {
            return;
        }
        let Some(s) = self.session.as_mut() else {
            return;
        };
        s.sub_sel = id;
        *lock(&s.sh.sub_sel) = id;
        if !matches!(id, Some(TrackId::Embedded(_))) {
            lock(&s.sh.subs).select(id, &[], false);
        }
        s.sh.routing_gen.fetch_add(1, Ordering::AcqRel);
        let refresh = matches!(id, Some(TrackId::Embedded(_))) && !s.sh.is_network && announce;
        if announce {
            self.emit_selection();
        }
        // Embedded events before the read position were already skipped:
        // re-read from the current position so the current line appears.
        if refresh
            && self.state.is_loaded()
            && let Some(p) = self.position()
        {
            self.seek(p, SeekMode::Exact);
        }
    }

    fn add_subtitle(&mut self, path: &Path) {
        let Some(s) = self.session.as_mut() else {
            return;
        };
        let id = TrackId::External(s.next_external);
        s.next_external += 1;
        let vs = s.info.video_size.unwrap_or((1280, 720));
        match load_external(path, id, &self.cfg.subtitles.encoding, vs) {
            Ok(e) => {
                s.info.tracks.push(e.info.clone());
                lock(&s.sh.subs).externals.push(e);
                let tracks = s.info.tracks.clone();
                self.emit(Event::TracksChanged(tracks));
                self.select_subtitle(Some(id), true);
            }
            Err(e) => {
                let name = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                );
                self.emit(Event::Warning(format!(
                    "Could not load subtitles “{name}”: {e}"
                )));
            }
        }
    }

    fn add_audio(&mut self, path: &Path) {
        let Some(s) = self.session.as_mut() else {
            return;
        };
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let opened = (|| -> Result<_, String> {
            let mut input =
                Input::open(&format!("file:{}", path.display()), &OpenOptions::default())
                    .map_err(|e| e.to_string())?;
            let stream = input
                .best_stream(MediaKind::Audio, None)
                .ok_or("no audio stream")?;
            let info = input.stream(stream).map_err(|e| e.to_string())?;
            let params = input.codec_params(stream).map_err(|e| e.to_string())?;
            let start_us = input.start_time_us().unwrap_or(0).max(0);
            Ok((input, stream, info, params, start_us))
        })();
        match opened {
            Ok((input, stream, info, params, start_us)) => {
                let id = TrackId::External(s.next_external);
                s.next_external += 1;
                let Some(mut track) = track_from(&info) else {
                    return;
                };
                track.id = id;
                track.title = Some(name);
                let tb = info.time_base;
                lock(&s.sh.ext_audio).push(Arc::new(ExtAudio {
                    id,
                    info,
                    params,
                    start_us,
                }));
                lock(&s.sh.pending_inputs).push(PendingInput {
                    id,
                    input,
                    stream,
                    time_base: tb,
                    start_us,
                });
                s.info.tracks.push(track);
                let tracks = s.info.tracks.clone();
                self.emit(Event::TracksChanged(tracks));
                self.select_audio(Some(id), true);
            }
            Err(e) => self.emit(Event::Warning(format!("Could not add audio “{name}”: {e}"))),
        }
    }

    fn reopen_device(&mut self) {
        match AudioOutput::open(
            self.cfg.audio_device.as_deref(),
            self.cfg.volume,
            self.cfg.muted,
        ) {
            Ok(o) => {
                o.set_paused(true);
                let o = Arc::new(o);
                self.audio = Some(Arc::clone(&o));
                if let Some(s) = &self.session
                    && s.audio_sel.is_some()
                {
                    *lock(&s.sh.audio_out) = Some(o);
                    s.sh.audio_dead.store(false, Ordering::Release);
                    if let Some(p) = self.position() {
                        self.seek(p, SeekMode::Exact);
                    }
                }
            }
            Err(e) => self.emit(Event::Warning(format!(
                "Could not open the audio device: {e}"
            ))),
        }
    }

    // ---- housekeeping ----------------------------------------------------------

    fn tick(&mut self) {
        let now = Instant::now();
        let Some(s) = self.session.as_ref() else {
            return;
        };
        let sh = Arc::clone(&s.sh);
        let serial = sh.serial();
        let out = sh.output();

        if let Some(ev) = crate::video::take_hw_report(&sh) {
            self.emit(ev);
        }
        if out.as_ref().is_some_and(|o| o.has_failed())
            && s.last_device_retry
                .is_none_or(|t| now.duration_since(t) > Duration::from_secs(2))
        {
            if let Some(s) = self.session.as_mut() {
                s.last_device_retry = Some(now);
            }
            self.emit(Event::Warning(
                "The audio device stopped working; reopening it.".into(),
            ));
            self.reopen_device();
            return;
        }

        // Audio stays master until it has drained at the end of its stream.
        let audio_eof = sh.audio_eof_serial.load(Ordering::Acquire) == serial;
        let drained = audio_eof
            && out
                .as_ref()
                .is_none_or(|o| o.buffered() < Duration::from_millis(5));
        lock(&sh.clock).audio_active = out.is_some() && sh.audio_selected() && !drained;

        let video_eof = sh.video_eof_serial.load(Ordering::Acquire) == serial;
        let video_dead = sh.video_dead.load(Ordering::Acquire);
        let pos = lock(&sh.clock).get(out.as_deref(), now);

        // Preroll / buffering.
        if let Some(p) = s.preroll.as_ref() {
            let v_ready =
                sh.video_stream.is_none() || video_dead || sh.frames.len() > 0 || video_eof;
            let a_ready = !sh.audio_selected()
                || audio_eof
                || out
                    .as_ref()
                    .is_none_or(|o| o.buffered() >= MIN_AUDIO_PREROLL || o.free_frames() == 0);
            let (ready, pct) = if sh.is_network && !sh.demux_eof.load(Ordering::Acquire) {
                let q = sh
                    .video_q
                    .level()
                    .duration_us
                    .max(sh.audio_q.level().duration_us);
                let caching = sh.caching_us.max(1);
                let waited = now.duration_since(p.since).as_micros() as i64;
                let enough = q >= caching || waited > caching + 5_000_000;
                (
                    v_ready && a_ready && enough,
                    Some((q.saturating_mul(100) / caching).clamp(0, 100) as u8),
                )
            } else {
                (
                    v_ready && a_ready || now.duration_since(p.since) > LOCAL_PREROLL_TIMEOUT,
                    None,
                )
            };
            let (buffering, last_report) = (p.buffering, p.last_report);
            if ready {
                if let Some(s) = self.session.as_mut() {
                    s.preroll = None;
                }
                if buffering {
                    self.emit(Event::Buffering(None));
                }
                if let Some(t) = self.session.as_mut().and_then(|s| s.report_seek.take()) {
                    self.emit(Event::SeekCompleted(t));
                }
                if self.state == PlaybackState::Playing {
                    self.start_running();
                }
            } else if buffering && now.duration_since(last_report) > Duration::from_millis(200) {
                if let Some(p) = self.session.as_mut().and_then(|s| s.preroll.as_mut()) {
                    p.last_report = now;
                }
                self.emit(Event::Buffering(pct));
            }
        } else if self.state == PlaybackState::Playing {
            let s = self.session.as_ref().expect("session checked above");
            // A-B repeat.
            if let Some((a, b)) = s.ab
                && pos >= b
            {
                self.seek(a, SeekMode::Exact);
                return;
            }
            let v_done = sh.video_stream.is_none()
                || video_dead
                || (video_eof
                    && sh.frames.len() == 0
                    && pos.as_micros() >= sh.last_video_end_us.load(Ordering::Acquire) - 1000);
            let a_done = !sh.audio_selected()
                || (audio_eof
                    && match &out {
                        Some(o) => o.buffered() < Duration::from_millis(5),
                        None => pos.as_micros() >= sh.last_audio_end_us.load(Ordering::Acquire),
                    });
            let input_done = sh.demux_eof.load(Ordering::Acquire);
            if input_done && v_done && a_done {
                let end = s.info.duration.map_or(pos, |d| pos.min(d));
                self.stop_running();
                self.set_state(StateInput::EndReached);
                self.emit(Event::Position {
                    position: end,
                    buffered: None,
                });
                self.emit(Event::EndOfMedia);
                return;
            }
            // Network underrun: pause the clock and re-buffer.
            if sh.is_network && !input_done {
                let starving_video = sh.video_stream.is_some()
                    && !video_dead
                    && !video_eof
                    && sh.frames.len() == 0
                    && sh.video_q.level().packets == 0;
                let starving_audio = sh.audio_selected()
                    && !audio_eof
                    && out
                        .as_ref()
                        .is_some_and(|o| o.buffered() < Duration::from_millis(30))
                    && sh.audio_q.level().packets == 0;
                if starving_video || starving_audio {
                    self.stop_running();
                    if let Some(s) = self.session.as_mut() {
                        s.preroll = Some(Preroll {
                            since: now,
                            buffering: true,
                            last_report: now,
                        });
                    }
                    self.emit(Event::Buffering(Some(0)));
                    return;
                }
            }
        }

        let Some(s) = self.session.as_mut() else {
            return;
        };
        if self.state == PlaybackState::Playing && now.duration_since(s.last_pos) >= POSITION_EVERY
        {
            s.last_pos = now;
            let position = match s.info.duration {
                Some(d) => pos.clamp_to(MediaTime::ZERO, d),
                None => pos.max(MediaTime::ZERO),
            };
            let buffered = sh.is_network.then(|| {
                position
                    + MediaTime::from_micros(
                        sh.video_q
                            .level()
                            .duration_us
                            .max(sh.audio_q.level().duration_us),
                    )
            });
            self.sink.emit(Event::Position { position, buffered });
        }
        if now.duration_since(s.last_stats) >= Duration::from_secs(1) {
            let secs = now.duration_since(s.last_stats).as_secs_f64();
            s.last_stats = now;
            let decoded = sh.counters.frames_decoded.load(Ordering::Relaxed);
            let fps = (decoded - s.last_decoded) as f64 / secs;
            s.last_decoded = decoded;
            let current = self.presenter.current_frame();
            let stats = PlaybackStats {
                frames_decoded: decoded,
                frames_presented: sh.counters.frames_presented.load(Ordering::Relaxed),
                frames_dropped: sh.counters.frames_dropped.load(Ordering::Relaxed),
                audio_underruns: out.as_ref().map_or(0, |o| o.underruns()),
                av_offset_ms: current
                    .filter(|f| sh.video_stream.is_some() && f.serial == serial)
                    .map_or(0.0, |f| (f.pts - pos).as_secs_f64() * 1000.0),
                video_queue: sh.frames.len(),
                audio_buffer_ms: out
                    .as_ref()
                    .map_or(0.0, |o| o.buffered().as_secs_f64() * 1000.0),
                packet_queue_bytes: sh.video_q.level().bytes + sh.audio_q.level().bytes,
                input_bitrate: s.info.bit_rate.unwrap_or(0),
                decode_fps: fps,
            };
            self.sink.emit(Event::Stats(stats));
        }
    }
}
