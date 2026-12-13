# Architecture

Aether Player is a Cargo workspace of eight crates. The dependency rule is
strict: **only `aether-ffmpeg` touches C**, **only `aether-ui` touches the
windowing toolkit**, and **`aether-core` depends on nothing platform-specific**.
That keeps the model unit-testable and keeps unsafe code in one place.

For how this design relates to VLC's, see
[rea/PLAYBACK_PIPELINE.md](rea/PLAYBACK_PIPELINE.md) and
[rea/THREADING_MODEL.md](rea/THREADING_MODEL.md).

## Crates

```mermaid
flowchart TB
    app["aether-app<br/>binary aether: CLI, paths, logging"]
    ui["aether-ui<br/>egui app, views, menus, windows,<br/>design tokens, MPRIS/inhibit"]
    renderer["aether-renderer<br/>wgpu YUV→RGB, geometry"]
    library["aether-library<br/>SQLite library + history"]
    engine["aether-engine<br/>control / demux / decode threads,<br/>presenter, subtitles"]
    audio["aether-audio<br/>cpal output, SPSC ring,<br/>audio clock, DSP"]
    ffmpeg["aether-ffmpeg<br/>C shim + safe API<br/>(only unsafe code)"]
    core["aether-core<br/>time, clocks, state machine, protocol,<br/>playlist, settings, key map"]
    app --> ui & engine & core
    ui --> renderer & library & engine & core
    renderer --> engine & core
    engine --> ffmpeg & audio & core
    audio --> core
    library --> core
```

| Crate | Responsibility | Notable invariants |
|---|---|---|
| `aether-core` | Pure model: `MediaTime` (µs), clocks with injected `now`, the `PlaybackState` machine, the `Command`/`Event` protocol, playlists (M3U/PLS), settings (TOML), key map | No I/O except settings and playlist files; deterministic tests |
| `aether-ffmpeg` | `Input`, `Decoder`, `Frame`, resampler, audio and video filters, subtitle decoder, libass renderer | All FFmpeg calls go through `shim/aether_shim.c`, whose ABI uses only structs we define. Every `unsafe` block has a `SAFETY:` comment (clippy `undocumented_unsafe_blocks`). |
| `aether-audio` | Device output via cpal; lock-free SPSC ring (atomics, no `unsafe`); audio master clock (seqlock); DSP (EQ, gain, balance, normaliser) | The device callback never locks or allocates |
| `aether-engine` | `Engine` (command and event channels), control thread, session threads, `Presenter`, `SubtitleState` | All queues bounded; seek serials; sessions are joined on teardown |
| `aether-renderer` | Uploads planes at their native bit depth; shader for colour matrix, range, transfer, tone map and adjustments; `geometry` (aspect, zoom, crop, rotation) | Geometry is pure and unit-tested |
| `aether-library` | Folders, media rows, resume positions, play counts | WAL mode, `user_version` schema check, refuses newer schemas |
| `aether-ui` | `Shell` (eframe app) → `App` (state and actions) → views | UI thread never blocks on I/O |
| `aether-app` | Argument parsing, per-OS paths, tracing setup, `--probe` | |

## Playback data flow

```mermaid
sequenceDiagram
    participant UI as UI thread (App)
    participant C as aether-control
    participant O as aether-open
    participant D as aether-demux
    participant V as aether-video
    participant A as aether-audio
    participant Dev as audio device
    UI->>C: Command::Open{source, start_at, autoplay}
    C->>O: probe (interruptible)
    O-->>C: MediaInfo
    C-->>UI: Event::MediaOpened, StateChanged
    C->>D: spawn with session Shared
    C->>V: spawn
    C->>A: spawn
    D->>V: packets (serial n)
    D->>A: packets (serial n)
    A->>Dev: samples via SPSC ring
    V-->>UI: frames via FrameQueue
    Note over UI: each repaint: Presenter.update(now)<br/>chooses the frame against the audio clock
    UI->>C: Command::Seek
    C->>D: serial n+1, clear queues
```

