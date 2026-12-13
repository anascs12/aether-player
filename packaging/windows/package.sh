#!/usr/bin/env bash
# Stages and zips a Windows build of Aether Player:
#
#   packaging/windows/package.sh EXE FFMPEG_DIR BUILT_WITH [EXTRA_DLL...]
#
#   EXE         the release aether.exe
#   FFMPEG_DIR  the unpacked BtbN FFmpeg shared build (bin/*.dll, LICENSE.txt)
#   BUILT_WITH  one line for the README, e.g. "MSVC on GitHub Actions"
#   EXTRA_DLL   runtime DLLs the exe imports that Windows does not ship
#
# FFMPEG_TAG and FFMPEG_NAME (the BtbN release and archive name) must be set:
# FFmpeg is GPL here, so the package says exactly where its source is.
# TARGET may name the Rust target triple for the license bundle; PYTHON may
# name the Python 3 interpreter (default python3).
#
# Writes dist/aether-<version>-windows-x86_64.zip and its .sha256.
# Used by scripts/cross-windows.sh and the CI "windows" job.
set -euo pipefail

[ $# -ge 3 ] || { sed -n '2,17p' "$0" >&2; exit 1; }
EXE=$1 FF=$2 BUILT_WITH=$3
shift 3
: "${FFMPEG_TAG:?}" "${FFMPEG_NAME:?}"
PY=${PYTHON:-python3}

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
NAME="aether-${VERSION}-windows-x86_64"
STAGE="$ROOT/target/dist/$NAME"
rm -rf "$STAGE"
mkdir -p "$STAGE/licenses"

cp "$EXE" "$STAGE/aether.exe"
cp "$FF"/bin/*.dll "$STAGE/"
for dll in "$@"; do cp "$dll" "$STAGE/"; done

cp LICENSE "$STAGE/licenses/LICENSE.txt"
cp docs/LICENSES.md "$STAGE/licenses/LICENSES.md"
cp "$FF/LICENSE.txt" "$STAGE/licenses/FFmpeg-LICENSE.txt"
"$PY" -I scripts/third-party-licenses.py "$STAGE/licenses/THIRD_PARTY_LICENSES.txt" ${TARGET:+"$TARGET"}
cat > "$STAGE/licenses/FFmpeg-SOURCE.txt" <<EOF
The FFmpeg DLLs in this folder are an unmodified GPL build of FFmpeg
($FFMPEG_NAME) made by BtbN/FFmpeg-Builds:
  https://github.com/BtbN/FFmpeg-Builds/releases/download/$FFMPEG_TAG/$FFMPEG_NAME.zip
FFmpeg source: https://git.ffmpeg.org/ffmpeg.git (release/8.1 branch; the
commit is the hash after "g" in the name above). Build scripts and the
sources of every bundled component:
  https://github.com/BtbN/FFmpeg-Builds (release $FFMPEG_TAG)
EOF
cat > "$STAGE/README.txt" <<EOF
Aether Player $VERSION for Windows (x86-64): preview
https://github.com/anascs12/aether-player

Built with: $BUILT_WITH.
The MSVC build passes the automated tests on GitHub's Windows runner
(no sound card, software GPU). Nobody has used Aether Player on a
Windows PC yet. Please report problems at
https://github.com/anascs12/aether-player/issues

Unzip the folder and run aether.exe; keep the DLLs next to it. It needs
64-bit Windows 10 or 11 and a graphics driver with Direct3D 12, Vulkan
or OpenGL. The program is not signed, so Windows SmartScreen may warn
before the first start.

Known gaps in this build:
* No libass: subtitles show as plain text, without ASS/SSA styling or
  positioning.
* No media keys or "now playing" integration, and the screen saver is
  not held off during playback.
* No .exe icon, installer or file associations yet.

Licenses are in the licenses folder. Aether Player is GPL-3.0-or-later
and is not affiliated with VideoLAN or VLC.
EOF

mkdir -p "$ROOT/dist"
rm -f "$ROOT/dist/$NAME.zip"
(cd "$ROOT/target/dist" && "$PY" -I -m zipfile -c "$ROOT/dist/$NAME.zip" "$NAME")
(cd "$ROOT/dist" && sha256sum "$NAME.zip" > "$NAME.zip.sha256")
echo "wrote dist/$NAME.zip"
