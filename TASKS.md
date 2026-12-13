# Tasks

Concrete work items, roughly in priority order. Larger themes are in
[ROADMAP.md](ROADMAP.md). Check an item off in the change that completes
it.

## Before a first public release

- [ ] Measure CPU, memory and startup on a real display. The figures in
      [docs/PERFORMANCE.md](docs/PERFORMANCE.md) were taken under Xvfb.
- [x] Push to GitHub and get `.github/workflows/ci.yml` green on Linux,
      macOS and Windows (2026-12-13).
- [x] Run `cargo audit` (in CI; recorded in
      [docs/TEST_REPORT.md](docs/TEST_REPORT.md)).
- [x] Replace the "VLC" working name ([KNOWN_ISSUES](docs/KNOWN_ISSUES.md#naming)).

## Testing gaps

- [ ] An automated test for an external audio track (`Command::AddAudio`).
- [ ] A ReplayGain end-to-end test, with a tagged fixture and a measured
      level.
- [ ] PGS and VobSub fixtures for bitmap subtitles.
- [ ] Network streams: serve HLS and DASH fixtures from a local HTTP
      server in a test.
- [ ] A screen-reader pass with Orca.
- [ ] A fuzz target for subtitle charset guessing (`guess_charenc`).

## Engine

- [ ] Replace the 5 ms sleeps in `crates/aether-engine/src/demux.rs` with
      condition-variable waits.
- [ ] Clock recovery for live sources (resampling against the sender
      clock).
- [ ] Honour the chroma location (`AVFrame.chroma_location`) in the
      shader.
- [ ] Screenshots that apply rotation, flip, crop and the picture
      adjustments.

## Interface

- [ ] Single-instance mode, with D-Bus activation on Linux.
- [ ] Read the OS reduce-motion preference where the platform exposes it.
- [ ] Localization: extract the strings and pick a format (Fluent or gettext).

## Platforms

- [x] First macOS build (CI).
- [ ] First interactive use on macOS, then an app bundle
      ([packaging/macos/README.md](packaging/macos/README.md)).
- [x] First Windows build: cross-compiled with `scripts/cross-windows.sh`.
- [ ] First Windows run, then libass in the Windows package
      ([packaging/windows/README.md](packaging/windows/README.md)).
- [ ] Now Playing and SMTC media controls; sleep assertions.
