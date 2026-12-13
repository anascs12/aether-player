# Feature parity: VLC 3.0.24 compared with Aether Player

Legend:

* ✅ **Implemented and verified on Linux.** Exercised by automated tests
  and/or by running the app on the development machine.
* 🟡 **Partial.** Works with stated limits, or implemented but not yet
  verified.
* ❌ **Not implemented yet.**
* ⛔ **Out of scope by decision.** The reason is given in the row.

No macOS or Windows build has been run yet, so "✅" means Linux
only ([KNOWN_ISSUES](../KNOWN_ISSUES.md)).

## Opening media

| Feature | VLC | Aether Player | Notes |
|---|---|---|---|
| Local files, drag and drop, command line | ✅ | ✅ | Shift-drop appends to the playlist |
| Open a folder (recursive) | ✅ | ✅ | Sorted naturally; capped at 10 000 items |
| Network URLs: HTTP(S), HLS, DASH, RTSP, RTMP, UDP/RTP | ✅ | 🟡 | Validated and handed to FFmpeg; no network stream has been tested yet |
| M3U/M3U8/PLS playlists (import/export) | ✅ | ✅ | |
| XSPF playlists | ✅ | ❌ | |
| Optical discs (DVD, Blu-ray, Audio CD) | ✅ | ⛔ | Needs libdvdnav/libbluray and menu support; not a priority |
| Capture devices, TV tuners (v4l2, DVB) | ✅ | ⛔ | |
| Network shares and discovery (SMB, NFS, UPnP, SFTP) | ✅ | ❌ | Mount the share in the OS instead |
| Single-instance mode / enqueue from the file manager | ✅ | ❌ | |

## Playback control

| Feature | VLC | Aether Player | Notes |
|---|---|---|---|
| Play, pause, stop, seek (exact or keyframe) | ✅ | ✅ | |
| Frame step | ✅ | ✅ | |
| Speed 0.25×–4× with pitch correction | ✅ (wider range) | ✅ | `atempo`; pitch correction can be turned off |
| A-B repeat | ✅ | ✅ | |
| Chapters (menu, next/previous, ticks on the seek bar) | ✅ | ✅ | |
| Go to time | ✅ | ✅ | |
| Resume where you left off | ✅ (Qt) | ✅ | Stored in the local SQLite library |
| Repeat one / all, shuffle | ✅ | ✅ | |
| Auto-play the next episode | ❌ | ✅ | `S01E02`, `1x03`, `- 04` file-name patterns |
| Bookmarks | ✅ | ❌ | |

## Video

| Feature | VLC | Aether Player | Notes |
|---|---|---|---|
| Hardware decoding | ✅ | 🟡 | VA-API verified; VideoToolbox, D3D11VA, DXVA2 and CUDA are coded but untested |
| 8/10-bit 4:2:0/4:2:2/4:4:4, BT.601/709/2020, limited/full range | ✅ | ✅ | GPU shader |
| HDR (PQ/HLG) → SDR | ✅ (tone mapping in OpenGL) | 🟡 | Basic tone map; no HDR output |
| Deinterlacing | ✅ (many modes) | ✅ | FFmpeg `bwdif` (auto = flagged frames only, on, off); verified by test `deinterlaces_flagged_frames` |
| Aspect ratio, crop, zoom | ✅ | ✅ | |
| Rotate and flip (honours rotation metadata) | ✅ | ✅ | |
| Brightness, contrast, saturation, gamma, hue | ✅ | ✅ | |
| Other video filters (sharpen, blur, wall, puzzle, logo…) | ✅ | ⛔ | Not needed for a player; could use libavfilter later |
| Snapshot | ✅ | 🟡 | PNG/JPEG of the decoded frame; rotation, flip, crop, zoom and picture adjustments are not applied |
| 360° video | ✅ | ❌ | |
| Teletext, closed captions (CEA-608/708) | ✅ | ❌ | |

## Audio

| Feature | VLC | Aether Player | Notes |
|---|---|---|---|
| Audio track selection | ✅ | ✅ | Test `switches_audio_tracks_and_ab_loops` |
| External audio file | ✅ | 🟡 | Implemented (interleaved by timestamp); no automated test yet |
| Audio delay | ✅ | ✅ | ±50 ms steps |
| 10-band equaliser with presets and pre-amp | ✅ | ✅ | |
| Balance, stereo/mono/swap modes | ✅ | ✅ | |
| Loudness normaliser | ✅ | ✅ | Unit-tested in `aether-audio/src/dsp.rs` |
| ReplayGain | ✅ | 🟡 | Track/album tag parsing is unit-tested (`aether-engine/src/config.rs`); no tagged file played end-to-end yet |
| Volume above 100 % | ✅ | ✅ | Up to 150 % |
| Output device selection | ✅ | ✅ | |
| Pass-through (S/PDIF, HDMI bitstream) | ✅ | ❌ | |
| Visualisations | ✅ | ⛔ | |

## Subtitles

| Feature | VLC | Aether Player | Notes |
|---|---|---|---|
| Embedded text (SRT, ASS/SSA, WebVTT, mov_text) | ✅ | ✅ | libass |
| Bitmap (PGS, VobSub, DVB) | ✅ | 🟡 | Implemented; no PGS/VobSub fixture tested yet |
| External files, auto-loaded by name | ✅ | ✅ | |
| Delay, size, colour, outline, background, position | ✅ | ✅ | |
| Text encoding detection | ✅ | 🟡 | UTF-8 and UTF-16 (BOM) detected; anything else is read as the configured fallback (default Windows-1252) |
| Lifted above the on-screen controls | n/a | ✅ | |
| Online subtitle search | ✅ (VLSub extension) | ⛔ | Privacy: no online lookups |

## Library and interface

| Feature | VLC | Aether Player | Notes |
|---|---|---|---|
| Playlist panel (reorder, remove, context menu) | ✅ | ✅ | Virtualised list |
| Media library (folders, search, sort, kinds) | ✅ (3.x: basic) | ✅ | SQLite; no network metadata |
| Recent / continue watching | ✅ | ✅ | |
| Media information | ✅ | ✅ | |
| Playback statistics overlay | ✅ | ✅ | |
| Themes | Skins2 | ✅ | Light/dark/system, accent colours, high contrast, UI scale |
| Remappable shortcuts | ✅ | ✅ | With conflict detection |
| Accessibility (screen readers) | 🟡 (Qt) | 🟡 | AccessKit labels on custom controls; not yet audited with Orca, VoiceOver or Narrator |
| Translations | ✅ (~100 languages) | ❌ | English only |
| Web/Lua/telnet remote control | ✅ | ⛔ | Not exposing network control surfaces |
| Lua extensions | ✅ | ⛔ | |

## Desktop integration

| Feature | VLC | Aether Player | Notes |
|---|---|---|---|
| MPRIS / media keys (Linux) | ✅ | ✅ | |
| Now Playing / SMTC (macOS, Windows) | ✅ | ❌ | |
| Screensaver inhibition | ✅ | 🟡 | Linux only |
| Remember the window size | ✅ | ✅ | |
| Always on top | ✅ | ✅ | |
| Chromecast and renderers | ✅ | ❌ | |

## Conversion and streaming out

| Feature | VLC | Aether Player | Notes |
|---|---|---|---|
| Convert/save, transcode | ✅ | ⛔ | A player, not a transcoder |
| Stream output (sout), VLM | ✅ | ⛔ | |
| Record the playing stream | ✅ | ❌ | |
