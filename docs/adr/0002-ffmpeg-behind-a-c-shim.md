# ADR 0002: FFmpeg behind a narrow C shim

* Status: accepted
* Date: 2026-12-13

## Context

Aether Player needs demuxing, decoding (software and hardware), resampling,
audio and video filters and subtitle decoding for practically every common
format. VLC gets this from its own module system, with FFmpeg as one
provider among many (see [rea/VLC_ANALYSIS.md](../rea/VLC_ANALYSIS.md)).
Re-implementing codecs is out of scope, and libVLC may not be used.

FFmpeg is the obvious engine. Its C API, however:

* exposes large structs (`AVFormatContext`, `AVCodecContext`, `AVFrame`)
  whose layout and fields change between major versions;
* has ownership rules (`av_packet_unref`, `avcodec_free_context`, the
  `opaque` and `get_format` callbacks) that are easy to break from FFI;
* is the main source of memory-safety risk in a player, because it parses
  untrusted input.

Bindings generated over the whole API (bindgen) would spread `unsafe` and
FFmpeg struct layouts across the Rust code, and tie the build to one
FFmpeg major version.

## Decision

All FFmpeg and libass access goes through one C file,
`crates/aether-ffmpeg/shim/aether_shim.c` (about 1,200 lines). Its header,
`aether_shim.h`, is a small ABI made only of opaque handles and plain
structs that we define. On top of that, `crates/aether-ffmpeg/src/lib.rs`
offers a safe Rust API (`Input`, `Decoder`, `Frame`, `Resampler`, filter
graphs, `SubtitleDecoder`, the libass renderer).

* `sys.rs` declares the shim's functions by hand, with no bindgen.
* Every `unsafe` block carries a `// SAFETY:` comment, enforced by clippy's
  `undocumented_unsafe_blocks` lint at workspace level.
* No other crate uses `unsafe`. The audio ring buffer is built from
  atomics alone.
* The shim is compiled by `build.rs` with `cc`. Include paths come from
  `pkg-config`, which on machines without root can point at the user
  sysroot from `scripts/bootstrap-linux-sysroot.sh`.

## Consequences

* An FFmpeg upgrade touches only the shim. The Rust side sees the same ABI.
  `build.rs` accepts FFmpeg 7 or newer (libavcodec ≥ 61.3), but only
  FFmpeg 8.0.1 (libavcodec 62) has been built and tested.
* Unsafe code is concentrated where it can be reviewed in one place, and
  parsers are fuzzed (`fuzz/`).
* Each new FFmpeg feature needs a shim function plus a safe wrapper. That
  is deliberate friction.
* The shim is still C and can contain memory bugs that no Rust tooling
  will catch. That argues for keeping it small and reviewing every change
  to it with care. Its pointer-lifetime contract is documented at the top
  of `src/lib.rs`.
