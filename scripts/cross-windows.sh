#!/usr/bin/env bash
# Cross-compiles Aether Player for 64-bit Windows from Linux, without root:
#
#   scripts/cross-windows.sh [--fetch]
#
# Toolchain: llvm-mingw (clang + mingw-w64, UCRT) with Rust's
# x86_64-pc-windows-gnullvm target. FFmpeg: a prebuilt shared GPL build from
# BtbN/FFmpeg-Builds. Both live in $AETHER_CROSS (default
# ~/.local/opt/aether-cross). --fetch downloads them, pinned by SHA-256.
#
# Output: dist/aether-<version>-windows-x86_64.zip containing aether.exe,
# the FFmpeg DLLs, licenses and a note on where FFmpeg's source is.
#
# libass is not part of this FFmpeg package, so this build draws text
# subtitles as plain text (no ASS styling). The result cannot be run here;
# test it on Windows (CI job "windows" or a Windows PC).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
X="${AETHER_CROSS:-$HOME/.local/opt/aether-cross}"
TARGET=x86_64-pc-windows-gnullvm

LLVM_MINGW_URL=https://github.com/mstorsjo/llvm-mingw/releases/download/20261202/llvm-mingw-20261202-ucrt-ubuntu-22.04-x86_64.tar.xz
LLVM_MINGW_SHA=a6e2251b0e80035795726afe6b8f5be7c095826ff28434188ce18c4b82f0802b
FFMPEG_TAG=autobuild-2026-12-12-12-49
FFMPEG_NAME=ffmpeg-n8.1.4-18-g22b33bc196-win64-gpl-shared-8.1
FFMPEG_URL=https://github.com/BtbN/FFmpeg-Builds/releases/download/$FFMPEG_TAG/$FFMPEG_NAME.zip
FFMPEG_SHA=20b851d9638a3ca6cce8c4633d10209b740a121957f69ee1b9dfa6a96ab172b7

fetch() { # url sha dir file
  mkdir -p "$X/$3"
  [ -s "$X/$3/$4" ] || curl -sSL --fail -o "$X/$3/$4" "$1"
  echo "$2  $X/$3/$4" | sha256sum -c --quiet
}
if [ "${1:-}" = "--fetch" ]; then
  fetch "$LLVM_MINGW_URL" "$LLVM_MINGW_SHA" dl-llvm-mingw llvm-mingw.tar.xz
  fetch "$FFMPEG_URL" "$FFMPEG_SHA" dl-ffmpeg ffmpeg.zip
  mkdir -p "$X/llvm-mingw" "$X/ffmpeg-win64"
  [ -x "$X/llvm-mingw/bin/x86_64-w64-mingw32-clang" ] ||
    tar -xJf "$X/dl-llvm-mingw/llvm-mingw.tar.xz" -C "$X/llvm-mingw" --strip-components=1
  [ -d "$X/ffmpeg-win64/$FFMPEG_NAME" ] ||
    (cd "$X/ffmpeg-win64" && python3 -I -m zipfile -e ../dl-ffmpeg/ffmpeg.zip .)
fi

FF="$X/ffmpeg-win64/$FFMPEG_NAME"
[ -x "$X/llvm-mingw/bin/x86_64-w64-mingw32-clang" ] && [ -d "$FF/lib/pkgconfig" ] || {
  echo "toolchain missing: run $0 --fetch" >&2; exit 1; }
rustup target list --installed | grep -qx "$TARGET" || rustup target add "$TARGET"

export PATH="$X/llvm-mingw/bin:$PATH"
export CC_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-clang
export AR_x86_64_pc_windows_gnullvm=llvm-ar
export CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER=x86_64-w64-mingw32-clang
export PKG_CONFIG_ALLOW_CROSS=1
# Target-specific variables win over the host's PKG_CONFIG_PATH.
export PKG_CONFIG_PATH_x86_64_pc_windows_gnullvm="$FF/lib/pkgconfig"
export PKG_CONFIG_LIBDIR_x86_64_pc_windows_gnullvm="$FF/lib/pkgconfig"

cd "$ROOT"
cargo build --release --locked --target "$TARGET" -p aether-app

# Debug info stays out of the package; MinGW runtime DLLs the program
# imports (libc++, libunwind…) go in, if there are any.
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
EXE="target/$TARGET/release/aether.exe"
llvm-strip --strip-debug -o "$TMP/aether.exe" "$EXE"
EXTRA=()
for dll in $(llvm-readobj --coff-imports "$EXE" | sed -n 's/^ *Name: \(.*\.dll\)$/\1/p' | sort -u); do
  src="$X/llvm-mingw/x86_64-w64-mingw32/bin/$dll"
  [ -f "$src" ] && EXTRA+=("$src")
done
FFMPEG_TAG="$FFMPEG_TAG" FFMPEG_NAME="$FFMPEG_NAME" TARGET="$TARGET" \
  packaging/windows/package.sh "$TMP/aether.exe" "$FF" \
  "llvm-mingw ($TARGET), cross-compiled on Linux" ${EXTRA[@]+"${EXTRA[@]}"}
echo "imports of aether.exe:"
llvm-readobj --coff-imports "$EXE" | sed -n 's/^ *Name: \(.*\.dll\)$/  \1/p' | sort -u
