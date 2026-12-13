# License analysis

*This is an engineering assessment, not legal advice.*

## VLC 3.0.24's licensing

| Part | License | Evidence |
|---|---|---|
| VLC application and most modules | GPL-2.0-or-later | `reference/vlc-3.0.24/COPYING` (GPL v2 text); per-file headers |
| libvlccore and libvlc, plus many modules relicensed since 2.x | LGPL-2.1-or-later | `reference/vlc-3.0.24/COPYING.LIB`; e.g. the header of `src/video_output/inhibit.c` |
| Name and cone logo | VideoLAN trademarks | Not covered by the GPL |

What this means for Aether Player:

1. **No VLC code is copied.** VLC was read to learn design decisions:
   thread boundaries, buffering thresholds, sync constants and default
   shortcuts. Every line of Aether Player is newly written in Rust. Facts such as
   "VLC drops pictures more than 20 ms late" are not copyrightable
   expression, and quoting them with `file:line` citations in these
   documents is ordinary analysis.
2. **No VLC assets are used.** No icons, the cone, skins, translations or
   UI layouts. Aether Player's app icon is drawn procedurally
   (`crates/aether-ui/src/lib.rs` `app_icon`), and its UI uses its own
   design system ([DESIGN_SYSTEM.md](../DESIGN_SYSTEM.md)).
3. **libVLC is not used as the engine.** Playback is built directly on
   FFmpeg and libass.
4. **The product name does not use VideoLAN's marks.** A working name,
   "VLC Rust", was dropped before publication (2026-12-13) because "VLC" is
   VideoLAN's trademark and would suggest an official product. The project
   is published as **Aether Player**. "VLC" appears only to describe what
   was studied (nominative use), and the About window states that the
   project is independent of VideoLAN. The name is one constant (`APP_NAME`
   in `crates/aether-core/src/lib.rs`, overridable at build time with
   `AETHER_APP_NAME`).

## Aether Player's own license

**GPL-3.0-or-later** (`Cargo.toml` `license`, full text in `LICENSE`).
It was chosen because:

* the FFmpeg build linked during development reports **"GPL version 2 or
  later"** (`aether --version` prints `avcodec_license()`). Linking it
  makes the combined program GPL anyway;
* GPL-3.0 is compatible with every dependency listed below, including
  Apache-2.0, which GPL-2.0-only is not;
* a copyleft license keeps the player free, in the same spirit as VLC.

An LGPL-only FFmpeg build (configured without `--enable-gpl`) would allow
other licensing choices. That is a packaging decision, recorded in
[ADR-0004](../adr/0004-license-gpl3.md).

## Native dependencies

| Library | License | Obligation when distributing |
|---|---|---|
| FFmpeg (system build on the dev machine) | GPL-2.0-or-later as built ("GPL version 2 or later"); LGPL-2.1+ without `--enable-gpl` | Ship or offer the corresponding FFmpeg source and build configuration |
| libass | ISC | Keep the notice |
| libva | MIT | Keep the notice |
| SQLite (bundled by rusqlite) | Public domain | None |

## Rust crates

Measured on 2026-12-13 with `cargo metadata` (normal and build
dependencies of the workspace, Linux target): **291 third-party crates**.

| License expression | Crates |
|---|---:|
| MIT OR Apache-2.0 (in its several spellings) | 179 |
| MIT | 64 |
| Apache-2.0 | 12 |
| MIT OR Apache-2.0 OR Zlib (and permutations) | 10 |
| Zlib | 3 |
| Unicode-3.0 (alone or combined) | 6 |
| Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | 4 |
| Unlicense OR MIT | 3 |
| BSD-2-Clause / BSD-3-Clause OR Apache-2.0 (OR MIT) | 4 |
| ISC | 1 |
| 0BSD OR MIT OR Apache-2.0 | 1 |
| MPL-2.0 (`option-ext`, via `directories`) | 1 |
| Apache-2.0 OR GPL-2.0-only (we use it under Apache-2.0) | 1 |
| (MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0 (`epaint_default_fonts`) | 1 |
| Apache-2.0 AND MIT | 1 |

All of these are compatible with GPL-3.0-or-later. Points to note:

* **MPL-2.0** (`option-ext`) is file-level copyleft. Using it unmodified
  creates no extra obligation beyond making its source available, which a
  GPL release does anyway.
* **Fonts** bundled by egui (`epaint_default_fonts`: Ubuntu-Light under the
  Ubuntu Font Licence, plus OFL-licensed emoji and icon fonts) must keep
  their licence texts in binary distributions.
* A third-party license bundle must be included in release packages.
  `scripts/third-party-licenses.py` generates it and the Linux package
  includes it; the full policy is in [LICENSES.md](../LICENSES.md).

## Things Aether Player must never do

* Copy VLC source, translations, skins, icons or the cone.
* Use VideoLAN or VLC logos.
* Imply endorsement by VideoLAN.
* Circumvent DRM. Encrypted streams (Widevine, FairPlay, PlayReady, AACS)
  are not supported: FFmpeg cannot decrypt them, so such media fails to
  open or to decode, and no key-handling code will be added.
