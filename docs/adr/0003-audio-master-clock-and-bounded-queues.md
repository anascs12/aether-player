# ADR 0003: Audio as the master clock, with bounded queues everywhere

* Status: accepted
* Date: 2026-12-13

## Context

Audio/video sync and responsiveness are what users notice first. VLC uses
a dedicated clock module (`src/clock/`) with drift correction by
resampling, and a decoder thread per elementary stream. Its input control
queue is bounded (100 entries), but some other queues, such as the video
output control array, grow without limit (see
[rea/THREADING_MODEL.md](../rea/THREADING_MODEL.md)).

The brief forbids unbounded channels.

## Decision

* **The audio device is the master clock.** The output callback records
  which samples it handed to the device and when they will be heard (a
  seqlock in `aether-audio/src/output.rs`). Media time is derived from
  that, so audio never drifts against itself. Video adapts: the presenter
  shows, drops or waits for each frame against this clock.
* **System clock as fallback.** For video-only media, or when the device
  fails, a `SystemClock` (`aether-core/src/clock.rs`) takes over. It
  re-anchors to the audio clock on every read, so switching between the two
  causes no jump.
* **Presentation on the UI thread.** `Presenter::update(now)` runs on
  every repaint and returns the next deadline, which the UI turns into
  `request_repaint_after`. There is no busy loop, and no polling while
  paused.
* **Every queue is bounded.**
  * Packet queues are limited by duration and bytes.
  * The frame queue is limited by count.
  * The engine's command and event channels are bounded crossbeam
    channels (256 and 1024 entries).
  * The UI's job queue (32), remote-control queue (32), MPRIS queue (16)
    and inhibitor queue (4) are `std::sync::mpsc::sync_channel`s.
  * The audio path is a fixed-size SPSC ring.

  When a queue is full, the demuxer waits (backpressure). UI-bound events
  use `try_send`, so a stalled UI cannot block the engine.
* **Seek serials.** Each seek increments a serial. Packets and frames
  carry it, and stale ones are dropped instead of being decoded or shown.

## Consequences

* Local playback stays in sync for as long as the sound card's clock is
  sane.
* Live network sources whose sender clock drifts from the sound card are
  **not** corrected, because there is no resampling against the source
  clock. This is a known gap ([KNOWN_ISSUES](../KNOWN_ISSUES.md)).
* Bounded queues sometimes mean waiting, implemented today as short sleeps
  in the demux thread, also listed in KNOWN_ISSUES.
* The engine's playback integration tests
  (`crates/aether-engine/tests/playback.rs`) exercise this design:
  * playing to the end, with and without video;
  * exact seeks and frame stepping while paused;
  * audio-track switching and A-B loops;
  * subtitle timing across seeks;
  * hardware-decoding fallback;
  * error reporting;
  * deinterlacing.
