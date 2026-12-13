# Dependency graph: VLC 3.0.24 compared with Aether Player

## VLC's external libraries (from `configure.ac`)

VLC's build probes optional libraries with `PKG_CHECK_MODULES` /
`PKG_ENABLE_MODULES_VLC` (128 such probes in `reference/vlc-3.0.24/configure.ac`).
Each library enables one or more modules. A representative subset:

| Area | Library | `configure.ac` line | Module(s) enabled |
|---|---|---:|---|
| Codecs | libavcodec + libavutil (≥ 57.37.100 for FFmpeg) | 2549, 2552 | `avcodec` |
| Demux | libavformat | 2709 | `avformat` |
| Demux | libebml + libmatroska | 2339 | `mkv` |
| Hardware decode | libva (+ drm / x11 / wayland) | 2583–2602 | `vaapi` |
| AV1 | dav1d | 2807 | `dav1d` |
| Subtitles | libass ≥ 0.9.8 | 3466 | `libass` |
| Text rendering | freetype2, fribidi, harfbuzz | 3415–3441 | `freetype` |
| Discs | libdvdread, libdvdnav, libbluray | 1985, 1990, 2004 | `dvdread`, `dvdnav`, `libbluray` |
| Network | live555 (RTSP), libssh2, libsmbclient, libnfs, srt, libupnp, microdns | 1882, 2033, 2015, 2038, 4290, 4353, 4358 | access modules, discovery |
| Desktop | dbus-1 ≥ 1.6.0 | 999 | `dbus` (MPRIS), screensaver inhibition |
| Scripting | lua 5.2 / 5.1 | 1786–1795 | Lua extensions, playlist parsers |
| TLS | gnutls | 4423 | `gnutls` |
| Other | libxml2, libarchive, libsecret | 4366, 1872, 4452 | `xml`, `archive`, keystore |

```mermaid
flowchart LR
    core["libvlccore"] --> mods["~500 modules"]
    mods --> ff["FFmpeg<br/>(avcodec, avformat, swscale)"]
    mods --> ass["libass"]
    mods --> ft["freetype / harfbuzz / fribidi"]
    mods --> va["libva"]
    mods --> mkv["libebml / libmatroska"]
    mods --> disc["dvdnav / bluray"]
    mods --> net["live555, gnutls, ssh2, smb, nfs, srt"]
    mods --> dbus["dbus-1"]
    mods --> lua["lua"]
    mods --> qt["Qt 5 (GUI)"]
```

## Aether Player's dependencies

### Native libraries (linked, not vendored)

| Library | Version used in development | Purpose | How it is found |
|---|---|---|---|
| FFmpeg: libavformat, libavcodec, libavutil, libswscale, libswresample, libavfilter | 8.0.1 (libavcodec 62.11.100) | Demux, decode, scale, resample, `atempo` | `pkg-config` in `crates/aether-ffmpeg/build.rs` |
| libass | 0.17.4 | ASS/SSA and styled text subtitles | `pkg-config`; optional (plain-text fallback without it) |
| libva | system | VA-API hardware decoding, through FFmpeg | indirect |
| ALSA (`libasound`) | system | Audio device on Linux, through cpal | indirect |
| Vulkan loader + driver | system (Mesa 26.2.4 on the dev machine) | GPU rendering, through wgpu | run time |
| D-Bus session bus | system | MPRIS, screensaver inhibition (pure-Rust client, nothing linked) | run time |

The versions are those of the local development sysroot created by
`scripts/bootstrap-linux-sysroot.sh`. Other FFmpeg versions are not tested.

### Rust crates (direct dependencies)

| Crate | Used by | Purpose |
|---|---|---|
| eframe / egui 0.38 (wgpu backend) | ui, renderer | Window, input, GPU UI |
| wgpu (via eframe) | renderer | Video planes → RGB shader |
| cpal 0.18 | audio | Cross-platform audio output |
| rusqlite 0.44 (bundled SQLite) | library | Media library and history |
| rfd 0.18 | ui | Native file dialogs (xdg-desktop-portal on Linux) |
| zbus 5.19 (Linux only) | ui | MPRIS 2.2, screensaver inhibition |
| crossbeam-channel 0.5 | engine | Bounded channels with timeouts |
| serde + toml 1 | core | Settings file |
| directories 6 | app | Per-OS config and data folders |
| thiserror, anyhow, tracing, tracing-subscriber | all | Errors and logging |
| bytemuck | renderer | GPU uniform layout |

`cargo tree -e normal --workspace` resolves to **358 unique crates** in
total (measured on 2026-12-13). Most of them come from eframe/wgpu (windowing,
graphics backends, fonts) and zbus.

```mermaid
flowchart TB
    app["aether-app (binary: aether)"] --> ui["aether-ui"]
    app --> engine
    ui --> engine["aether-engine"]
    ui --> renderer["aether-renderer"]
    ui --> library["aether-library"]
    ui --> core["aether-core"]
    renderer --> engine
    engine --> ffmpeg["aether-ffmpeg"]
    engine --> audio["aether-audio"]
    engine --> core
    audio --> core
    library --> core
    ffmpeg -->|"C shim (only unsafe code)"| libav["FFmpeg + libass (C)"]
    audio --> cpal
    renderer --> wgpu
    ui --> egui["eframe/egui"]
    ui --> zbus["zbus (Linux)"]
    library --> sqlite["rusqlite (SQLite)"]
```

### What Aether Player deliberately does **not** depend on

| VLC dependency | Why it is not needed |
|---|---|
| libebml/libmatroska, VLC's MP4 demuxer | libavformat demuxes MKV and MP4. |
| freetype/harfbuzz/fribidi directly | libass uses them for subtitles; egui renders UI text. |
| Qt | egui (pure Rust) draws the UI. |
| Lua | No scripting/extension system ([FEATURE_PARITY.md](FEATURE_PARITY.md)). |
| live555 | FFmpeg's RTSP client is used. |
| libdvdnav / libbluray | Optical discs are out of scope for now. |
| libdbus | zbus is a pure-Rust D-Bus implementation. |
| gnutls | FFmpeg's own TLS backend (whatever the system FFmpeg was built with) handles HTTPS. |
