# Design system

Aether Player's interface is inspired by macOS media apps: calm neutral
surfaces, one accent colour, and controls that get out of the way of the
picture. It uses no Apple or VideoLAN assets. Icons are drawn in code and
fonts come from egui or the system.

The tokens below are defined in `crates/aether-ui/src/theme.rs`, the single
source of truth. Change a value there first, then update this page.

## Principles

1. **The video is the interface.** Over video, controls float, fade after
   2.5 s of inactivity (configurable), and never cover subtitles: subtitles
   slide up above the HUD while it shows.
2. **One accent.** Colour signals state (selection, progress, the active
   toggle). Everything else is neutral grey.
3. **Legible first.** Text meets WCAG AA or better, and a unit test enforces
   it (see [Contrast](#contrast)).
4. **Quiet motion.** Short fades only, and none when reduce motion is on.
5. **Every pointer action has a keyboard path,** and every shortcut can be
   remapped.

## Spacing

A 4-point scale (`theme::space`):

| Token | pt | Typical use |
|---|---:|---|
| `XS` | 4 | Icon-to-label gap |
| `S` | 8 | Default item spacing; gap between subtitles and HUD |
| `M` | 12 | Group padding |
| `L` | 16 | Window margins; HUD distance from the bottom edge |
| `XL` | 24 | Welcome-screen section gaps |
| `XXL` | 40 | Top padding of empty sidebar lists |

Other egui spacing: item spacing 8 × 6, button padding 10 × 4, interactive
height 24, menu margin 6, sliders and combo boxes 160 wide.

## Corner radii

| Token | pt | Use |
|---|---:|---|
| `CONTROL` | 6 | Buttons, fields, list rows |
| `CARD` | 10 | Menus, cards, toasts |
| `WINDOW` | 12 | Floating windows (Settings, Effects, Info, About) |
| `HUD` | 16 | The floating playback controls |

## Type

egui's proportional and monospace fonts, at these sizes:

| Token | pt | egui text style |
|---|---:|---|
| `CAPTION` | 11 | `Small` |
| `BODY` | 13.5 | `Body`, `Button` |
| `MONO` | 12.5 | `Monospace` (statistics, codec details) |
| `TITLE` | 17 | `Heading` |
| `LARGE_TITLE` | 28 | Welcome-screen title |

The UI scale setting (0.75–2.0×) multiplies all of these.

## Colour

### Neutral palette

| Role | Light | Dark |
|---|---|---|
| `background` | `#F3F3F5` | `#1C1C1E` |
| `surface` | `#FBFBFC` | `#242427` |
| `elevated` (windows) | `#FFFFFF` | `#2C2C2F` |
| `separator` | black, alpha 28 | white, alpha 26 |
| `text` | `#1D1D1F` | `#F2F2F4` |
| `text_secondary` | `#5F5F66` | `#A8A8AE` |
| `text_tertiary` | `#8A8A90` | `#78787E` |
| `danger` | `#D70015` | `#FF453A` |
| `warning` | `#C93400` | `#FF9F0A` |
| `success` | `#248A3D` | `#30D158` |

**High contrast** makes text pure black or white, secondary text grey
40/220 and tertiary grey 70/190, and strengthens separators to alpha
110 (light) or 90 (dark).

### Accents

Eight accents. Light mode uses a darker shade so the accent stays legible
on light surfaces.

| Accent | Light | Dark | Text on accent (dark mode) |
|---|---|---|---|
| Blue (default) | `#006EDB` | `#0A84FF` | white |
| Purple | `#8E3CC4` | `#BF5AF2` | white |
| Pink | `#D31E4B` | `#FF375F` | white |
| Red | `#D70015` | `#FF453A` | white |
| Orange | `#C95A00` | `#FF9F0A` | black |
| Yellow | `#9E7A00` | `#FFD60A` | black |
| Green | `#248A3D` | `#30D158` | black |
| Graphite | `#6E6E73` | `#98989D` | black |

Text on an accent is white in light mode.

### HUD (over video)

The playback controls always use this dark palette, whatever the theme,
because they sit on top of video (`theme::hud`):

| Token | Value |
|---|---|
| `FILL` | rgb(18,18,20), alpha 200 (premultiplied) |
| `FILL_STRONG` | rgb(14,14,16), alpha 232 |
| `TEXT` | `#F5F5F7` |
| `TEXT_DIM` | `#B8B8BE` |
| `TRACK` / `BUFFERED` | the seek bar's empty and buffered segments |
| `HOVER` | the button hover disc |

### Contrast

`theme::tests::text_meets_wcag_aa` asserts, for light, dark and both high
contrast variants, on `background`, `surface` and `elevated`:

* primary text ≥ 7:1 (AAA);
* secondary text ≥ 4.5:1 (AA);
* HUD text ≥ 7:1 and dim HUD text ≥ 4.5:1 on the HUD fill.

`text_on_accent_is_legible` asserts ≥ 3:1 for button labels on every
accent in both modes. That is WCAG AA for large or bold text, which is how
accent buttons are labelled.

## Elevation

| Layer | Shadow |
|---|---|
| Windows | y-offset 8, blur 28; black alpha 110 (dark) or 40 (light) |
| Menus and popups | y-offset 4, blur 16; same alpha |

There is no backdrop blur: egui cannot do it (see
[KNOWN_ISSUES](KNOWN_ISSUES.md)).

## Components

| Component | Where | Notes |
|---|---|---|
| Icon button | `icons::icon_button` | Round and frameless. Shows a hover disc and a focus ring (selection stroke). Its accessible name doubles as the tooltip. Disabled at 40 % opacity. |
| Icons | `icons::Icon` (29 glyphs) | Drawn on a 24 × 24 grid with the painter; no icon font |
| HUD | `view::controls` | 280–820 pt wide, centred 16 pt above the bottom. Below 520 pt it switches to a compact layout. Buttons 32 pt, icons at 62 %. |
| Seek bar | `view` | Exposed to accessibility as a slider named "Playback position". On hover, a bubble shows the time and the chapter title. |
| OSD | `view::osd` | Short text over the video (volume, seek, speed). Disappears after 1.4 s. |
| Toasts | `chrome::toasts` | At most 4. Info stays 4 s, warning 7 s, error 10 s. Repeats of the same text collapse into one. May carry an action button. |
| Floating windows | `windows.rs` | Kept inside the area below the menu bar and centred when opened. Media Information cannot collapse. |
| Sidebar | `chrome::sidebar` | Playlist, Library and Recent tabs. Rows expose list-item roles. |

## Motion

| Motion | Duration | With reduce motion |
|---|---|---|
| Widget transitions (egui `animation_time`) | 120 ms | 0 |
| HUD fade in and out | 200 ms | Instant |
| Subtitle lift above the HUD | Follows the HUD fade | Instant |

"Reduce motion" can be On, Off or System. System currently honours only
the `AETHER_REDUCE_MOTION` environment variable (see
[KNOWN_ISSUES](KNOWN_ISSUES.md)).

## Accessibility

* AccessKit is enabled, so widgets publish roles and names (AT-SPI on
  Linux). Custom widgets set `WidgetInfo` explicitly: icon buttons, the
  seek and volume sliders, playlist and library rows, and settings
  navigation. Screen-reader use has not been tested yet.
* Everything is reachable from the keyboard: menus, shortcuts (remappable
  in Settings → Shortcuts), and Tab focus with a visible ring.
* High contrast and UI scaling are in Settings → Appearance.
* The minimum window size is 480 × 320.
