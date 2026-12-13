# Playback pipeline: VLC 3.0.24 compared with Aether Player

Paths without a crate prefix are relative to `reference/vlc-3.0.24/`.

## VLC: from MRL to pixels and samples

```mermaid
flowchart LR
    mrl["MRL / file"] --> access["access module<br/>(file, http…)"]
    access --> sf["stream_filter chain<br/>(cache, prefetch, inflate…)"]
    sf --> demux["demux module<br/>(mp4, mkv, avformat…)"]
    demux -->|"es_out_Send(block)"| esout["es_out<br/>src/input/es_out.c:2039"]
    esout -->|"input_DecoderDecode"| fifoV["video decoder FIFO"]
    esout --> fifoA["audio decoder FIFO"]
    esout --> fifoS["SPU decoder FIFO"]
    fifoV --> decV["DecoderThread (video)<br/>avcodec / hw"]
    fifoA --> decA["DecoderThread (audio)<br/>avcodec"]
    fifoS --> decS["DecoderThread (spu)<br/>libass / subsdec"]
    decV -->|"vout_PutPicture"| vout["vout thread<br/>picture fifo + SPU blend"]
    decS -->|"vout_PutSubpicture"| vout
    decA -->|"aout_DecPlay"| aout["aout core<br/>filters, resampler, sync"]
    aout --> aoutmod["audio output module<br/>(pulse, alsa…)"]
    vout --> display["vout display module<br/>(opengl…)"]
```

### Step by step

1. **Open.** The input thread (`src/input/input.c:490` `Run`) calls `Init`
   (`input.c:1345`), which builds the access → stream filter → demux chain
   by capability lookup (see [MODULE_MAP.md](MODULE_MAP.md)).
2. **Demux loop.** `MainLoop` (`input.c:692`) repeatedly calls
   `MainLoopDemux` (`input.c:560`), which calls the demuxer's `pf_demux`.
   With the avformat demuxer that is `av_read_frame`
   (`modules/demux/avformat/demux.c:807`). The demuxer sends each
   timestamped block to `es_out`.
3. **ES routing and the clock.** `EsOutSend` (`src/input/es_out.c:2039`)
   updates the program's *input clock* from the stream's PCR and forwards
   the block with `input_DecoderDecode` (`es_out.c:2139`). The input clock
   (`src/input/clock.c`) maps stream time to system time. It low-pass
   filters PCR samples to remove network jitter (see the design comment at
   the top of `clock.c`), and `input_clock_ConvertTS` (`clock.c:407`)
   converts every PTS/DTS to the date it should play.
4. **Decode.** Each elementary stream has a decoder object with its own FIFO
   and thread, created by `input_DecoderNew` (`es_out.c:1680`) and running
   `DecoderThread` (`src/input/decoder.c:1541`). Output goes to:
   * video → `DecoderPlayVideo` (`decoder.c:1000`) → `vout_PutPicture`
     (`decoder.c:1080`);
   * audio → `DecoderPlayAudio` (`decoder.c:1135`) → `aout_DecPlay`
     (`decoder.c:1195`);
   * subtitles → `DecoderPlaySpu` (`decoder.c:1255`) → `vout_PutSubpicture`
     (`decoder.c:1289`).
5. **Audio output and sync.** `aout_DecPlay` (`src/audio_output/dec.c:357`)
   runs the audio filter chain and calls `aout_DecSynchronize`
   (`dec.c:236`) before handing samples to the output module.
6. **Video output.** The vout thread (`src/video_output/video_output.c:1791`)
   waits on its control queue until the next deadline
   (`video_output.c:1808`). `ThreadDisplayPicture` (`video_output.c:1185`)
   then picks the picture due now, blends subpictures and displays it.

## A/V synchronisation in VLC

**Audio is master.** In `aout_DecSynchronize` (`src/audio_output/dec.c:236-350`)
the *drift* is "when the device says this block will play" minus "when the
clock says it should play". The constants are in `include/vlc_aout.h:46-58`:

| Condition | Threshold | Action |
|---|---|---|
| drift > 3 × `AOUT_MAX_PTS_DELAY` (3 × 60 ms) | late | flush the output buffers and restart (`dec.c:268-285`) |
| drift < −3 × `AOUT_MAX_PTS_ADVANCE` (−3 × 40 ms) | early | insert silence (`dec.c:291-300`) |
| drift > `AOUT_MAX_PTS_DELAY` (60 ms) | slightly late | resample *up* (play faster) (`dec.c:308-314`) |
| drift < −`AOUT_MAX_PTS_ADVANCE` (40 ms) | slightly early | resample *down* (`dec.c:316-322`) |
| while resampling | — | adjust the rate by ±2 per block, up to `AOUT_MAX_RESAMPLING` (10 %), until the drift changes sign (`dec.c:325-350`) |

