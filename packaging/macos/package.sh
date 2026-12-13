#!/usr/bin/env bash
# Packages a macOS build of Aether Player (run on the Mac that built it):
#
#   packaging/macos/package.sh BIN
#
# BIN is the release `aether` binary. It links Homebrew's FFmpeg and libass
# dynamically; those are not bundled, and the README lists the exact
# libraries (from otool -L) so users know what to install.
#
# Writes dist/aether-<version>-macos-<arch>.tar.gz and its .sha256.
# Used by the CI "macos" job. Not an app bundle and not signed; see
# packaging/macos/README.md for what a proper release needs.
set -euo pipefail

[ $# -eq 1 ] || { sed -n '2,12p' "$0" >&2; exit 1; }
BIN=$1

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
ARCH="$(uname -m)"
NAME="aether-${VERSION}-macos-${ARCH}"
STAGE="$ROOT/target/dist/$NAME"
rm -rf "$STAGE"
mkdir -p "$STAGE/licenses"

cp "$BIN" "$STAGE/aether"
strip -S "$STAGE/aether"
cp LICENSE "$STAGE/licenses/LICENSE.txt"
cp docs/LICENSES.md "$STAGE/licenses/LICENSES.md"
python3 -I scripts/third-party-licenses.py "$STAGE/licenses/THIRD_PARTY_LICENSES.txt"

LIBS="$(otool -L "$STAGE/aether" | tail -n +2 | awk '{print $1}' |
  grep -E '/(opt|usr/local)/' | sed 's/^/  /')"
{
  cat <<EOF
Aether Player $VERSION for macOS ($ARCH): preview
https://github.com/anascs12/aether-player

This build passes the automated tests on GitHub's macOS runner (macOS on
Apple Silicon), but nobody has used Aether Player on a Mac yet. Please
report problems at https://github.com/anascs12/aether-player/issues

It is a plain command-line binary, not an app bundle, and it is not
signed or notarized.

1. Install FFmpeg and libass with Homebrew (https://brew.sh):
     brew install ffmpeg libass
2. Unpack this archive, then in Terminal, in its folder:
     xattr -d com.apple.quarantine aether   # downloaded files are blocked
     ./aether path/to/video.mkv

The binary was linked against these Homebrew libraries:
$LIBS
If Homebrew later moves to a new major FFmpeg version, these paths
change and this build stops starting; build from source then.

Licenses are in the licenses folder. FFmpeg and libass are not included.
Aether Player is GPL-3.0-or-later and is not affiliated with VideoLAN or
VLC.
EOF
} > "$STAGE/README.txt"

mkdir -p "$ROOT/dist"
tar -C "$ROOT/target/dist" -czf "$ROOT/dist/$NAME.tar.gz" "$NAME"
(cd "$ROOT/dist" && shasum -a 256 "$NAME.tar.gz" > "$NAME.tar.gz.sha256")
echo "wrote dist/$NAME.tar.gz"
cat "$STAGE/README.txt"
