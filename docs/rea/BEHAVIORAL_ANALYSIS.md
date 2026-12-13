# Behavioural analysis: user-visible defaults

What a VLC 3.0.24 user experiences by default, and what Aether Player does.
Everything VLC-side comes from the option definitions in
`reference/vlc-3.0.24/src/libvlc-module.c` and the hotkey handler
`modules/control/hotkeys.c`. **None of it was observed by running VLC** (VLC
is not installed on the development machine; see
[VLC_ANALYSIS.md](VLC_ANALYSIS.md)). Aether Player's values come from
`crates/aether-core/src/keymap.rs` (shortcuts) and
`crates/aether-core/src/settings.rs` (defaults).

## Keyboard shortcuts (Linux/Windows defaults)

VLC's non-macOS key table is at `libvlc-module.c:2346-2440`. In Aether Player,
"Primary" means Ctrl (⌘ on macOS).

| Action | VLC 3.0.24 | Aether Player | Note |
|---|---|---|---|
| Play/pause | Space, Media Play Pause | Space, Media Play Pause | same |
| Stop | s, Media Stop | Media Stop | `S` cycles subtitles in Aether Player |
| Next / previous item | n / p (+ media keys) | N / P (+ media keys) | same |
| Fullscreen | f | F, Primary+Shift+F | same |
| Leave fullscreen | Esc | Esc | same |
| Seek ±3 s | Shift+←/→ | — | |
| Seek ±10 s | Alt+←/→ | — | |
| Seek ±60 s | Ctrl+←/→ | — | |
| Seek ±300 s | Ctrl+Alt+←/→ | — | |
| Seek small step (default 5 s) | — | ←/→ | VLC uses plain arrows for menu navigation (`KEY_NAV_*`); Aether Player has no on-screen menus to navigate, so plain arrows seek, like most modern players |
| Seek large step (default 30 s) | — | Shift+←/→ | step sizes are settings |
| Volume ±5 % | Ctrl+↑/↓ | ↑/↓ | VLC's step: `volume-step` 12.8 of 256 = 5 % (`libvlc-module.c:154`, `include/vlc_aout.h:294`); same step in Aether Player (`aether-ui/src/app.rs`) |
| Mute | m | M | same |
| Faster / slower | + / − (coarse), ] / [ (fine) | ] / [ | VLC's coarse rates: 1/64 … 64× (`src/playlist/engine.c:138`); Aether Player steps through 15 presets from 0.25× to 4× |
| Normal speed | = | Backspace | |
| Next frame | e | . (period) | |
| Subtitle delay ±50 ms | h / g | H / G | same keys and step (`hotkeys.c:678`) |
| Audio delay ±50 ms | k / j | K / J | same keys and step (`hotkeys.c:707`) |
| Cycle audio track | b | A | |
| Cycle subtitle track | v | S | |
| A-B loop | l = playlist loop in VLC | L | VLC's A-B loop has no default key |
| Snapshot | Shift+s | Primary+Alt+S | |
| Go to time | t shows the position (`KEY_POSITION`); the jump dialog belongs to the Qt GUI, not in the extracted tree | Primary+G | |
| Quit | Ctrl+q | Primary+Q | same |

Every Aether Player shortcut can be rebound in Settings → Shortcuts, with
conflict detection; media keys work through MPRIS on Linux (see below).

## Playback defaults

| Behaviour | VLC 3.0.24 | Aether Player |
|---|---|---|
| File caching | 1000 ms (`file-caching` = `CLOCK_FREQ/1000` ms, `libvlc-module.c:1864`) | Read ahead at least 1 s of media (`aether-engine/src/demux.rs:18`) |
| Network caching | 1000 ms (`network-caching`, `libvlc-module.c:1894`) | 1500 ms (`network.caching_ms`) |
| Live/disc caching | 300 ms (`DEFAULT_PTS_DELAY`, `include/vlc_config.h:68`) | the network setting applies |
| Late frames | dropped (`drop-late-frames` = on, `libvlc-module.c:1564`); frames may be skipped in the decoder (`skip-frames` = on, `:1567`) | dropped when the next frame is already due (`aether-core/src/clock.rs:93`) |
| Start paused | off (`start-paused`, `:2085`) | off (`playback.autoplay` = on) |
| Pause at end of each item | off (`play-and-pause`, `:2083`) | off; the playlist advances, then stops at the end unless repeat is on |
| Repeat | off (`input-repeat` = 0, `:1754`) | off |
| Always on top | off (`video-on-top`, `:1578`) | off |
| Hide mouse in fullscreen | after 1000 ms (`mouse-hide-timeout`, `:1596`) | the cursor and controls hide together after 2500 ms (`appearance.controls_autohide_ms`) |
| Snapshot format | PNG (`snapshot-format`, `:1603`) | PNG (JPEG optional) |
| External subtitles | auto-load matching files (`sub-autodetect-file` = on, `:1687`; fuzziness 3, `:1689`) | auto-load files with the same stem, optionally followed by `.lang`/`.forced` tags (`subtitles.auto_load`, `aether-core/src/media.rs:329`) |
| Hardware decoding | automatic (avcodec's hardware variant wins by priority, see [MODULE_MAP.md](MODULE_MAP.md)) | automatic, with software fallback after 3 errors |
| Resume position | Qt "continue playback" setting (in `modules/gui/qt`, not in the extracted tree) | on: remembers positions at least 10 s in and not within the closing seconds (`aether-ui/src/app.rs` `save_resume`); offers "Start over" |
| Single instance | off (`one-instance`, `:2090`) | not implemented (each launch is a new window) |
| Metadata preparsing | on (`auto-preparse`, `:2109`) | probes on open; the library scan records file facts only (no network lookups) |
| Screensaver | inhibited by the video output (`src/video_output/inhibit.c`) | inhibited only while a *video* is *playing* (`aether-ui/src/platform`) |
| Media keys / desktop widget | MPRIS via the `dbus` interface module (`modules/control/dbus/dbus.c:74`, bus name `org.mpris.MediaPlayer2.vlc`) | MPRIS 2.2, bus name `org.mpris.MediaPlayer2.aether` (`.instance<pid>` for extra windows) |

## Behaviour verified by running Aether Player

These were exercised on the development machine (Ubuntu 26.04, GNOME on
Wayland, Intel UHD 620) and are covered by automated tests where noted:

* Open, play, pause, seek and end-of-media for MP4/MKV/WebM/OGV/AVI/TS/MOV
  fixtures (`crates/aether-engine/tests/playback.rs`, 11 tests, including deinterlacing).
* Embedded SRT and ASS subtitles render while playing and after seeking,
  including italics, accented and CJK text. A libass event-ordering bug was
  found this way and fixed (`aether-engine/src/subs.rs`, test
  `ass_events_with_colliding_read_orders_all_render`).
* MPRIS, tested live with `busctl` against the running app:
  * `PlaybackStatus`, `Metadata` (title, length, `file://` URL, track id) and
    extrapolated `Position` are correct;
  * `Pause`, `PlayPause`, `SetPosition` (and stale track ids ignored), `Seek`
    with a negative offset, `Volume` writes and `Quit` all work.
* Screensaver inhibition: `org.gnome.SessionManager.IsInhibited(8)` is true
  while a video plays, false when paused, and true again on resume.
* Window size, theme and the sidebar persist across launches.
