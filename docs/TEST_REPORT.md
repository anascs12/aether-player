# Test report

Results from the latest full run, with environment and method. Update this
page whenever the suite is run in full. Nothing has run on macOS or
Windows yet, apart from the CI attempts below.

* **Date:** 2026-12-13
* **Machine:** Ubuntu 26.04, Linux 7.0.0-48; Intel i7-8665U, UHD 620
  (Mesa 26.2.4, Vulkan); Rust 1.100.1; FFmpeg 8.0.1; libass 0.17.4
* **Fixtures:** 33 synthetic files from `scripts/gen-fixtures.sh`

## Static checks

| Check | Result |
|---|---|
| `cargo fmt --all --check` | Pass |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | Pass, no warnings |
| The same with `--features aether-app/dev-automation` | Pass, no warnings |
| `cargo audit` | Not installed here; passes in CI (437 crates, no advisories) |

## Automated tests: `cargo test --workspace --locked`

**115 passed, 0 failed, 0 ignored.**

| Crate / target | Tests | Result |
|---|---:|---|
| `aether-app` (unit) | 2 | Pass |
| `aether-audio` (unit; opens the default device muted) | 12 | Pass |
| `aether-core` (unit) | 47 | Pass |
| `aether-engine` (unit) | 13 | Pass |
| `aether-engine` `tests/playback.rs` | 11 | Pass |
| `aether-ffmpeg` (unit) | 3 | Pass |
| `aether-ffmpeg` `tests/decode.rs` | 10 | Pass |
| `aether-library` (unit) | 3 | Pass |
| `aether-renderer` (unit) | 5 | Pass |
| `aether-renderer` `tests/gpu.rs` | 2 | Pass |
| `aether-ui` (unit) | 7 | Pass |

The integration tests skip themselves when a fixture, a GPU or a sound
card is missing, and a skipped test still counts as passed. They were
therefore re-run with `--nocapture` to confirm that **none skipped**:

* The GPU tests ran on the real adapter ("Intel(R) UHD Graphics 620",
  Vulkan, Mesa 26.2.4).
* `hardware_decoding_falls_back_cleanly` used VA-API
  (`HardwareDecoding(Some("vaapi"))`).
* All 11 playback tests found their fixtures.

