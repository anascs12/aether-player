# Known issues

What is missing, unverified or known to be imperfect in Aether Player 0.1.0.
Every item here is real and current. When you fix one, delete it in the
same change.

## Platforms

* **Only Linux has been used interactively.** The development machine
  runs Ubuntu 26.04 (GNOME on Wayland) with Intel UHD 620 graphics and
  Mesa 26.2.
* **macOS and Windows are tested by CI only.** On GitHub's runners both
  build and pass the test suite (2026-12-13; see
  [TEST_REPORT](TEST_REPORT.md#github-ci)). Nobody has opened the window,
  used file dialogs or listened to audio there. The Windows runner has no
  sound card and only a software GPU.
* **Windows builds have no libass.** The CI job and
  `scripts/cross-windows.sh` use BtbN's FFmpeg, which has no libass, so
  subtitles show as plain text without ASS/SSA styling.
* **No NVIDIA or AMD testing.** Hardware decoding was verified only with
  VA-API on Intel.
* **X11 is only tested under Xvfb**, which renders in software (Mesa
  llvmpipe).
* **MSRV.** `rust-version = "1.95"` is declared, but only Rust 1.100.1 has
  been used.

## Playback

* **Network streams are untested.** HTTP(S), HLS, DASH and RTSP URLs are
  accepted and handed to FFmpeg, but no stream has been played in a test.
* **Live sources and clock drift.** The audio device clock is the master.
  For a live stream whose sender clock differs from the sound card's, the
  buffer slowly grows or drains; there is no resampling against the source
  clock as VLC does (see [rea/PLAYBACK_PIPELINE.md](rea/PLAYBACK_PIPELINE.md)).
* **Polling in the demux thread.** At end of file and under backpressure it
  sleeps for 5 ms and checks again (`crates/aether-engine/src/demux.rs`),
  instead of waiting on a condition variable. The cost is small but nonzero.
* **Speed changes add latency.** Pitch-preserving speed uses FFmpeg's
  `atempo` filter, which buffers internally, so a speed change is heard
  slightly late. The delay has not been measured.
* **External audio files** (Audio → Add Audio Track) have no automated
  test.
* **ReplayGain**: tag parsing has unit tests; the end-to-end gain has not
  been measured.

## Video

* **HDR → SDR is basic**: a fixed extended Reinhard curve, with reference
  white 203 cd/m² and an assumed 1000 cd/m² peak. It ignores
  mastering-display and content-light metadata. There is no HDR output.
* **Chroma siting is assumed to be centred** for 4:2:0 content. Left-sited
  material (most H.264/HEVC) is therefore off by half a chroma sample, which
  shows only on sharp colour edges.
* **Screenshots** are taken from the decoded frame at its display aspect
  ratio. They ignore rotation, flip, crop, zoom and picture adjustments, and
  do not include subtitles.

## Subtitles

* **Text encoding detection is a heuristic.** With the encoding on
  "auto", valid UTF-8 (with or without a BOM) and UTF-16 with a BOM are
  recognised; anything else is read as Windows-1252
  (`crates/aether-engine/src/subs.rs`, `guess_charenc`). A legacy file in
  another code page, such as Cyrillic or Arabic, shows the wrong characters
  until its encoding is chosen in Settings → Subtitles.

## Interface

* **English only.** All strings are in the source; there is no
  localization framework yet.
* **"Reduce motion: System"** cannot read the OS setting (winit exposes no
  API for it). It honours the `AETHER_REDUCE_MOTION` environment variable;
  otherwise it animates.
* **No translucent backdrop blur.** The macOS-inspired panels use solid
  fills with transparency; egui has no background blur.
* **Screen reader support is unverified.** Widgets expose names and roles
  through AccessKit (AT-SPI on Linux), but nobody has tested with Orca,
  VoiceOver or Narrator.
* **No single-instance mode.** Opening a file from the file manager starts
  a new window rather than queuing the file in the running one.

## Desktop integration

* **System media controls and the sleep inhibitor are Linux-only** (MPRIS
  and `org.freedesktop.ScreenSaver`). On macOS and Windows these settings
  are present but do nothing.
* The screensaver inhibitor needs a session that implements
  `org.freedesktop.ScreenSaver` (GNOME and KDE do). It was verified on
  GNOME only.

## Security

* **No sandbox.** FFmpeg and libass parse untrusted media in the main
  process. See [SECURITY.md](SECURITY.md).

## Naming

The project is called Aether Player. An earlier working name using "VLC"
was dropped before publication because "VLC" is VideoLAN's trademark. Do
not ship builds or forks under a name containing "VLC", and do not suggest
that VideoLAN endorses the project
([rea/LICENSE_ANALYSIS.md](rea/LICENSE_ANALYSIS.md)). No trademark search
has been made for "Aether Player" itself.
