# Aether Player: notes for Claude

A desktop media player in Rust (FFmpeg + libass, egui on wgpu). The product
name is **Aether Player** (binary `aether`, app id `io.github.anascs12.Aether`). The
crates keep their original `aether-*` names; do not rename them.

Start with [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md). Open work is in
[TASKS.md](TASKS.md) and known gaps are in
[docs/KNOWN_ISSUES.md](docs/KNOWN_ISSUES.md).

## Commands

```sh
cargo build -p aether-app                      # debug binary: target/debug/aether
cargo test --workspace                         # needs scripts/gen-fixtures.sh run once
cargo clippy --workspace --all-targets --features aether-app/dev-automation -- -D warnings
cargo fmt --all
```

* FFmpeg headers come from a user sysroot. `.cargo/config.toml` (git-ignored)
  sets `PKG_CONFIG_PATH`; recreate it with
  `scripts/bootstrap-linux-sysroot.sh`.
* Visual checks: build with `--features aether-app/dev-automation`, then run
  with `env -u WAYLAND_DISPLAY AETHER_SCRIPT=script.txt
  AETHER_SNAPSHOT_DIR=dir xvfb-run -a target/debug/aether --config-dir DIR`.
  The commands are listed in `crates/aether-ui/src/automation.rs`.
  **Always unset `WAYLAND_DISPLAY`**: the user's session sets it, and winit
  prefers Wayland, so without it the window opens on the user's real
  desktop instead of Xvfb.
* `target/` grows past 8 GB. `cargo clean` is safe whenever space matters.

## Rules

* **Never make sound on the user's machine.** Test and benchmark runs must
  be silent:
  * use clips without audio (`ffmpeg -i in -map 0:v -c copy out`);
  * or a config dir with `[audio] muted = true` and `volume = 0.0`;
  * run mpv with `--no-audio --ao=null`.

  Engine tests already open the device muted.
* **Never kill processes by name** (`pkill -x mpv`, `pkill -f …`). The user
  runs mpv and other players. Stop only PIDs you started yourself.
* Avoid long, heavy CPU work (4K software decoding, full release builds)
  while the user is watching something. Use `nice -n 19` for builds.
* No fake features, placeholder UI, invented numbers or untested "works on"
  claims. Docs say "untested" when that is the truth. macOS and Windows
  build and pass the test suite in GitHub CI only; nobody has used the
  app there.
* `unsafe` code lives only in `crates/aether-ffmpeg`, and every block needs
  a `// SAFETY:` comment. FFmpeg is reached only through
  `shim/aether_shim.c` ([ADR 0002](docs/adr/0002-ffmpeg-behind-a-c-shim.md)).
* Every channel and queue is bounded ([ADR 0003](docs/adr/0003-audio-master-clock-and-bounded-queues.md)).
* `aether-core` stays free of platform and I/O dependencies. Only
  `aether-ui` uses egui.
* Privacy: no telemetry, no network lookups, no uploads.
* Never commit, push, tag or publish a release without the user's explicit
  approval. Never put credentials in the repository.
* Do not copy VLC code, icons or translations. `reference/vlc-3.0.24` is
  for reading only and is git-ignored.

## Docs to keep current

When behaviour changes, update the matching rows in:
* [docs/rea/FEATURE_PARITY.md](docs/rea/FEATURE_PARITY.md) and
  [docs/FEATURE_MATRIX.md](docs/FEATURE_MATRIX.md);
* [docs/KNOWN_ISSUES.md](docs/KNOWN_ISSUES.md) (delete an item when it is
  fixed);
* [CHANGELOG.md](CHANGELOG.md) (under "Unreleased").

Record test runs in [docs/TEST_REPORT.md](docs/TEST_REPORT.md), and only
measured numbers in [docs/PERFORMANCE.md](docs/PERFORMANCE.md).