**Video follows the clock.** `ThreadDisplayPicture`:

* computes `render_delay` = the slowest recent render time + 4 ms
  `VOUT_MWAIT_TOLERANCE` (`video_output.c:75,1200`);
* drops the next picture if its date minus the render delay has already
  passed (`video_output.c:1204-1209`);
* drops pictures more than 20 ms late (`VOUT_DISPLAY_LATE_THRESHOLD`,
  `video_output.c:72`) when `drop-late-frames` is on (the default,
  `src/libvlc-module.c:1564`);
* redisplays the current picture at least every 80 ms
  (`VOUT_REDISPLAY_DELAY`, `video_output.c:67`) so that OSD and subtitle
  changes appear while paused.

## Aether Player: the same job with fewer moving parts

```mermaid
flowchart LR
    src["MediaSource<br/>(path or URL)"] --> open["aether-open thread<br/>avformat_open_input + probe"]
    open --> demux["aether-demux thread<br/>av_read_frame"]
    demux -->|"packets (serial-tagged)"| vq["video packet queue<br/>bytes + duration bounded"]
    demux --> aq["audio packet queue"]
    demux -->|"inline decode"| subs["SubtitleState<br/>(libass / bitmaps)"]
    vq --> vdec["aether-video thread<br/>avcodec (+ VA-API)"]
    aq --> adec["aether-audio thread<br/>avcodec → swr → atempo → DSP"]
    vdec --> fq["frame queue<br/>3–6 pictures"]
    adec --> ring["SPSC ring<br/>(lock-free)"]
    ring --> dev["cpal device callback<br/>= master clock"]
    fq --> pres["Presenter (UI thread, each repaint)"]
    dev -. clock .-> pres
    subs --> pres
    pres --> gpu["wgpu shader<br/>YUV→RGB, tone map, adjustments"]
```

Differences that matter:

| Topic | VLC | Aether Player | Why |
|---|---|---|---|
| Presentation | Dedicated vout thread with its own display | The UI thread presents at vsync through egui/wgpu (`aether-engine/src/presenter.rs`) | One GPU context and one swap chain; the video is a layer in the UI, so overlays and the HUD composite without a second window. |
| Subtitle decoding | Its own decoder thread per SPU ES | Decoded inline on the demux thread (`aether-engine/src/demux.rs:1-5`) | Subtitle decoding is cheap and keeps events in step with the read position; one less thread. |
| Late video | Drop if > 20 ms late or when the next picture is due | Drop a frame when the *next* frame is already due; present up to 2 ms early (`aether-core/src/clock.rs:93-110`) | Same effect at display-rate granularity. Unit-tested and deterministic. |
| Audio drift correction | Resampling ±10 %, silence, flush | The audio clock is read from what the device has *actually* consumed (seqlock in `aether-audio/src/output.rs`), so audio defines time and never drifts against itself. Video adapts to it. A discontinuity of more than 500 ms re-anchors the clock (`aether-engine/src/audio.rs:26`). | For local playback the device rate *is* the reference. Network live sources (where the server clock matters) are a known gap; see `docs/KNOWN_ISSUES.md`. |
| Seek/flush | `DecoderProcessFlush` + discontinuity flags | Every packet and frame carries the session *serial*; a seek bumps it, and consumers discard stale items (`aether-engine/src/queue.rs:1-9`) | Race-free flushing without stopping threads. |
| Speed change | Resampler adjusts the input rate | libavfilter `atempo` (pitch-preserving) or `asetrate` (pitch shifts with speed) | Pitch correction is a user setting. |

### Aether Player timing constants

| Constant | Value | Source |
|---|---|---|
| Control-thread tick | 20 ms | `aether-engine/src/control.rs:31` |
| Position event rate | every 100 ms | `aether-engine/src/control.rs:32` |
| Minimum audio pre-roll before starting | 120 ms | `aether-engine/src/control.rs:34` |
| Local pre-roll timeout | 3 s | `aether-engine/src/control.rs:33` |
| Read-ahead target | max(1 s, network caching setting) of media | `aether-engine/src/demux.rs:18` |
| Minimum queued packets | 25 | `aether-engine/src/demux.rs:16` |
| Packet-queue memory cap | 8–1024 MiB (setting `max_packet_queue_mb`) | `aether-engine/src/config.rs:66` |
| Decoded-frame queue | 6 pictures, or 3 above 1080p (bounds 4K memory) | `aether-engine/src/session.rs:578` |
| Early-present tolerance | 2 ms | `aether-core/src/clock.rs:100` |
| Hardware → software fallback | after 3 decode errors | `aether-engine/src/video.rs:16` |
