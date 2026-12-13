# ADR 0001: A Rust workspace with an egui interface on wgpu

* Status: accepted
* Date: 2026-12-13

## Context

The brief asks for a production-grade, cross-platform desktop media player
(macOS, Windows, Ubuntu), written mainly in Rust, with a GPU-rendered,
macOS-inspired interface. It must not embed libVLC.

A media player has two hard real-time paths: audio output, and putting
video frames on screen at the right moment. It also has a lot of ordinary
UI (settings, library, playlists). The UI toolkit must therefore:

* draw decoded video frames as GPU textures, converting YUV to RGB in a
  shader on the same device as the UI, so frames are not copied back and
  forth;
* repaint on demand, so the app sits idle when nothing changes;
* run on all three platforms from one codebase;
* support accessibility.

## Decision

* **A Cargo workspace of eight crates** with strict layering (see
  [ARCHITECTURE.md](../ARCHITECTURE.md)). `aether-core` holds the model and
  has no platform dependencies. Only `aether-ffmpeg` contains `unsafe` code,
  and only `aether-ui` depends on the windowing toolkit.
* **egui 0.38 / eframe on the wgpu backend** for the interface. The video
  renderer (`aether-renderer`) is a wgpu pipeline registered as an egui
  paint callback, so video and UI share one device and one frame.
* **AccessKit** (eframe feature `accesskit`) for screen readers.
* The design language is our own token set
  ([DESIGN_SYSTEM.md](../DESIGN_SYSTEM.md)), not a native widget set.

## Alternatives considered

* **A native toolkit per platform** (AppKit, WinUI, GTK). Native look,
  but three UIs to build and keep in sync, each with its own way to show a
  GPU video surface. Too costly for one codebase.
* **Qt (through bindings).** Mature and accessible, but C++ binding
  layers and Qt's own deployment would dominate the project.
* **A web view (Tauri and similar).** Getting video frames into a web view
  efficiently is the hard part: you either decode in the browser (losing
  FFmpeg's format coverage) or copy frames across a boundary.
* **Other Rust GUI toolkits** (iced, Slint). Viable. egui was chosen
  because its immediate-mode model suits a player whose UI mirrors fast
  engine state (position, buffering, statistics), and because eframe
  exposes the wgpu device for custom rendering.

## Consequences

* egui widgets look like egui. The macOS feel comes from tokens, custom
  painting and layout, not from native controls. Some platform details are
  missing, such as backdrop blur and the OS reduce-motion setting (see
  [KNOWN_ISSUES](../KNOWN_ISSUES.md)).
* Immediate mode redraws the whole UI each frame. The app keeps this
  cheap by repainting only on events, animations and presenter deadlines,
  never in a constant loop.
* wgpu picks Vulkan, Metal or DX12 per platform. Only Vulkan (Mesa) has
  been exercised.
