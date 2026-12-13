# macOS packaging (not done yet)

Aether Player builds on macOS and passes its tests in GitHub CI
(`macos-latest`, macOS 26 on Apple Silicon, Homebrew FFmpeg and libass;
VideoToolbox hardware decoding and the Metal renderer were exercised). CI
packages the binary with `packaging/macos/package.sh` (binary, README and
licenses; FFmpeg and libass come from Homebrew). **Nobody has used the app on a Mac yet**,
and nothing below has been tried.

## Build

```sh
brew install ffmpeg libass pkg-config
cargo build --release --locked -p aether-app
```

This builds without changes in CI. The macOS-specific code paths are
file dialogs on the main thread (`crates/aether-ui/src/app.rs`),
VideoToolbox in the shim's hardware-device list, and per-OS paths from the
`directories` crate.

## An app bundle

1. Lay out `Aether Player.app/Contents/{MacOS/aether, Info.plist,
   Resources/AppIcon.icns}`. Use bundle identifier `io.github.anascs12.Aether`
   (matches `APP_ID` in `crates/aether-core/src/lib.rs`).
2. Make `AppIcon.icns` from `assets/icons/io.github.anascs12.Aether.svg`.
3. Declare the media types the app opens (`CFBundleDocumentTypes`), using
   the extension lists in `crates/aether-core/src/media.rs`.
4. **FFmpeg and libass dylibs** must be copied into
   `Contents/Frameworks` with their install names rewritten (for example
   with `dylibbundler`). Homebrew's FFmpeg is GPL-configured; bundling it
   means shipping or offering its source (see
   [docs/LICENSES.md](../../docs/LICENSES.md)).
5. Include `LICENSE` and the output of
   `scripts/third-party-licenses.py OUT.txt aarch64-apple-darwin` (or
   `x86_64-apple-darwin`) in `Contents/Resources`.

## Signing and notarization

Signing needs a Developer ID certificate, and notarization needs an App
Store Connect API key. Both are credentials. Keep them in the CI secret
store or the maintainer's keychain, never in the repository. Do both only
after a maintainer approves a release.

## Features that are no-ops on macOS today

System media controls (Now Playing / `MPRemoteCommandCenter`) and
preventing sleep during playback (`IOPMAssertionCreateWithName`) are not
implemented. The settings exist but do nothing; see
[docs/KNOWN_ISSUES.md](../../docs/KNOWN_ISSUES.md).