## The playback state machine

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Opening: Open
    Opening --> Playing: Opened (autoplay)
    Opening --> Paused: Opened (no autoplay)
    Playing --> Paused: Pause
    Paused --> Playing: Play
    Playing --> Ended: EndReached
    Paused --> Ended: EndReached
    Ended --> Playing: Play
    Ended --> Paused: Seeked
    Opening --> Stopped: Stop
    Playing --> Stopped: Stop
    Paused --> Stopped: Stop
    Ended --> Stopped: Stop
    Stopped --> Opening: Open
    Opening --> Error: Fail
    Playing --> Error: Fail
    Error --> Opening: Open
```

Defined in `crates/aether-core/src/state.rs`. Invalid inputs are rejected
with `InvalidTransition` rather than silently ignored. The engine owns the
authoritative state; the UI mirrors it from `Event::StateChanged`.

## Timing

* **Master clock**: the audio device position (`aether-audio/src/output.rs`).
  The callback records which frames it handed over and when they will be
  audible; `AudioOutput::clock()` converts that into media time.
* **Fallback**: a system clock (`aether-core/src/clock.rs` `SystemClock`)
  for video-only media or when the device fails. It is re-anchored to the
  audio clock on every read, so a switch between the two is seamless.
* **Presentation**: the UI calls `Presenter::update(now)` on every repaint.
  `schedule_frame` then presents, drops or waits per frame, and returns the
  next wake-up time, which the UI turns into `request_repaint_after`. There
  is no repaint polling while paused.

## UI structure

```mermaid
flowchart LR
    shell["Shell (lib.rs)<br/>eframe::App"] --> app["App (app.rs)<br/>settings, engine, library,<br/>playlist, Mirror, UiState"]
    shell --> menus["menus.rs<br/>menu bar, context menu"]
    shell --> chrome["chrome.rs<br/>sidebar, welcome, toasts"]
    shell --> view["view.rs<br/>video surface, HUD, OSD, stats"]
    shell --> windows["windows.rs<br/>Settings, Effects, Info, About, modals"]
    app --> platform["platform/<br/>MPRIS, screensaver"]
    app --> theme["theme.rs + icons.rs<br/>design tokens, painted icons"]
```

* `App::perform(Action)` is the single entry point for user intents:
  keyboard, menus, buttons, MPRIS and the automation script all go through
  it or through the same transport methods.
* `Mirror` is the UI's copy of engine state, updated only from events.
* Long work (file dialogs, folder scans, screenshots) runs on worker
  threads that report back through a bounded `Job` channel.
* `dev-automation` (a Cargo feature, off by default and never in
  releases) drives the UI from a script and writes PPM snapshots; it is
  used for visual checks.

## Persistence

| Data | Location (Linux) | Format | Written |
|---|---|---|---|
| Settings | `~/.config/aether/settings.toml` | TOML; unknown keys ignored; a corrupt file is kept as `.bad` | Debounced 600 ms after changes, and on exit (atomic write) |
| Library, history, resume | `~/.local/share/aether/library.sqlite3` | SQLite (WAL), schema `user_version = 1` | On open, every 10 s while playing, on stop |
| Screenshots | Pictures folder (configurable) | PNG/JPEG | On demand |

`--config-dir DIR` puts everything in one folder (portable mode, tests).

## Error handling

* Library crates use `thiserror` enums; the binary uses `anyhow` at the top
  level only.
* Engine failures become `Event::Error` and `StateChanged(Error)`. The UI
  shows a toast and, inside a playlist, skips to the next item, stopping
  after repeated failures so a folder of bad files cannot loop forever.
* Panics are not used for control flow. Worker threads log and exit; the
  session is torn down by the control thread.

## Security boundaries

Untrusted input: media files, playlists, subtitles and URLs. Parsing is
done by FFmpeg and libass (C), behind the shim. Our own parsers (playlists,
settings, chords, file-name heuristics, URL validation) are safe Rust and
have fuzz targets in `fuzz/`. See [SECURITY.md](SECURITY.md).
