# Roadmap

Direction, not promises. Day-to-day work items are in [TASKS.md](TASKS.md),
and current gaps in [docs/KNOWN_ISSUES.md](docs/KNOWN_ISSUES.md).

## 0.1: Linux preview (in progress)

Everything in the [changelog](CHANGELOG.md) under "Unreleased". To finish:

* Measure performance on real hardware, not under Xvfb
  ([PERFORMANCE](docs/PERFORMANCE.md)).
* Run CI on GitHub and fix whatever the first run reveals.

## 0.2: macOS and Windows

* Build on both platforms and fix compile and runtime problems.
* Packaging: a signed and notarised `.app`/`.dmg`, and a signed MSI/MSIX
  (see `packaging/*/README.md`).
* System media controls: `MPNowPlayingInfoCenter` and
  `MPRemoteCommandCenter` on macOS, `SystemMediaTransportControls` on
  Windows.
* Keeping the display awake: an IOPM assertion on macOS,
  `SetThreadExecutionState` on Windows.
* Read the OS reduce-motion and high-contrast settings.

## 0.3: Robustness

* Test network streams (HLS, DASH, RTSP) against local test servers.
  Correct live-source clock drift.
* Replace polling sleeps with condition variables.
* Single-instance mode: files opened from the file manager are queued in
  the running window.
* Screen-reader audit with Orca, VoiceOver and Narrator.
* A localization framework and the first translations.

## Later

* Run FFmpeg/libass parsing in a sandboxed helper process
  ([SECURITY](docs/SECURITY.md)).
* Better HDR: use mastering metadata, and HDR output where the OS
  supports it.
* Correct chroma siting.
* Screenshots that apply the on-screen transforms.
* XSPF playlists, bookmarks, CEA-608/708 captions, audio pass-through and
  360° video.

## Not planned

Optical-disc menus, capture devices, transcoding, stream output,
network-exposed remote control, Lua extensions and online lookups.
[rea/FEATURE_PARITY.md](docs/rea/FEATURE_PARITY.md) gives the reasons.
