<div align="center">

<img src="assets/icons/io.github.anascs12.Aether.svg" width="104" alt="Aether Player icon">

# Aether Player

**A fast, private desktop media player.**<br>
Written in Rust on FFmpeg and libass, with a GPU-rendered interface.<br>
For Linux, macOS and Windows.

[![CI](https://github.com/anascs12/aether-player/actions/workflows/ci.yml/badge.svg)](https://github.com/anascs12/aether-player/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/anascs12/aether-player?include_prereleases&label=release&color=0A84FF)](https://github.com/anascs12/aether-player/releases)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-6448EB)](LICENSE)
![Platforms: Linux, macOS, Windows](https://img.shields.io/badge/platforms-Linux%20%C2%B7%20macOS%20%C2%B7%20Windows-555)

[**Download**](https://github.com/anascs12/aether-player/releases) ·
[Features](#features) ·
[Build from source](#build-from-source) ·
[Documentation](#documentation)

<a href="docs/media/aether-player-tour.mp4">
  <img src="docs/images/tour-poster.jpg" width="860" alt="Aether Player playing the Sintel trailer. Click to watch a 20-second tour.">
</a>

<sub>▶ A 20-second tour, recorded from the real app. Footage: <i>Sintel</i> (2010) © Blender Foundation, CC BY 3.0.</sub>

</div>

> [!NOTE]
> **Pre-release (0.1.0).** Aether Player is developed, run and tested on
> **Linux** (Ubuntu 26.04, GNOME/Wayland, Intel graphics). The **macOS**
> (Apple Silicon) and **Windows** (x86-64) builds pass the automated tests
> in [CI](https://github.com/anascs12/aether-player/actions), but nobody has
> used the app on either yet. See [known issues](docs/KNOWN_ISSUES.md).

## Why Aether

* **It plays your files.** Anything FFmpeg decodes, with hardware decoding,
  exact seeking and fully styled ASS subtitles.
* **It stays out of the way.** A calm interface with floating controls
  that hide while you watch. Light or dark, eight accent colours.
* **It keeps to itself.** No telemetry, no accounts, no online lookups.
  History stays on your computer.
* **It is free.** GPL-3.0-or-later, built in the open.

## Screenshots

<table>
  <tr>
    <td width="50%"><img src="docs/images/effects.jpg" alt="Effects and Filters panel, Picture tab, over a video"></td>
    <td width="50%"><img src="docs/images/light.jpg" alt="Light theme with the playlist sidebar open"></td>
  </tr>
  <tr>
    <td align="center"><sub>Picture adjustments, live</sub></td>
    <td align="center"><sub>Light theme with the playlist</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/images/settings.jpg" alt="Settings, Appearance section"></td>
    <td width="50%"><img src="docs/images/shortcuts.jpg" alt="Settings, Keyboard Shortcuts section"></td>
  </tr>
  <tr>
    <td align="center"><sub>Appearance settings</sub></td>
    <td align="center"><sub>Every shortcut can be remapped</sub></td>
  </tr>
</table>

## Features

* **Plays what FFmpeg plays.** H.264, HEVC, AV1, VP9, MPEG-2/4, Theora;
  AAC, Opus, FLAC, Vorbis and more; in MP4, MKV, WebM, TS, AVI, MOV, Ogg…
  Also accepts HTTP(S), HLS, DASH and RTSP URLs (network streams are not
  yet tested).
* **Hardware decoding** with automatic fallback to software (VA-API
  verified on Linux).
* **Accurate playback.** Audio-master A/V sync, exact or keyframe seeking,
  frame stepping, 0.25×–4× speed with pitch correction, and A-B loop.
* **Subtitles.** SRT, ASS/SSA (full styling via libass), WebVTT and bitmap
  formats; external files load automatically. Adjustable delay, size,
  colour, outline, background and position. Subtitles move above the
  controls when the controls show.
* **Picture.** Aspect, crop, zoom, rotate/flip, deinterlace (bwdif),
  brightness/contrast/saturation/gamma/hue, 10-bit and BT.2020, basic
  HDR→SDR, and screenshots.
* **Audio.** Track switching, external audio files, delay, 10-band EQ with
  presets, balance, channel modes, ReplayGain, loudness normaliser, output
  device choice, and volume up to 150 %.
* **Library.** A local SQLite library of folders, with search, sort,
  recently played and *continue watching*; auto-play of the next episode;
  M3U/PLS playlists.
* **Interface.** Light, dark or system theme, accent colours, high
  contrast, UI scaling and reduced motion. Floating auto-hiding controls,
  a sidebar, fully remappable shortcuts, media information and a
  statistics overlay.
* **Desktop integration (Linux).** MPRIS (media keys, the GNOME media
  widget, `playerctl`) and a screensaver inhibited while video plays.
* **Private by default.** No telemetry, no accounts, no online lookups.
  History can be cleared from Settings → Privacy.

## Download

Builds are on the
[releases page](https://github.com/anascs12/aether-player/releases). They
are previews and are not signed.

| Platform | File | Needs |
|---|---|---|
| **Linux** x86-64 | `aether-<version>-linux-x86_64.tar.gz` | Ubuntu 26.04 or another distribution with FFmpeg 8 and libass (`sudo apt install ffmpeg`) |
| **macOS** Apple Silicon | `aether-<version>-macos-arm64.tar.gz` | `brew install ffmpeg libass`; a command-line binary, not an app bundle |
| **Windows** x86-64 | `aether-<version>-windows-x86_64.zip` | Windows 10 or 11; FFmpeg is included; subtitles without ASS styling |

Each archive has a README with the exact steps. Only the Linux build has
been used by a person so far; the macOS and Windows builds pass the
automated tests on GitHub's runners.

## Build from source

```sh
# 1. Toolchain and system libraries (Debian/Ubuntu)
sudo apt install build-essential pkg-config libavcodec-dev libavformat-dev \
  libavutil-dev libswscale-dev libswresample-dev libavfilter-dev \
  libass-dev libasound2-dev libva-dev
# (No root? scripts/bootstrap-linux-sysroot.sh builds a user-local header sysroot.)

# 2. Get the code, then build and run
git clone https://github.com/anascs12/aether-player.git
cd aether-player
cargo run --release -p aether-app -- path/to/video.mkv
```

The binary is `target/release/aether`. Run `aether --help` for options
and `aether --probe FILE` to print what the engine sees in a file.
macOS and Windows steps are in [docs/BUILD.md](docs/BUILD.md).

## Default shortcuts

| Key | Action | Key | Action |
|---|---|---|---|
| Space | Play/pause | F | Fullscreen |
| ← / → | Seek 5 s | Shift+← / → | Seek 30 s |
| ↑ / ↓ | Volume | M | Mute |
| [ / ] / Backspace | Slower / faster / normal | . | Next frame |
| S / A | Cycle subtitles / audio | G / H, J / K | Subtitle / audio delay −/+ |
| N / P | Next / previous item | L | A-B loop |
| Ctrl+O | Open file | Ctrl+L | Open stream |
| Ctrl+, | Settings | Ctrl+E | Effects |

On macOS, Ctrl is ⌘. Every shortcut can be changed in Settings → Shortcuts.

## How it is built

Aether's design was informed by a source-level study of VLC 3.0.24
([docs/rea/](docs/rea/VLC_ANALYSIS.md)). It shares no code with VLC.

| Path | Contents |
|---|---|
| `crates/aether-core` | Backend-free model: time, clocks, state machine, protocol, playlists, settings, key map |
| `crates/aether-ffmpeg` | The FFmpeg/libass boundary: a C shim plus a safe Rust API (the only `unsafe` code) |
| `crates/aether-audio` | cpal output, lock-free ring, audio master clock, DSP |
| `crates/aether-engine` | Playback engine: control, demux, decode threads, presenter, subtitles |
| `crates/aether-renderer` | wgpu video rendering (YUV→RGB, tone map, geometry) |
| `crates/aether-library` | SQLite media library and history |
| `crates/aether-ui` | egui interface, design tokens, desktop integration |
| `crates/aether-app` | The `aether` binary: CLI, paths, logging |
| `docs/` | Architecture, analysis, ADRs, reports |
| `scripts/` | Sysroot bootstrap, test-media generator, third-party license bundler |
| `benchmarks/` | Silent CPU/memory harness (`run.sh`) |
| `packaging/` | Linux, macOS and Windows packaging; desktop entry and AppStream metadata |
| `.github/workflows/` | CI on Linux, macOS and Windows, and the release workflow |
| `fuzz/` | cargo-fuzz targets for the parsers |

## Documentation

* [Architecture](docs/ARCHITECTURE.md) and [decision records](docs/adr/)
* [VLC analysis](docs/rea/VLC_ANALYSIS.md) and
  [feature parity](docs/rea/FEATURE_PARITY.md)
* [Design system](docs/DESIGN_SYSTEM.md)
* [Build](docs/BUILD.md), [test report](docs/TEST_REPORT.md) and
  [performance](docs/PERFORMANCE.md)
* [Security](docs/SECURITY.md), [licenses](docs/LICENSES.md) and
  [known issues](docs/KNOWN_ISSUES.md)
* [Roadmap](ROADMAP.md), [tasks](TASKS.md) and [changelog](CHANGELOG.md)

## License and credits

Aether Player is GPL-3.0-or-later. See [LICENSE](LICENSE). Third-party
licenses are listed in [docs/LICENSES.md](docs/LICENSES.md).

The screenshots and the tour show *Sintel* (2010),
© Blender Foundation, [durian.blender.org](https://durian.blender.org),
under [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/). The tour
was made with the [brag](https://github.com/latent-spaces/brag) skill; its
music is synthesized, not sampled.

> Aether Player is an independent project. It is not affiliated with,
> endorsed by or derived from the code of VideoLAN or the VLC media
> player. "VLC" is a trademark of VideoLAN and is used here only to
> describe what was studied.
