# Threading model: VLC 3.0.24 compared with Aether Player

Paths without a crate prefix are relative to `reference/vlc-3.0.24/`.

## VLC's threads during playback of one file

| Thread | Created at | Priority | Owns / does |
|---|---|---|---|
| Playlist | `src/playlist/thread.c:55` (`Thread`, `thread.c:480`) | default | Starts and stops inputs, advances the playlist |
| Input | `src/input/input.c:183` (`Run`, `input.c:490`) | `VLC_THREAD_PRIORITY_INPUT` (above normal on Windows, `include/vlc_threads.h:79`) | Access, stream filters, demuxer, `es_out`, input clock, control queue (seek, pause, rate…) |
| Decoder (one per elementary stream) | `src/input/decoder.c:1944` | `…_AUDIO` for audio, `…_VIDEO` otherwise (`decoder.c:1934-1938`) | Its block FIFO, the decoder module, and handing output to the vout or aout |
| Video output | `src/video_output/video_output.c:196` (`Thread`, `video_output.c:1791`) | output | Picture FIFO, filters, SPU blending, display module, deadline-driven redisplay |
| Audio output | inside the output module (e.g. PulseAudio's threaded main loop) | module-specific | Pulls samples; the core's `aout_DecPlay` runs on the *audio decoder* thread |
| Timeshift (optional) | `src/input/es_out_timeshift.c:809` | input | Buffers ES data to disk when pausing live streams |
| Art fetcher / preparser | `src/playlist/fetcher.c:365`, `src/misc/background_worker.c:233` | low | Metadata and cover art |
| Interface modules | e.g. `modules/control/dbus` | — | Qt UI, MPRIS, LIRC, … |

```mermaid
sequenceDiagram
    participant UI as Interface (Qt)
    participant PL as Playlist thread
    participant IN as Input thread
    participant DV as Video decoder thread
    participant DA as Audio decoder thread
    participant VO as Vout thread
    participant AO as Audio device
    UI->>PL: play item
    PL->>IN: input_Start()
    IN->>DV: input_DecoderDecode(block)
    IN->>DA: input_DecoderDecode(block)
    DV->>VO: vout_PutPicture(pic)
    DA->>AO: aout_DecPlay(samples) (sync + resample)
    VO->>VO: wait until deadline, display
    UI->>IN: seek (control queue)
    IN->>DV: flush
    IN->>DA: flush
```

### How VLC's threads communicate

* **Block FIFOs** (`vlc_fifo_*`, a mutex plus condition variable around a
  block chain) sit between the input thread and each decoder.
  Back-pressure (`src/input/decoder.c:2036-2063`):
  * *paced* input (local files): the input thread **blocks** while 10 or
    more blocks are queued (`decoder.c:2058`);
  * *unpaced* input (live/network): the FIFO is **reset** if it exceeds
    400 MiB, and the next block is marked as a discontinuity
    (`decoder.c:2045-2051`).
* **Control queues.** The input and vout threads each own a queue of
  commands. The input thread's queue holds at most 100 entries
  (`input_internal.h:41`); it pops them with a deadline (`ControlPop`,
  `input.c:1663`), which can postpone a seek so bursts collapse; the vout
  thread uses
  `vout_control_Pop` with its next display deadline
  (`video_output.c:1808`).
* **Object variables and callbacks** (`var_Set`/`var_AddCallback`) carry
  state changes to interfaces: position, state, ES lists.
* **Cancellation**: `vlc_cancel` together with cancellation points
  (`vlc_savecancel`/`vlc_restorecancel` around non-cancellable sections,
  e.g. `decoder.c:1555-1566`), plus interruptible I/O for blocking reads.
* **Pause** is propagated by the decoder thread to its outputs with the
  pause date (`decoder.c:1573-1590`), so the vout and aout freeze at the
  same instant.

## Aether Player's threads

| Thread | Created at | Lifetime | Owns / does |
|---|---|---|---|
| UI (main) | eframe | process | egui, all windows, presentation via `Presenter`, `App` state |
| `aether-control` | `aether-engine/src/lib.rs:84` | engine | The playback state machine and session; executes commands; 20 ms housekeeping tick |
| `aether-open` | `aether-engine/src/control.rs:312` | per open | `avformat_open_input` and probing. Network opens can be slow, so they never block the control thread; the open is interruptible. |
| `aether-demux` | `aether-engine/src/control.rs:375` | per session | `av_read_frame`, routing, inline subtitle decode, seeks, external audio interleaving |
| `aether-video` | `aether-engine/src/control.rs:378` | per session (if video) | Video decoding (FFmpeg may add its own frame/slice threads) |
| `aether-audio` | `aether-engine/src/control.rs:381` | per session | Audio decode → resample → tempo → DSP → ring buffer |
| `aether-audio-out` | `aether-audio/src/output.rs:267` | per device | Owns the `cpal::Stream` (not `Send` on every OS); the OS calls back on its own real-time thread |
| `aether-dialog`, `aether-scan`, `aether-screenshot` | `aether-ui/src/app.rs` | per job | Native file dialogs (except on macOS, where they must run on the main thread), library folder scans, PNG/JPEG encoding |
| `aether-mpris`, `aether-inhibit` | `aether-ui/src/platform/linux.rs` | while enabled | D-Bus services (Linux) |

```mermaid
flowchart TB
    ui["UI thread<br/>(egui + Presenter)"]
    ctl["aether-control"]
    dmx["aether-demux"]
    vid["aether-video"]
    aud["aether-audio"]
    out["cpal callback<br/>(OS real-time thread)"]
    ui -- "Command (bounded 256, try_send)" --> ctl
    ctl -- "Event (bounded 1024, try_send) + waker" --> ui
    ctl -- spawns / joins --> dmx & vid & aud
    dmx -- "PacketQueue (bytes + duration bounded)" --> vid
    dmx -- PacketQueue --> aud
    vid -- "FrameQueue (3–6)" --> ui
    aud -- "SPSC ring (atomics only)" --> out
    out -. "seqlock clock" .-> ui
    out -. clock .-> ctl
```

### Rules Aether Player follows (and where VLC differs)

1. **No unbounded channels.** Every channel is created with a capacity, and
   UI ↔ engine sends use `try_send`. A full queue drops the message with a
   warning rather than blocking the UI (`aether-engine/src/lib.rs:96`,
   `session.rs:41`). VLC does the same for the input thread: its control
   queue is a fixed array of 100 entries (`src/input/input_internal.h:41`)
   and overflowing commands are discarded with an error
   (`src/input/input.c:1601-1607`). The vout control queue, by contrast,
   grows without limit (`ARRAY_APPEND` in `src/video_output/control.c`).
2. **The UI thread never blocks on I/O.** Opening, dialogs, scanning,
   screenshots and D-Bus all run on workers. The UI only takes short
   uncontended locks (the frame queue and the subtitle overlay).
3. **The audio callback never locks or allocates.** It reads a lock-free
   SPSC ring (`aether-audio/src/ring.rs`, atomics only, no `unsafe`) and
   publishes its clock through atomics. VLC's equivalent depends on the
   output module.
4. **Seeks never stop threads.** The session *serial* is bumped, queues are
   cleared, and every consumer drops items whose serial is stale
   (`aether-engine/src/queue.rs:1-9`). VLC flushes each decoder explicitly
   (`DecoderProcessFlush`, `decoder.c:1476`).
5. **Session teardown joins.** Stopping or opening another item aborts the
   session (an `AtomicBool` plus FFmpeg's interrupt callback) and joins its
   threads before the next session starts. No thread outlives the media it
   was working on.
6. **Thread priorities are left at the OS default.** VLC raises input and
   audio priorities on Windows (`include/vlc_threads.h:78-83`). Aether Player
   relies on cpal's real-time callback thread for the only truly
   latency-critical work; whether other threads need raised priorities has
   not been measured. See [PERFORMANCE_BASELINE.md](PERFORMANCE_BASELINE.md).

### Known limitation

The demux thread polls with 5 ms sleeps while the queues are full or at end
of stream (`aether-engine/src/demux.rs`). That costs a few hundred wake-ups
per second while playing. A condition-variable wake from the decoders would
remove them; this is tracked in `docs/KNOWN_ISSUES.md`.
