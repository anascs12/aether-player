# Windows packaging (not done yet)

Aether Player builds on Windows and passes its tests in GitHub CI
(windows-2022, MSVC). **Nobody has used the app on Windows yet.** It also
cross-compiles from Linux: `scripts/cross-windows.sh --fetch` downloads a pinned
llvm-mingw toolchain and a pinned BtbN FFmpeg build, then writes
`dist/aether-<version>-windows-x86_64.zip` (aether.exe, the FFmpeg DLLs,
licenses and a README). That zip has no libass, so subtitles show as plain
text. The CI job in `.github/workflows/ci.yml` builds and tests on a real
Windows runner and uploads the same kind of zip.

This page lists what a proper Windows release still needs.

## Build

1. Install an FFmpeg **shared** development build and libass, for example
   with vcpkg:
   `vcpkg install --triplet x64-windows "ffmpeg[avcodec,avformat,swscale,swresample,avfilter]" libass pkgconf`.
2. Point `PKG_CONFIG` at vcpkg's `pkgconf.exe`, and `PKG_CONFIG_PATH` at
   `installed\x64-windows\lib\pkgconfig`.
3. `cargo build --release --locked -p aether-app`

The MSVC build has not been tried; the llvm-mingw cross build compiles
without warnings. The shim lists D3D11VA and DXVA2 for hardware decoding.

## Installer

* Ship `aether.exe` with the FFmpeg, libass and dependency DLLs next to
  it.
* Generate an `.ico` from `assets/icons/io.github.anascs12.Aether.svg` and embed
  it (for example with the `winresource` crate).
* An MSI (WiX) or MSIX can register file associations for the extensions
  in `crates/aether-core/src/media.rs`. Register them as "Open with"
  entries; do not take over existing defaults without asking the user.
* Include `LICENSE` and the output of
  `scripts/third-party-licenses.py OUT.txt x86_64-pc-windows-msvc`. If the
  bundled FFmpeg is GPL-configured, also ship or offer its source (see
  [docs/LICENSES.md](../../docs/LICENSES.md)).

## Signing

Authenticode signing needs a code-signing certificate. That is a
credential: keep it in the CI secret store or on a hardware token, never in
the repository. Sign only after a maintainer approves a release.

## Features that are no-ops on Windows today

System media controls (`SystemMediaTransportControls`) and keeping the
display on during playback (`SetThreadExecutionState`) are not
implemented. The settings exist but do nothing; see
[docs/KNOWN_ISSUES.md](../../docs/KNOWN_ISSUES.md).
