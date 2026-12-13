# Security

## Reporting

This is a pre-release project without a published security contact yet.
Until one exists, report issues privately to the repository owner rather
than in a public issue. Vulnerabilities in FFmpeg or libass themselves
belong upstream (FFmpeg: ffmpeg-security@ffmpeg.org; libass: its GitHub
security advisories).

## Threat model

A media player constantly parses hostile input. Aether Player treats all of the
following as **untrusted**:

| Input | Parsed by | Main risk |
|---|---|---|
| Media files and streams | FFmpeg (C) | Memory corruption in demuxers and decoders |
| Subtitle files | FFmpeg text decoders + libass (C) | Memory corruption; resource exhaustion (huge scripts) |
| Playlists (M3U/PLS), URLs, drag and drop | Our Rust code | Path or scheme abuse, resource exhaustion |
| `settings.toml` | Our Rust code (serde/toml) | Out-of-range values, crashes |
| The SQLite library | rusqlite | Corruption, newer schemas |
| D-Bus MPRIS calls (Linux) | zbus + our handlers | Unexpected commands from other local apps |

Out of scope: an attacker who already controls the user account, and DRM.
Encrypted streams are not supported and no key handling exists.

## Mitigations in place

**Memory safety**
* All application code is safe Rust except one crate, `aether-ffmpeg`,
  which talks to C through a small shim (`crates/aether-ffmpeg/shim`) whose
  ABI uses only our own plain structs. That crate has 97 `unsafe` blocks,
  each with a `SAFETY:` justification; clippy's
  `undocumented_unsafe_blocks` lint enforces this. Every other crate has
  none (the audio ring buffer is built from atomics alone).
* FFmpeg and libass remain C. Their safety depends on the system's
  versions, so keep them updated. Aether Player does not bundle them on Linux.

**Network and file access**
* URL schemes are allow-listed before anything is opened
  (`ALLOWED_SCHEMES` in `crates/aether-core/src/media.rs`). Input is
  limited to 8 KiB, and control characters and whitespace are rejected.
* FFmpeg's `protocol_whitelist` is set on every open
  (`aether_shim.c:141-153`), so a crafted HLS/DASH playlist cannot make
  FFmpeg use protocols such as `concat`, `subfile` or `pipe`.
* `file://` URLs are accepted only for local hosts (empty or `localhost`).
* Local paths are passed to FFmpeg as `file:<path>`, so a file named like a
  protocol (`http:…`, `pipe:0`) is never interpreted as one.
* Network reads have I/O timeouts (`network.timeout_s`, default 15 s), and
  opens are interruptible.

**Resource limits**
* All channels and queues are bounded. Packet queues are capped in bytes
  (`advanced.max_packet_queue_mb`, 8–1024 MiB) and duration; the decoded
  frame queue holds 3–6 pictures.
* Subtitles: at most 200 000 ASS events per track (`MAX_ASS_EVENTS`) and
  256 MiB of bitmap subtitles (`BITMAP_BUDGET`).
* Playlist files over 16 MiB are refused (`parse_playlist_file`).
* Folder opens stop at 10 000 items; library scans at 50 000 files per
  folder.
* Demuxing gives up after 64 consecutive read errors.

**Data at rest and privacy**
* No telemetry, no update checks, no metadata or artwork lookups. The only
  network traffic is media the user opens.
* Settings are validated and clamped on load; a corrupt file is moved aside
  (`settings.toml.bad`) instead of crashing. Writes are atomic.
* The library uses parameterised SQL only and refuses databases with a
  newer schema version.
* History (recent items, resume positions, play counts) can be cleared from
  Settings → Privacy.
* MPRIS publishes the title and a URI of the current item to the local
  session bus. Credentials in network URLs (`user:pass@`) are removed first
  (`MediaSource::to_uri`). Publishing can be turned off in Settings →
  General.
* On screen, credentials are hidden too: window titles, list tooltips and
  Media Information use `display_name` and `location_for_display`, which
  work from the credential-free URI (unit tests in
  `crates/aether-core/src/media.rs`). The full URL, credentials included,
  is kept only where it is needed to replay the stream: the library
  database (history and resume), exported playlists, and "Copy location".
* Logs go to standard error only, never to a file or the network. Warnings
  and errors may name the file or URL that failed. FFmpeg's own log output
  is limited to errors unless "FFmpeg messages: Include in the log" is on in Settings →
  Advanced. Credentials in URLs are not stripped from logs, so avoid
  sharing logs from sessions that used password-protected URLs.

**Desktop integration**
* MPRIS commands are mapped onto the same safe actions as the keyboard.
  `OpenUri` goes through the same URL validation as user input.
  `SetPosition` with a stale track id is ignored, per the specification.

## Fuzzing

Five cargo-fuzz targets cover our own parsers (`fuzz/`):

| Target | Checks |
|---|---|
| `media_source` | URL/path validation; round trip through `to_uri`; no credentials left after `to_uri` |
| `playlist` | M3U/PLS parsing; entry count ≤ line count |
| `settings` | TOML load; values in range; save→load is identity |
| `chord` | shortcut parse→display→parse is stable |
| `names` | episode parsing, natural-sort antisymmetry, clock parsing, percent-decoding |

Results so far are in [TEST_REPORT.md](TEST_REPORT.md). FFmpeg and libass
are fuzzed continuously upstream by OSS-Fuzz.

## Known gaps

* No process sandbox. Decoding runs in the main process, so a memory-safety
  bug in FFmpeg or libass could compromise the user account. VLC has the
  same exposure. A sandboxed decode process is on the [ROADMAP](../ROADMAP.md).
* Release artifacts are not yet signed. Signing keys will never be stored
  in the repository.
* Dependency advisories: CI runs `cargo audit` on every push
  (`.github/workflows/ci.yml`). On 2026-12-13 it checked 437 crates
  against 1641 RustSec advisories and found none
  (see [TEST_REPORT.md](TEST_REPORT.md#github-ci)).
