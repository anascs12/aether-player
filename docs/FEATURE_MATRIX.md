# Feature matrix by platform

What works where, and which system backend provides it. For the comparison
with VLC, see [rea/FEATURE_PARITY.md](rea/FEATURE_PARITY.md).

Legend:

* ✅ verified on that platform, by automated tests or by running the app;
* 🟡 partial or unverified (see the note);
* ⬜ code exists but has never been built on that platform;
* ❌ not implemented.

**macOS and Windows build and pass the automated tests in CI, but the app
has never been used on them**, so every cell in those columns is at best
⬜.

## Platform backends

| Concern | Linux | macOS | Windows |
|---|---|---|---|
| Window and input | winit: Wayland ✅, X11 🟡 (Xvfb only) | winit (AppKit) ⬜ | winit (Win32) ⬜ |
| GPU rendering | wgpu → Vulkan ✅ (Mesa, Intel) | wgpu → Metal ⬜ | wgpu → DX12 / Vulkan ⬜ |
| Audio output | cpal → ALSA ✅ | cpal → CoreAudio ⬜ | cpal → WASAPI ⬜ |
| Hardware decoding | VA-API ✅ (Intel); CUDA ⬜ | VideoToolbox ⬜ | D3D11VA / DXVA2 ⬜ |
| File dialogs | rfd 🟡 (no automated test) | rfd → NSOpenPanel (main thread) ⬜ | rfd → IFileDialog ⬜ |
| Settings and data paths | `~/.config/aether`, `~/.local/share/aether` ✅ | `~/Library/Application Support/…` ⬜ | `%APPDATA%\…` ⬜ |
| Accessibility | AccessKit → AT-SPI 🟡 (not tested with Orca) | AccessKit → NSAccessibility ⬜ | AccessKit → UIA ⬜ |
| Media keys and system controls | MPRIS ✅ | ❌ | ❌ |
| Keep the screen on | `org.freedesktop.ScreenSaver` ✅ (GNOME) | ❌ | ❌ |
| Packaging | tarball + `.desktop` + AppStream (`packaging/linux`) ✅ | ❌ ([notes](../packaging/macos/README.md)) | ❌ ([notes](../packaging/windows/README.md)) |

## Features

Platform-independent features (decoding, sync, subtitles, filters, library
and UI) share one code path. Where Linux shows ✅, macOS and Windows are ⬜
until someone builds them there.

| Area | Linux | How it was verified on Linux |
|---|---|---|
| Local playback (video and audio) to the end | ✅ | `plays_video_and_audio_to_the_end`, `audio_only_plays_to_the_end` |
| Exact seeking and frame stepping | ✅ | `exact_seek_and_frame_step_while_paused` |
| Audio-track switching, A-B loop | ✅ | `switches_audio_tracks_and_ab_loops` |
| Embedded and external subtitles (libass) | ✅ | Four subtitle tests in `aether-engine/tests/playback.rs`, plus snapshots |
| Deinterlacing | ✅ | `deinterlaces_flagged_frames` |
| Hardware decoding with software fallback | ✅ | `hardware_decoding_falls_back_cleanly`, plus manual VA-API runs |
| Error reporting for bad input | ✅ | `reports_errors_for_bad_input` |
| YUV → RGB, bit depths, colour matrices | ✅ | `renders_every_layout_with_correct_colours`, `rotation_flip_and_adjustments` (`aether-renderer/tests/gpu.rs`; skipped without an adapter) |
| Geometry: aspect, crop, zoom, rotation | ✅ | Unit tests in `aether-renderer/src/geometry.rs` |
| EQ, balance, normaliser, ring buffer | ✅ | Unit tests in `aether-audio` |
| Playlists (M3U/PLS), settings, key map, file-name heuristics | ✅ | Unit tests in `aether-core`, plus fuzzing |
| Library, history, resume | ✅ | `aether-library` tests, plus manual use |
| Theme, contrast, layout | ✅ | `theme` contrast tests, plus Xvfb snapshots |
| MPRIS | ✅ | Manual `busctl` session (see [TEST_REPORT](TEST_REPORT.md)) |
| Network streams | 🟡 | Not tested |
| External audio file, ReplayGain end-to-end, bitmap subtitles | 🟡 | Implemented; no test yet |

The full test list and results are in [TEST_REPORT.md](TEST_REPORT.md).
