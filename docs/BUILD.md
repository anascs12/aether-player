# Building Aether Player

| Platform | Status |
|---|---|
| Linux (x86_64) | **Built and tested** on Ubuntu 26.04, Rust 1.100.1, FFmpeg 8.0.1, libass 0.17.4 |
| macOS | Not yet built. The code has macOS paths (VideoToolbox, main-thread dialogs); expect fixes on first build |
| Windows | Not yet built. The code has Windows paths (D3D11VA/DXVA2); expect fixes on first build |

## Requirements

* **Rust**: stable, edition 2024. `rust-toolchain.toml` pins `stable` with
  `rustfmt` and `clippy`. The workspace declares `rust-version = "1.95"`,
  but only 1.100.1 has actually been used.
* **A C compiler** for the FFmpeg shim (`crates/aether-ffmpeg/shim`), and
  `pkg-config`.
* **FFmpeg development files**: libavformat, libavcodec, libavutil,
  libswscale, libswresample and libavfilter. Development used FFmpeg 8.0.1
  (libavcodec 62.11.100); the shim uses the post-5.0 channel-layout API.
* **libass** (optional but recommended). Without it, ASS styling is lost
  and text subtitles are drawn as plain text (`build.rs` prints a warning).
* **Linux runtime**: ALSA (`libasound2`), a Vulkan driver (Mesa or vendor),
  and optionally VA-API (`libva`) for hardware decoding.

## Linux

```sh
sudo apt install build-essential pkg-config \
  libavcodec-dev libavformat-dev libavutil-dev libswscale-dev \
  libswresample-dev libavfilter-dev libass-dev libasound2-dev libva-dev
cargo build --release -p aether-app
./target/release/aether
```

### Without root: the header sysroot

If the FFmpeg *runtime* libraries are installed but you cannot install the
`-dev` packages:

```sh
scripts/bootstrap-linux-sysroot.sh
```

This downloads the `-dev` packages with `apt-get download` (no root),
unpacks them under `~/.local/aether-sysroot`, points the `.so` symlinks at
the system's runtime libraries, rewrites their `.pc` files, and writes a
git-ignored `.cargo/config.toml` that sets `PKG_CONFIG_PATH`. Set
`AETHER_SYSROOT` to use another location (no spaces).

## macOS (builds and passes tests in CI; not used yet)

```sh
brew install ffmpeg libass pkg-config
cargo build --release -p aether-app
```

In CI (macOS 26, Apple Silicon) the tests exercised Metal rendering and
VideoToolbox hardware decoding. Audio goes through CoreAudio. File dialogs run on the main thread there, as macOS requires.
Packaging notes are in `packaging/macos/README.md`.

## Windows (builds and passes tests in CI; not used yet)

### Cross-compiling from Linux

`scripts/cross-windows.sh --fetch` needs no root. It downloads two
pinned archives (checked by SHA-256) into `~/.local/opt/aether-cross`:
llvm-mingw (UCRT) and a BtbN FFmpeg 8.1 shared GPL build. It also needs
the Rust target (`rustup target add x86_64-pc-windows-gnullvm`). It
builds `aether.exe` and writes
`dist/aether-<version>-windows-x86_64.zip`. On 2026-12-13 this compiled
without warnings and produced an 88 MB zip. That zip itself has not been
run; the CI job builds a separate MSVC one.
This FFmpeg build has no libass, so subtitles show as plain text.

### On Windows

Use an FFmpeg *shared* development build (for example from vcpkg:
`vcpkg install ffmpeg[avcodec,avformat,swscale,swresample,avfilter] libass`)
and make it visible to `pkg-config` (`PKG_CONFIG_PATH`), then:

```powershell
cargo build --release -p aether-app
```

The FFmpeg DLLs must sit next to `aether.exe`. Packaging notes are in
`packaging/windows/README.md`.

## Feature flags

| Crate / feature | Default | Effect |
|---|---|---|
| `aether-app/dev-automation` | off | Script-driven UI with snapshots (`AETHER_SCRIPT`, `AETHER_SNAPSHOT_DIR`). For development only; never ship it. |

## Branding at build time

The product name is `APP_NAME` in `crates/aether-core/src/lib.rs`
("Aether Player"). Set `AETHER_APP_NAME="Another Name"` when building to ship
under a different name without code changes (forks should do this). See
[rea/LICENSE_ANALYSIS.md](rea/LICENSE_ANALYSIS.md) for why the name must
not use "VLC".

## Tests

```sh
scripts/gen-fixtures.sh                # synthetic test media (needs the ffmpeg CLI)
cargo test --workspace                 # unit + integration tests
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
```

The engine and renderer integration tests use the real audio device if
present (muted) and a real GPU adapter if one exists. Each test skips with
a message when its fixture or device is missing. See
[TEST_REPORT.md](TEST_REPORT.md).

### Fuzzing

```sh
cargo install cargo-fuzz
cargo +nightly fuzz run media_source     # also: playlist, settings, chord, names
```

### Visual checks (development)

```sh
cargo build -p aether-app --features dev-automation
printf 'wait 800\nsnap welcome\nquit\n' > /tmp/s.txt
AETHER_SCRIPT=/tmp/s.txt AETHER_SNAPSHOT_DIR=/tmp/snaps xvfb-run -a ./target/debug/aether
```

Snapshots are written as PPM images. Script commands are documented at
the top of `crates/aether-ui/src/automation.rs`.
