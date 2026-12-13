# VLC 3.0.24 — Reverse-Engineering Analysis (overview)

This folder documents how VLC media player works, as the reference design
for Aether Player. It is the entry point for the REA (reverse-engineering
analysis) documents:

| Document | Question it answers |
|---|---|
| [MODULE_MAP.md](MODULE_MAP.md) | How is VLC split into a core and plugins, and which plugins matter for playback? |
| [PLAYBACK_PIPELINE.md](PLAYBACK_PIPELINE.md) | What happens between "open file" and pixels/samples, and how is A/V sync done? |
| [THREADING_MODEL.md](THREADING_MODEL.md) | Which threads exist, what do they own, how do they talk and how are queues bounded? |
| [DEPENDENCY_GRAPH.md](DEPENDENCY_GRAPH.md) | Which external libraries does VLC lean on, and which ones does Aether Player reuse? |
| [BEHAVIORAL_ANALYSIS.md](BEHAVIORAL_ANALYSIS.md) | User-visible defaults: shortcuts, seek steps, caching, late-frame policy… |
| [FEATURE_PARITY.md](FEATURE_PARITY.md) | Which VLC features Aether Player has, partially has, or deliberately does not have. |
| [LICENSE_ANALYSIS.md](LICENSE_ANALYSIS.md) | What VLC's and our dependencies' licenses allow, and what we must not copy. |
| [PERFORMANCE_BASELINE.md](PERFORMANCE_BASELINE.md) | Measured resource use of Aether Player, and why there is no VLC measurement yet. |

## Method and evidence

* **Source analysis only.** The reference is the official VLC **3.0.24**
  source tree, partially extracted into `reference/vlc-3.0.24/` (801 files:
  `src/` core, `include/`, and the playback-relevant `modules/` folders:
  `access`, `audio_output`, `codec` (avcodec, libass, subsdec), `control`,
  `demux` (avformat, mkv, mp4, adaptive, playlist, subtitle), `hw/vaapi`,
  `stream_filter`, `video_output`). `reference/` is git-ignored: it is
  never compiled, linked or shipped.
* **No dynamic analysis of VLC.** VLC is not installed on the development
  machine (Ubuntu 26.04, no root access), so nothing here was observed by
  running VLC: there are no traces, no timings and no screenshots of VLC.
  Every statement about VLC's behaviour is derived from the source and cited
  as `path:line` within `reference/vlc-3.0.24/`. Where the source alone
  cannot settle a question, the text says so.
* **No binaries were disassembled.** VLC is open source, so reading the
  source is both more accurate and legally cleaner than decompiling a build.
* **No code was copied.** Aether Player is written from scratch in Rust; VLC was
  read to understand *design decisions* (thread boundaries, buffering
  policies, sync thresholds), not to transcribe code. See
  [LICENSE_ANALYSIS.md](LICENSE_ANALYSIS.md).

## Executive summary

1. **VLC is a plugin host.** `libvlccore` (`src/`) contains almost no
   media-format knowledge. Every demuxer, decoder, filter, audio and video
   output is a module chosen at run time by *capability* and *priority*
   (`src/modules/modules.c:214` `vlc_module_load`). The source tree lists
   496 modules in `modules/MODULES_LIST`.
2. **One thread per pipeline stage.** An input thread demuxes
   (`src/input/input.c:490` `Run`), each elementary stream gets its own
   decoder thread (`src/input/decoder.c:1541` `DecoderThread`), and the
   video output has its own display thread (`src/video_output/video_output.c:1791`).
   Audio is pushed from the decoder thread into the audio output core; the
   OS audio callback pulls from there.
3. **Audio is the master clock.** The audio core measures drift between
   where a block *should* play and where the device says it *will* play, and
   corrects it by resampling (small drift), inserting silence (early), or
   flushing (late) (`src/audio_output/dec.c:236` `aout_DecSynchronize`).
   Video is scheduled against the same clock and late pictures are dropped
   (`src/video_output/video_output.c:72` `VOUT_DISPLAY_LATE_THRESHOLD`, 20 ms).
4. **Back-pressure is size- and count-based.** The decoder FIFO is reset
   when it exceeds 400 MiB for live input, or the input thread blocks once 10
   blocks are queued for paced (file) input (`src/input/decoder.c:2045-2060`).
5. **FFmpeg does the heavy lifting for most formats.** The `avcodec` module
   registers as the video, audio *and* subtitle decoder at priority 70
   (`modules/codec/avcodec/avcodec.c:85-100`), and `avformat` is a low-priority
   fallback demuxer (`modules/demux/avformat/avformat.c:43`, priority 2)
   behind VLC's own MKV (50) and MP4 (240) demuxers.

## What Aether Player takes from this

| VLC design element | Aether Player's equivalent | Where |
|---|---|---|
| Plugin modules by capability | Not reproduced. A fixed pipeline over FFmpeg (demux + decode + filters) and libass; see [ADR-0002](../adr/0002-ffmpeg-behind-a-c-shim.md) | `crates/aether-ffmpeg` |
| Input thread + decoder threads + vout thread | Control thread, demux thread, one video-decode and one audio-decode thread; presentation happens on the UI thread at vsync | `crates/aether-engine/src/lib.rs` (diagram) |
| Audio master clock with drift correction | Audio master clock read from the device callback; video scheduled against it; system clock fallback | `crates/aether-engine/src/sync.rs`, `crates/aether-audio/src/output.rs` |
| Late-picture dropping | `schedule_frame` drops a frame when its successor is already due | `crates/aether-core/src/clock.rs:93` |
| Bounded FIFOs | All channels and queues bounded; queues sized by bytes *and* buffered duration | `crates/aether-engine/src/queue.rs`, `demux.rs` |
| Flush on seek via discontinuity | Seek "serials" (ffplay/VLC technique): stale items are discarded by consumers | `crates/aether-engine/src/queue.rs:1-9` |
| libass for text subtitles | libass via the same C shim | `crates/aether-engine/src/subs.rs` |
| `modules/control/dbus` (MPRIS) | Native MPRIS 2.2 over zbus | `crates/aether-ui/src/platform/linux.rs` |
| `src/video_output/inhibit.c` | `org.freedesktop.ScreenSaver.Inhibit` while video plays | same file |

## Limits of this analysis

* Only the folders listed above were extracted. Statements about modules
  outside them (e.g. `modules/gui/qt`) are limited to what `MODULES_LIST` and
  the core reveal.
* VLC 4.x restructured the clock (`src/clock/`) and the player
  (`src/player/`); this analysis covers **3.0.24 only**.
* Behaviour that depends on runtime configuration (e.g. which audio output
  wins on a given desktop) is described from the priorities in the source,
  not from observation.
