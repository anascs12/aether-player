# Changelog

All notable changes are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions
follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

Nothing yet.

## [0.1.0] - 2026-12-13

First public version, published as a pre-release. Used on Linux. macOS and Windows build and pass the automated tests in
CI, but the app has not been used on them
([KNOWN_ISSUES](docs/KNOWN_ISSUES.md)).

### Added

* **Engine.** An FFmpeg-based playback engine behind a C shim:
  * demux, decode and audio threads per session, with seek serials;
  * the audio device as master clock, with a system-clock fallback;
  * bounded packet and frame queues with backpressure;
  * exact and keyframe seeking, frame stepping, 0.25×–4× speed with
    optional pitch correction, and A-B loops;
  * hardware decoding (VA-API verified) with automatic software fallback.
* **Video.** A wgpu renderer:
  * 8- and 10-bit planar and semi-planar YUV;
  * BT.601, BT.709 and BT.2020 matrices, limited and full range;
  * basic PQ/HLG → SDR tone mapping;
  * aspect, crop, zoom, rotation and flip (honouring stream metadata);
  * brightness, contrast, saturation, gamma and hue;
  * bwdif deinterlacing.
* **Audio.**
  * Output through cpal, with device selection.
  * A lock-free SPSC ring.
  * A 10-band equaliser with presets, balance, channel modes, a loudness
    normaliser and ReplayGain.
  * Volume up to 150 %, track switching and external audio files.
* **Subtitles.**
  * Embedded and external text subtitles rendered with libass, plus
    bitmap subtitles.
  * Delay, size, colour, outline, background and position settings.
  * Encoding fallback for legacy files.
  * Subtitles slide above the controls while the controls show.
* **Interface.** An egui interface following a macOS-inspired design
  system ([DESIGN_SYSTEM](docs/DESIGN_SYSTEM.md)):
  * light, dark and system themes; eight accents; high contrast; UI
    scaling; reduced motion;
  * auto-hiding HUD, sidebar (playlist, library, recent), menus and context
    menu;
  * Settings, Effects, Media Information and statistics;
  * remappable shortcuts with conflict detection;
  * toasts and an OSD.
* **Library.** A SQLite library of folders, with search and sort, recently
  played, resume positions, *continue watching* and next-episode
  auto-play. M3U/M3U8/PLS import and export.
* **Linux desktop integration.**
  * MPRIS 2.2 (media keys, the GNOME media widget, `playerctl`).
  * A screensaver inhibitor while video plays.
  * The window size is remembered.
  * A `.desktop` file, AppStream metadata, an icon and a tarball packager.
* **Tooling.**
  * Unit and integration tests with synthetic fixtures
    (`scripts/gen-fixtures.sh`).
  * Five cargo-fuzz targets for our own parsers.
  * A CI workflow and a release-artifact workflow, neither run on GitHub
    yet.
  * A third-party license bundler.
* **Documentation.**
  * A reverse-engineering study of VLC 3.0.24 (`docs/rea/`).
  * Architecture, ADRs, build, security, licences, design system, feature
    matrices, known issues, test report and performance notes.

### Fixed

These were found during development, before any release:

* An audio underrun under CPU load no longer reopens the device and
  re-seeks, which made the picture jump back.
* The position no longer reads close to zero for a moment after a seek or
  an A-B loop jump.
* The first subtitle line is no longer lost when the machine is busy at
  startup.
* A long local path is accepted again as a `file://` URI. Its
  percent-encoded form could exceed the length limit; found by fuzzing in
  CI.
* `file://` URIs keep a Windows drive colon literal (`file:///C:/…`).
* The Windows (MSVC) build links: the C shim's functions are no longer
  declared as DLL imports.

### Security

* No telemetry and no network lookups.
* URLs are validated, and credentials are stripped from URLs shown or
  published over MPRIS.
* `unsafe` code is confined to `aether-ffmpeg`, and every block is
  documented.

[Unreleased]: https://github.com/anascs12/aether-player/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/anascs12/aether-player/releases/tag/v0.1.0
