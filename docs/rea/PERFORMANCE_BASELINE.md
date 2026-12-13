# Performance baseline: VLC 3.0.24 compared with Aether Player

## What could and could not be measured

VLC is **not installed** on the development machine, and nothing may be
installed system-wide (no root). So this page has **no measured VLC
numbers**. It records instead:

1. the VLC defaults that decide its latency, memory and CPU behaviour, from
   the source in `reference/vlc-3.0.24` (cited by file and line);
2. what Aether Player does in the same places;
3. where Aether Player's own measurements are, with mpv as the stand-in
   reference player ([PERFORMANCE.md](../PERFORMANCE.md)).

To measure VLC itself, install it and add cases to `benchmarks/run.sh`.
Keep them silent (`vlc --no-audio`).

```mermaid
flowchart LR
    src["file / network"] -->|"caching: 1000 ms file/net,<br/>300 ms live/disc"| demux["input thread<br/>(demux)"]
    demux --> dec["decoder threads<br/>avcodec-threads = CPU count"]
    dec -->|"picture pool ≤ 20<br/>(or reserved + DPB)"| vout["vout thread"]
    vout --> disp["display module"]
    dec -. "hurry-up: skip work<br/>for late frames" .-> dec
```

## Defaults that shape performance

| Parameter | VLC 3.0.24 | Source | Aether Player |
|---|---|---|---|
| File caching (read-ahead before playback starts) | 1000 ms | `src/libvlc-module.c:1864` | The demuxer reads ahead to a duration and byte target, then applies backpressure ([ADR 0003](../adr/0003-audio-master-clock-and-bounded-queues.md)) |
| Network caching | 1000 ms | `src/libvlc-module.c:1894` | Network caching setting (Settings → Network) |
| Live and disc caching | 300 ms (`DEFAULT_PTS_DELAY`) | `include/vlc_config.h:68`, `src/libvlc-module.c:1869,1884` | Same network setting |
| Decoder threads | `avcodec-threads` = 0, meaning the CPU count | `modules/codec/avcodec/avcodec.c:143`, `video.c:541-545` | Settings → Advanced `decoder_threads`, default 0, meaning FFmpeg's "auto" (`shim/aether_shim.c:457-471`) |
| Threads with hardware decoding | Forced to 1 (`b_hardware_only`) | `modules/codec/avcodec/video.c:541` | No special case; the same setting applies |
| Late frames | `avcodec-hurry-up` (on by default) lets the decoder skip work for late frames | `modules/codec/avcodec/avcodec.c:113`, `video.c:500` | The presenter drops late frames at display time. The shim can skip the loop filter, but the engine never asks it to |
| Picture pool | `VOUT_MAX_PICTURES` (20), or reserved pictures + DPB size | `src/video_output/vout_internal.h:44`, `vout_wrapper.c:125-133` | Frame queue of 6 decoded frames, or 3 above 1080p (`crates/aether-engine/src/session.rs:577-578`) |
| Input FIFO limits | Reset above 400 MiB for unpaced input; otherwise blocks once about 10 s is buffered | See [VLC_ANALYSIS.md](VLC_ANALYSIS.md) | Byte and duration limits on each packet queue |

## Structural differences

* **Video output.** VLC's vout thread hands pictures to a display module
  (OpenGL, XVideo and others in 3.x). Aether Player uploads planes into wgpu
  textures and converts colour in a shader, on the same device as the UI
  ([ADR 0001](../adr/0001-rust-workspace-and-egui-on-wgpu.md)). Both avoid
  a CPU YUV→RGB conversion in the common case.
* **Repaint model.** VLC's Qt interface repaints on events. Aether Player's
  immediate-mode UI repaints on events, animations and presenter
  deadlines. Its idle CPU was measured at about 0 %
  ([PERFORMANCE.md](../PERFORMANCE.md)).
* **Degrading under load.** VLC can lower decoding work when it falls
  behind (hurry-up, skipping the loop filter). Aether Player cannot yet: when
  the CPU cannot keep up, it shows fewer frames.

## Comparison status

| Metric | VLC | Aether Player | mpv (stand-in) |
|---|---|---|---|
| Idle CPU and memory | not measured | measured (Xvfb) | n/a |
| 1080p H.264 playback | not measured | pending | pending |
| 2160p HEVC 10-bit playback | not measured | pending | pending |

Pending cases have a ready, silent harness (`benchmarks/run.sh`). They run
only on an otherwise idle machine, because heavy decoding would disturb
other playback and distort the numbers.
