# VLC 3.0.24 — Module map

How VLC is divided into a core library and run-time plugins, and which
plugins take part in ordinary local and network playback. All paths are
relative to `reference/vlc-3.0.24/`.

## Core vs. modules

```mermaid
flowchart TB
    subgraph apps["Front-ends"]
        qt["modules/gui/qt (Qt interface)"]
        cli["vlc / cvlc binaries (bin/)"]
        lib["libvlc public API (lib/)"]
    end
    subgraph core["libvlccore (src/)"]
        playlist["playlist/ — playlist thread, preparser, art fetcher"]
        input["input/ — input thread, es_out, decoder owners, clock"]
        aoutc["audio_output/ — aout core: sync, filters, volume"]
        voutc["video_output/ — vout thread, SPU blending, inhibit"]
        modsys["modules/ — module bank, capability lookup"]
        misc["misc/, config/, network/, text/ — objects, vars, config, sockets, charsets"]
    end
    subgraph plugins["Plugins (modules/)"]
        access["access/* — file, http, …"]
        sfilter["stream_filter/* — cache, prefetch, inflate, record"]
        demux["demux/* — mkv, mp4, avformat, adaptive (HLS/DASH), playlist, subtitle"]
        codec["codec/* — avcodec, libass, subsdec"]
        hw["hw/vaapi — VA-API decoder device + filters"]
        aout["audio_output/* — pulse, alsa, wasapi, auhal, …"]
        vout["video_output/* — opengl, xcb, wayland, win32, macosx"]
        ctrl["control/* — hotkeys, dbus (MPRIS), lirc, …"]
    end
    apps --> core
    modsys -. loads by capability .-> plugins
    input --> access & sfilter & demux & codec
    codec --> hw
    aoutc --> aout
    voutc --> vout
    playlist --> ctrl
```

## How a module is chosen

Every plugin declares one or more *capabilities* with a *score*
(`set_capability("video decoder", 70)`). When the core needs, say, a
demuxer, it calls `module_need(obj, "demux", name, strict)`
(`src/modules/modules.c:369`), which delegates to `vlc_module_load`
(`src/modules/modules.c:214`):

1. collect every module with that capability (`module_list_cap`);
2. if the user forced a name (or a `$variable` naming one), try those first;
3. otherwise try candidates in descending score order, calling each one's
   `Open()`; the first that returns success wins.

So a module that *probes* the data (a demuxer checking magic bytes) can
decline, and the next candidate gets a chance. This is how VLC prefers its
own MKV/MP4 demuxers and falls back to FFmpeg for everything else.

## Scores of the playback-relevant modules

Taken from the `set_capability` lines in the extracted source.

| Capability | Module | Score | Source |
|---|---|---:|---|
| demux | mp4 | 240 | `modules/demux/mp4/mp4.c:60` |
| demux | mkv | 50 | `modules/demux/mkv/mkv.cpp:55` |
| demux | avformat (FFmpeg) | 2 | `modules/demux/avformat/avformat.c:43` |
| video decoder | avcodec (FFmpeg) | 70 | `modules/codec/avcodec/avcodec.c:85` |
| video decoder | avcodec, hardware variant | 10001 | `modules/codec/avcodec/avcodec.c:90` |
| audio decoder | avcodec | 70 | `modules/codec/avcodec/avcodec.c:95` |
| spu decoder | libass (ASS/SSA) | 100 | `modules/codec/libass.c:65` |
| spu decoder | avcodec | 70 | `modules/codec/avcodec/avcodec.c:100` |
| spu decoder | subsdec (SRT and other text) | 50 | `modules/codec/subsdec.c:184` |
| audio output | pulse | 160 | `modules/audio_output/pulse.c:44` |
| audio output | alsa | 150 | `modules/audio_output/alsa.c:92` |
| vout display | opengl (two variants) | 265 / 270 | `modules/video_output/opengl/display.c:51,65` |
| vout display | xcb xvideo | 200 | `modules/video_output/xcb/xvideo.c:66` |
| vout display | xcb x11 (software) | 100 | `modules/video_output/xcb/x11.c:52` |
| glconv | vaapi → OpenGL interop | `PRIORITY` macro | `modules/video_output/opengl/converter_vaapi.c:580` |
| interface | hotkeys | 0 (loaded explicitly) | `modules/control/hotkeys.c:102` |
| interface | dbus (MPRIS) | 0 (loaded explicitly) | `modules/control/dbus/dbus.c:144` |

Observations:

* **FFmpeg is the workhorse decoder** for audio, video and bitmap subtitles.
  Even the format-specific demuxers hand their elementary streams to
  `avcodec`.
* **Hardware decoding** is a separate avcodec capability entry with a very
  high score, so it is tried first and falls back to software when the
  device refuses the stream.
* **Text subtitles**: libass outranks everything for ASS/SSA; plain SRT goes
  to `subsdec`, which converts its markup into styled text segments for the
  core's text-renderer capability (the freetype module in standard builds;
  that module is not in the extracted tree).
* **Audio output on Linux** prefers PulseAudio (also used for PipeWire's
  Pulse server), then ALSA.

## Aether Player's equivalent "map"

Aether Player has no plugin system: it uses one fixed pipeline per job.
[ADR-0002](../adr/0002-ffmpeg-behind-a-c-shim.md) explains why.

| VLC capability | Aether Player component | Notes |
|---|---|---|
| access + stream_filter + demux | `aether-ffmpeg` `Input` (libavformat) | FFmpeg handles file, HTTP(S), HLS, DASH, RTSP… We do not reimplement MKV/MP4 parsing. |
| video/audio decoder | `aether-ffmpeg` `Decoder` (libavcodec) | Hardware via FFmpeg `hwaccel`: VA-API/CUDA on Linux (VA-API tested), VideoToolbox on macOS and D3D11VA/DXVA2/CUDA on Windows (coded, not yet tested). See `aether-ffmpeg/shim/aether_shim.c`. Falls back to software after 3 hardware errors (`aether-engine/src/video.rs:16`). |
| spu decoder (text) | libavcodec text decoders → ASS events → libass | Same rendering engine as VLC's libass module. |
| spu decoder (bitmap) | libavcodec (PGS, DVD, DVB) → RGBA compositing | `aether-engine/src/subs.rs` |
| audio filters | libswresample + libavfilter (`atempo`) + our DSP (EQ, ReplayGain, balance, normaliser) | `aether-audio/src/dsp.rs` |
| audio output | cpal (CoreAudio, WASAPI, ALSA; PipeWire/Pulse through ALSA) | `aether-audio/src/output.rs` |
| vout display + glconv | wgpu (Vulkan/Metal/DX12) shader YUV→RGB inside the egui UI | `aether-renderer` |
| interface (qt) | egui UI | `aether-ui` |
| interface (hotkeys) | `KeyMap` + `keys.rs` | `aether-core/src/keymap.rs` |
| interface (dbus) | MPRIS 2.2 over zbus | `aether-ui/src/platform/linux.rs` |