FFmpeg printed expected warnings from the negative tests (truncated MP4:
"moov atom not found") and one from the deinterlace test ("Changing video
frame properties on the fly is not supported by all filters"). The tests
assert the outcome, not the absence of these messages.

New today:

* `deinterlaces_flagged_frames`: with deinterlacing off, every frame of an
  interlaced fixture stays flagged as interlaced; with Auto (bwdif), none
  does.
* `display_names` (extended) and `locations_shown_on_screen_hide_credentials`
  guard against showing `user:password@` from URLs.
* `window_size_is_validated`, `uris_round_trip_and_hide_credentials` and
  `position_alone_is_not_a_change` (MPRIS change detection).

### Under CPU load

The playback tests were also run as 4 parallel copies (4 test threads
each, `nice -n 10`) on the 8-thread laptop, a few rounds at a time. That
found three timing bugs that a quiet run hides. Before the fixes, about 5
of 12 copies failed; after them, 24 of 24 passed.

* An audio underrun was treated as a dead device: the output was reopened
  and playback re-seeked, so the picture jumped back a fraction of a
  second (`plays_video_and_audio_to_the_end` saw frames out of order).
  Underruns are now left to cpal, which recovers from them itself.
* A device callback that popped audio just before a seek's flush could
  publish its timing just after it. For one tick the position read close
  to 0 (`switches_audio_tracks_and_ab_loops` saw 0.01 s inside a 1–1.5 s
  loop). Timing for flushed audio is now ignored
  (`timing_of_flushed_audio_is_ignored`).
* The demuxer could start before the auto-selected subtitle track was
  known and discard its first packets, so the first line never appeared
  (`subtitles_show_while_presenting_frames`). The selection is now set
  before the demuxer starts.

### Windows cross-compile

`scripts/cross-windows.sh` (llvm-mingw 20261202, Rust target
`x86_64-pc-windows-gnullvm`, BtbN FFmpeg n8.1.4) built a release
`aether.exe` with no warnings. Its imports are system DLLs, the Universal
CRT and the bundled FFmpeg DLLs, with no MinGW runtime DLLs. Nothing was
run: there is no Windows machine or Wine here.

## GitHub CI

First run, 2026-12-13, on commit `75d2136`
([CI run 49045588546](https://github.com/anascs12/aether-player/actions/runs/49045588546)):

| Job | Result |
|---|---|
| Linux (Ubuntu 26.04 container): fmt, clippy, tests, metadata, licenses | Pass |
| Dependency audit (`cargo audit`) | Pass |
| Fuzz smoke test | Fail: `media_source` found a round-trip bug in long `file://` URIs (fixed since) |
| Windows (windows-2022, MSVC) | Fail at link: the shim's functions were declared as DLL imports (fixed since) |
| macOS | Not started: GitHub no longer offers the `macos-14` image (now `macos-latest`) |

Second run, on commit `c687037`
([CI run 49093451072](https://github.com/anascs12/aether-player/actions/runs/49093451072)):

| Job | Result |
|---|---|
| Linux, dependency audit | Pass |
| Fuzz smoke test (5 targets, 60 s each) | Pass |
| macOS (`macos-latest`, image macos-26-arm64, Homebrew FFmpeg) | **First macOS build.** Build, all tests and the release binary pass. Skipped tests could not be told apart from passes in that log; two fixtures (Theora, Vorbis) were not generated because Homebrew's FFmpeg lacks those encoders |
| Windows (windows-2022, MSVC) | Builds and links. One test failed: `uris_round_trip_and_hide_credentials` used a Unix path, which is not absolute on Windows (test fixed; `file:///C:/…` now keeps the drive colon). The remaining crates did not run because cargo stopped at the first failure; CI now uses `--no-fail-fast` |

Third run, on commit `ee3555c`
([CI run 49094978336](https://github.com/anascs12/aether-player/actions/runs/49094978336)):
**all five jobs pass.** The macOS and Windows test steps now print which
integration tests skipped themselves.

| Job | Tests | Skipped | Notes |
|---|---|---|---|
| Linux (Ubuntu 26.04 container) | 115 passed | (not listed) | Also fmt, clippy, desktop and AppStream validation, license bundle |
| macOS (macos-26-arm64) | 115 passed, 0 failed | none | GPU tests on Metal ("Apple Paravirtual device"); VideoToolbox hardware decoding used |
| Windows (windows-2022, MSVC) | 114 passed, 0 failed | 2 audio-device tests (no sound card); the libass render check (no libass) | GPU tests on Direct3D 12 with Microsoft Basic Render Driver (software); no hardware decoder, so the software fallback ran. One test is Unix-only |
| Fuzz smoke test | 5 targets × 60 s | | No crashes |
| Dependency audit | 437 crates, 1641 advisories | | No vulnerabilities |

CI uploads `aether-macos-arm64-binary` (a bare binary, 8 MB) and
`aether-windows-x86_64` (a zip, 90 MB). They are kept for 90 days.

Nothing has been run interactively on macOS or Windows; these are CI test
results only.

## Fuzzing

The machine has no nightly toolchain or `cargo-fuzz`, so the five targets in
`fuzz/` were built on stable and run with libFuzzer **without
coverage instrumentation**. That is closer to random testing than to real
coverage-guided fuzzing. The CI job uses nightly and cargo-fuzz.

| Target | Time | Executions | Result |
|---|---:|---:|---|
| `media_source` | 30 s | 15.5 M | No crash |
| `playlist` | 30 s | 2.37 M | No crash |
| `settings` | 30 s | 91,947 | No crash |
| `chord` | 30 s | 6.04 M | No crash |
| `names` | 30 s | 2.54 M | No crash, after a fix to the harness |
| `media_source`, re-run after adding the `location_for_display` check | 31 s | 6.59 M | No crash |

The `names` harness first reported a "crash" on input `-1`: `parse_clock`
returns a negative time. That is intended (a unit test accepts `-0:05`),
so the harness's assumption was wrong and was corrected.

## Manual and scripted checks

| Area | How | Result |
|---|---|---|
| MPRIS 2.2 | `busctl --user` against the running app | Pass for: `PlaybackStatus`; `Metadata` (length, track id, title, percent-encoded `file://` URL); `Position`; `Identity` "Aether Player"; `DesktopEntry`; `Pause`; `PlayPause`; `SetPosition` (including ignoring a stale track id); `Seek` ±; `Volume`; `CanGoNext`/`CanSeek`/`CanPause`; `Quit` |
| Screensaver inhibition | `org.gnome.SessionManager.IsInhibited 8` | Inhibited while playing video; released on pause; inhibited again on resume |
| Settings persistence | Read `settings.toml` after use | Window size and the new General keys written |
| Layout | Xvfb snapshots (`dev-automation`) | Preferences, subtitle preferences, equaliser, media information, light welcome screen, subtitles lifted above the HUD, windows kept below the menu bar, "Aether Player" branding |
| Packaging | `packaging/linux/package.sh` | Tarball built; checksum verifies. `desktop-file-validate` passes. `appstreamcli validate` passes with the missing-homepage check reported as info (there is no homepage yet) |
| License bundle | `scripts/third-party-licenses.py` | 291 crates, license text found for every one |

## Not tested

Listed in full in [KNOWN_ISSUES.md](KNOWN_ISSUES.md):

* network streams;
* external audio files;
* ReplayGain end-to-end;
* bitmap subtitle fixtures;
* screen readers;
* X11 on real hardware;
* NVIDIA and AMD GPUs;
* macOS and Windows.
