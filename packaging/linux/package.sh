#!/usr/bin/env bash
# Builds a relocatable Linux tarball:
#   dist/aether-<version>-linux-<arch>.tar.gz
#     bin/aether
#     share/applications/io.github.anascs12.Aether.desktop
#     share/metainfo/io.github.anascs12.Aether.metainfo.xml
#     share/icons/hicolor/{scalable,16x16…512x512}/apps/io.github.anascs12.Aether.{svg,png}
#     share/doc/aether/{LICENSE,README.md,LICENSES.md,THIRD_PARTY_LICENSES.txt}
#
# FFmpeg, libass, ALSA and libva are NOT bundled: the binary links the
# system's shared libraries (see docs/BUILD.md). Extract into ~/.local or
# /usr/local by copying bin/ and share/; README.txt at the top says how.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
ARCH="$(uname -m)"
NAME="aether-${VERSION}-linux-${ARCH}"
STAGE="$ROOT/target/dist/$NAME"

cargo build --release --locked -p aether-app

rm -rf "$STAGE"
install -Dm755 target/release/aether "$STAGE/bin/aether"
# The release profile keeps line tables for local debugging; drop them from
# the package (134 MB -> 32 MB on 2026-12-13). Symbols stay, so panic
# backtraces still name functions.
if command -v strip >/dev/null; then strip --strip-debug "$STAGE/bin/aether"; fi
install -Dm644 packaging/linux/io.github.anascs12.Aether.desktop "$STAGE/share/applications/io.github.anascs12.Aether.desktop"
install -Dm644 packaging/linux/io.github.anascs12.Aether.metainfo.xml "$STAGE/share/metainfo/io.github.anascs12.Aether.metainfo.xml"
install -Dm644 assets/icons/io.github.anascs12.Aether.svg "$STAGE/share/icons/hicolor/scalable/apps/io.github.anascs12.Aether.svg"
# PNG sizes too: some docks and launchers ignore SVG app icons.
python3 -I scripts/render-icons.py "$STAGE/share/icons" >/dev/null
install -Dm644 LICENSE "$STAGE/share/doc/aether/LICENSE"
install -Dm644 README.md "$STAGE/share/doc/aether/README.md"
install -Dm644 docs/LICENSES.md "$STAGE/share/doc/aether/LICENSES.md"
# Fails (status 2) if any crate's license text cannot be found.
python3 -I scripts/third-party-licenses.py "$STAGE/share/doc/aether/THIRD_PARTY_LICENSES.txt"

cat > "$STAGE/README.txt" <<EOF
Aether Player $VERSION for Linux ($ARCH): preview
https://github.com/anascs12/aether-player

Built on Ubuntu 26.04. FFmpeg 8, libass and libva are not included: the
program uses the system's copies. On Ubuntu 26.04:
  sudo apt install ffmpeg

Install for your user (no root needed), from this folder:
  cp -r bin share ~/.local/
Then log out and back in once if ~/.local/bin was not on your PATH
before; Aether Player appears in the app grid. Or run bin/aether directly.

Uninstall: delete ~/.local/bin/aether and the files named
io.github.anascs12.Aether.* under ~/.local/share (applications,
metainfo, icons/hicolor/*/apps).

Licenses are in share/doc/aether. Aether Player is GPL-3.0-or-later and
is not affiliated with VideoLAN or VLC.
EOF

# Validate metadata when the tools are available.
if command -v desktop-file-validate >/dev/null; then
  desktop-file-validate "$STAGE/share/applications/io.github.anascs12.Aether.desktop"
fi
if command -v appstreamcli >/dev/null; then
  appstreamcli validate --no-net \
    "$STAGE/share/metainfo/io.github.anascs12.Aether.metainfo.xml"
fi

mkdir -p "$ROOT/dist"
tar -C "$ROOT/target/dist" -czf "$ROOT/dist/$NAME.tar.gz" "$NAME"
( cd "$ROOT/dist" && sha256sum "$NAME.tar.gz" > "$NAME.tar.gz.sha256" )
echo "wrote dist/$NAME.tar.gz"
