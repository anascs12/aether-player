#!/usr/bin/env python3
"""Writes the third-party license bundle for a release package.

Usage: scripts/third-party-licenses.py OUT.txt [TARGET_TRIPLE]

Walks the normal and build dependencies of the workspace (for TARGET_TRIPLE,
default: the host) with `cargo metadata`, and for every third-party crate
writes its name, version, license expression and repository, followed by the
text of every LICENSE*/LICENCE*/COPYING*/NOTICE* file in its source
directory and its first-level subdirectories (font licences live in
fonts/, for example). A crate published without any license file is used
under a standard license its expression offers (Apache-2.0 or BSL-1.0),
whose full text is copied once, at the end, from another crate in the same
dependency graph that ships it. Any other crate without a license file is
reported and the script exits with status 2, so a release can be blocked
on it.

Run by packaging/linux/package.sh. Needs only Python 3 and cargo.
"""

import json
import os
import subprocess
import sys

NAMES = ("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE")
SUB_MARKERS = ("LICEN", "COPYING", "NOTICE", "OFL", "UFL")
SKIP_DIRS = {"src", "tests", "benches", "examples", "target", ".github"}


def license_files(root: str) -> list:
    """Relative paths of license texts in a crate's source directory."""
    found = sorted(
        f for f in os.listdir(root)
        if f.upper().startswith(NAMES) and os.path.isfile(os.path.join(root, f))
    )
    for d in sorted(os.listdir(root)):
        sub = os.path.join(root, d)
        if d in SKIP_DIRS or not os.path.isdir(sub):
            continue
        entries = os.listdir(sub)
        fonts = {os.path.splitext(e)[0] for e in entries if e.lower().endswith((".ttf", ".otf"))}
        for f in sorted(entries):
            stem, ext = os.path.splitext(f)
            if not os.path.isfile(os.path.join(sub, f)):
                continue
            if any(m in f.upper() for m in SUB_MARKERS) or (ext == ".txt" and stem in fonts):
                found.append(os.path.join(d, f))
    return found


# Standard texts that can stand in for a missing license file: SPDX id ->
# a phrase that identifies the full text in another crate's license file.
STANDARD = {
    "Apache-2.0": "TERMS AND CONDITIONS FOR USE",
    "BSL-1.0": "Boost Software License - Version 1.0",
}


def offered_standard(expr: str):
    """The first STANDARD license the SPDX expression offers on its own."""
    alts = expr.replace("/", " OR ").replace("(", "").replace(")", "").split(" OR ")
    for spdx in STANDARD:
        if any(alt.strip() == spdx for alt in alts):
            return spdx
    return None
NATIVE = """\
Native libraries (linked dynamically, NOT included in this package)
-------------------------------------------------------------------
FFmpeg (libavcodec, libavformat, libavutil, libswscale, libswresample,
libavfilter): LGPL-2.1-or-later, or GPL-2.0-or-later when built with
--enable-gpl. Source: https://ffmpeg.org/
libass: ISC. Source: https://github.com/libass/libass
libva: MIT. Source: https://github.com/intel/libva
ALSA (libasound): LGPL-2.1-or-later. Source: https://www.alsa-project.org/

SQLite is compiled into the binary (rusqlite "bundled"); it is in the
public domain (https://sqlite.org/copyright.html).
"""


def host_triple() -> str:
    out = subprocess.run(["rustc", "-vV"], capture_output=True, text=True, check=True).stdout
    for line in out.splitlines():
        if line.startswith("host: "):
            return line[6:].strip()
    raise SystemExit("cannot determine host triple")


def main() -> int:
    if len(sys.argv) not in (2, 3):
        print(__doc__, file=sys.stderr)
        return 1
    out_path = sys.argv[1]
    triple = sys.argv[2] if len(sys.argv) == 3 else host_triple()
    meta = json.loads(
        subprocess.run(
            ["cargo", "metadata", "--format-version", "1", "--locked",
             "--filter-platform", triple],
            capture_output=True, text=True, check=True,
        ).stdout
    )
    members = set(meta["workspace_members"])
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    pkgs = {p["id"]: p for p in meta["packages"]}

    seen, stack = set(), list(members)
    while stack:
        pid = stack.pop()
        if pid in seen:
            continue
        seen.add(pid)
        for dep in nodes[pid]["deps"]:
            if any(k["kind"] in (None, "build") for k in dep["dep_kinds"]):
                stack.append(dep["pkg"])

    crates = sorted(
        (pkgs[i] for i in seen if i not in members),
        key=lambda p: (p["name"], p["version"]),
    )
    missing, texts, needed = [], {}, set()
    with open(out_path, "w", encoding="utf-8") as out:
        out.write("Aether Player: third-party licenses\n")
        out.write(f"Target: {triple}. Rust crates: {len(crates)}.\n\n")
        out.write(NATIVE)
        for p in crates:
            root = os.path.dirname(p["manifest_path"])
            files = license_files(root)
            if p.get("license_file"):
                lf = os.path.normpath(p["license_file"])
                if lf not in files and os.path.isfile(os.path.join(root, lf)):
                    files.append(lf)
            out.write("\n" + "=" * 78 + "\n")
            out.write(f"{p['name']} {p['version']}\n")
            out.write(f"License: {p.get('license') or '(see file)'}\n")
            if p.get("repository"):
                out.write(f"Source: {p['repository']}\n")
            if not files:
                spdx = offered_standard(p.get("license") or "")
                if spdx:
                    needed.add(spdx)
                    out.write(f"Used under {spdx} (the crate ships no license file); "
                              "the full text is at the end of this file.\n")
                else:
                    missing.append(f"{p['name']} {p['version']} ({p.get('license')})")
                    out.write("(no license file in the published crate; see License above)\n")
            for f in files:
                with open(os.path.join(root, f), encoding="utf-8", errors="replace") as fh:
                    text = fh.read()
                for spdx, phrase in STANDARD.items():
                    if spdx not in texts and phrase in text[:4000] and \
                            (spdx != "Apache-2.0" or f.upper() == "LICENSE-APACHE"):
                        texts[spdx] = text
                out.write(f"\n--- {f} ---\n")
                out.write(text.rstrip() + "\n")
        for spdx in sorted(needed):
            if spdx not in texts:
                missing.append(f"{spdx} text (no crate in the graph ships it)")
            else:
                out.write("\n" + "=" * 78 + f"\n{spdx} (full text)\n\n")
                out.write(texts[spdx].rstrip() + "\n")
    print(f"wrote {out_path}: {len(crates)} crates, {len(missing)} without a license file")
    for m in missing:
        print(f"  no license file: {m}")
    return 2 if missing else 0


if __name__ == "__main__":
    sys.exit(main())
