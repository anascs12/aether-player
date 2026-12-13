//! Subtitle state: decoded events of the selected track and their rendering
//! into a single premultiplied-RGBA overlay.
//!
//! Text subtitles (SRT, WebVTT, ASS/SSA, mov_text...) are converted by
//! FFmpeg's decoders into ASS events and rendered by libass, which handles
//! styling, positioning and font fallback (VLC's `libass` module does the
//! same). Bitmap subtitles (PGS, DVD, DVB) are composited directly. Without
//! libass, text is exposed as plain strings for the UI to draw.

use crate::queue::lock;
use aether_core::player::{TrackId, TrackInfo, TrackKind};
use aether_core::settings::Subtitles;
use aether_core::time::MediaTime;
use aether_ffmpeg::{
    AssRenderer, AssStyle, AssTrack, Decoder, DecoderOptions, Input, OpenOptions, Packet, Subtitle,
    SubtitleRect,
};
use std::path::Path;
use std::sync::{Arc, Mutex};

/// The composited subtitle image for the current instant.
#[derive(Debug, Clone, PartialEq)]
pub struct SubtitleOverlay {
    /// Changes whenever the content changes (use it to re-upload textures).
    pub generation: u64,
    /// Coordinate space of `x`/`y`/`width`/`height`: map it onto the
    /// displayed video rectangle.
    pub canvas: (u32, u32),
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// Premultiplied RGBA8, `width * height * 4` bytes (empty if no image).
    pub rgba: Vec<u8>,
    /// Plain-text lines, used only when libass is unavailable.
    pub text: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct BitmapRect {
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    rgba: Vec<u8>,
}

#[derive(Debug, Clone)]
pub(crate) struct BitmapEvent {
    start: MediaTime,
    end: Option<MediaTime>,
    canvas: (u32, u32),
    rects: Vec<BitmapRect>,
}

#[derive(Debug, Clone)]
pub(crate) struct TextEvent {
    start: MediaTime,
    end: MediaTime,
    text: String,
}

#[derive(Debug, Clone)]
pub(crate) enum SubEvent {
    Ass {
        line: String,
        start_ms: i64,
        dur_ms: i64,
    },
    Text(TextEvent),
    Bitmap(BitmapEvent),
    /// An empty bitmap subtitle: hides what is shown from `0` on (PGS/DVB).
    Clear(MediaTime),
}

/// A fully decoded external subtitle file.
#[derive(Debug)]
pub(crate) struct ExternalSub {
    pub info: TrackInfo,
    header: Vec<u8>,
    native_ass: bool,
    events: Vec<SubEvent>,
}

/// Default text event length when the stream does not say.
const DEFAULT_TEXT_MS: i64 = 5_000;
/// Memory budget for bitmap events kept around (they are re-decoded after a seek).
const BITMAP_BUDGET: usize = 256 << 20;

/// Plain text of an ASS event line (`ReadOrder,Layer,Style,Name,MarginL,
/// MarginR,MarginV,Effect,Text`), with override tags removed.
pub(crate) fn ass_plain_text(line: &str) -> String {
    let text = line.splitn(9, ',').nth(8).unwrap_or(line);
    let mut out = String::with_capacity(text.len());
    let mut depth = 0u32;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' => depth += 1,
            '}' if depth > 0 => depth -= 1,
            _ if depth > 0 => {}
            '\\' => match chars.peek() {
                Some('N' | 'n') => {
                    chars.next();
                    out.push('\n');
                }
                Some('h') => {
                    chars.next();
                    out.push('\u{a0}');
                }
                _ => out.push('\\'),
            },
            _ => out.push(c),
        }
    }
    out.trim().to_owned()
}

/// Converts one decoded subtitle into events on the media timeline.
/// `pkt_pts_us`/`pkt_dur_us` are absolute packet times in µs; `start_us` is
/// the container start time subtracted to make times media-relative.
pub(crate) fn events_from(
    sub: &Subtitle,
    pkt_pts_us: Option<i64>,
    pkt_dur_us: i64,
    start_us: i64,
    canvas: (u32, u32),
) -> Vec<SubEvent> {
    let info = sub.info();
    let Some(base) = info.pts_us.or(pkt_pts_us) else {
        return Vec::new();
    };
    let base = base - start_us;
    let start = MediaTime::from_micros(base + info.start_ms * 1000);
    let end = match info.end_ms {
        Some(e) if e > info.start_ms => Some(MediaTime::from_micros(base + e * 1000)),
        _ if pkt_dur_us > 0 => Some(MediaTime::from_micros(base + pkt_dur_us)),
        _ => None,
    };
    let mut out = Vec::new();
    let mut rects = Vec::new();
    for r in sub.rects() {
        match r {
            SubtitleRect::Ass(line) => {
                let dur_ms = end.map_or(DEFAULT_TEXT_MS, |e| (e - start).as_millis().max(1));
                out.push(SubEvent::Ass {
                    line,
                    start_ms: start.as_millis(),
                    dur_ms,
                });
            }
            SubtitleRect::Text(text) => out.push(SubEvent::Text(TextEvent {
                start,
                end: end.unwrap_or(start + MediaTime::from_millis(DEFAULT_TEXT_MS)),
                text,
            })),
            SubtitleRect::Bitmap { x, y, w, h, rgba } => {
                rects.push(BitmapRect { x, y, w, h, rgba })
            }
        }
    }
    if !rects.is_empty() {
        out.push(SubEvent::Bitmap(BitmapEvent {
            start,
            end,
            canvas,
            rects,
        }));
    } else if info.nb_rects == 0 {
        out.push(SubEvent::Clear(start));
    }
    out
}

/// Best-effort character set for a text subtitle file: UTF-8 (with or
/// without BOM) and UTF-16 with BOM are detected; anything else falls back
/// to `fallback` (default Windows-1252, the most common legacy encoding).
pub(crate) fn guess_charenc(path: &Path, configured: &str) -> Option<String> {
    if !configured.is_empty() && !configured.eq_ignore_ascii_case("auto") {
        return Some(configured.to_owned());
    }
    let data = std::fs::read(path).ok()?;
    if data.starts_with(&[0xff, 0xfe])
        || data.starts_with(&[0xfe, 0xff])
        || std::str::from_utf8(&data).is_ok()
    {
        return None; // FFmpeg's text reader handles UTF-8 and UTF-16 BOMs itself
    }
    // Invalid UTF-8 near the end can be a truncated multi-byte sequence.
    if let Err(e) = std::str::from_utf8(&data)
        && e.error_len().is_none()
    {
        return None;
    }
    Some("WINDOWS-1252".into())
}

/// Decodes an external subtitle file completely (files are small; bitmap
/// formats are bounded by [`BITMAP_BUDGET`]).
pub(crate) fn load_external(
    path: &Path,
    id: TrackId,
    encoding: &str,
    video_size: (u32, u32),
) -> Result<ExternalSub, String> {
    let url = format!("file:{}", path.display());
    let mut input = Input::open(&url, &OpenOptions::default()).map_err(|e| e.to_string())?;
    let streams = input.streams();
    let st = streams
        .iter()
        .find(|s| s.kind == aether_ffmpeg::MediaKind::Subtitle)
        .ok_or_else(|| "the file contains no subtitle stream".to_owned())?
        .clone();
    let opts = DecoderOptions {
        sub_charenc: guess_charenc(path, encoding),
        ..Default::default()
    };
    let mut dec = Decoder::open(&input, st.index, &opts).map_err(|e| e.to_string())?;
    let header = dec.subtitle_header();
    let canvas = match dec.dims() {
        (w, h) if w > 0 && h > 0 => (w, h),
        _ => video_size,
    };
    let start_us = input.start_time_us().unwrap_or(0).max(0);
    let mut pkt = Packet::new().map_err(|e| e.to_string())?;
    let mut events = Vec::new();
    let mut bytes = 0usize;
    while input.read(&mut pkt).map_err(|e| e.to_string())? {
        if pkt.stream_index() != st.index {
            continue;
        }
        let pi = pkt.info();
        let tb = st.time_base;
        let pts = pi.pts.map(|p| tb.to_us(p));
        match dec.decode_subtitle(Some(&pkt)) {
            Ok(Some(sub)) => {
                for ev in events_from(&sub, pts, tb.to_us(pi.duration), start_us, canvas) {
                    if let SubEvent::Bitmap(b) = &ev {
                        bytes += b.rects.iter().map(|r| r.rgba.len()).sum::<usize>();
                    }
                    events.push(ev);
                }
            }
            Ok(None) => {}
            Err(e) => tracing::debug!("subtitle packet skipped: {e}"),
        }
        if bytes > BITMAP_BUDGET {
            tracing::warn!(
                "{}: bitmap subtitles truncated at {} MiB",
                path.display(),
                BITMAP_BUDGET >> 20
            );
            break;
        }
    }
    let lang = aether_core::media::subtitle_language_hint(path);
    let info = TrackInfo {
        id,
        kind: TrackKind::Subtitle,
        codec: st.codec_name.clone(),
        codec_long: st.codec_long_name.clone(),
        language: lang,
        title: path.file_name().map(|n| n.to_string_lossy().into_owned()),
        default: false,
        forced: false,
        hearing_impaired: false,
        details: if st.subtitle_bitmap {
            "image-based".into()
        } else {
            "text".into()
        },
        bit_rate: None,
    };
    let native_ass = matches!(st.codec_name.as_str(), "ass" | "ssa");
    Ok(ExternalSub {
        info,
        header,
        native_ass,
        events,
    })
}

fn ass_style(s: &Subtitles) -> AssStyle {
    AssStyle {
        font_name: if s.font_family.trim().is_empty() {
            "sans-serif".into()
        } else {
            s.font_family.clone()
        },
        // In script pixels of FFmpeg's default 288-line canvas: 18 ≈ 6.25 % of
        // the picture height, close to what VLC and mpv default to.
        font_size: 18.0,
        primary_rgba: s.text_color.0,
        outline_rgba: s.outline_color.0,
        back_rgba: s.background_color.0,
        outline: f64::from(s.outline_width.clamp(0.0, 10.0)),
        shadow: if s.background { 0.0 } else { 0.75 },
        bold: s.bold,
        margin_v: 14,
        boxed: s.background,
    }
}

#[derive(Debug, Clone, PartialEq)]
enum CacheKey {
    Ass((u32, u32)),
    Bitmap(Vec<usize>),
    Text(Vec<usize>),
}

/// Subtitle state of one playback session.
/// Upper bound on distinct ASS events kept per track (memory guard).
const MAX_ASS_EVENTS: usize = 200_000;

pub(crate) struct SubtitleState {
    // Field order matters: the track must be dropped before its renderer.
    track: Option<AssTrack>,
    renderer: Option<AssRenderer>,
    style: Subtitles,
    native_ass: bool,
    bitmaps: Vec<BitmapEvent>,
    bitmap_bytes: usize,
    texts: Vec<TextEvent>,
    pub(crate) externals: Vec<ExternalSub>,
    active: Option<TrackId>,
    generation: u64,
    last: Option<(CacheKey, Arc<SubtitleOverlay>)>,
    /// ASS events already given to libass, keyed by timing and text: the
    /// same event is decoded again after every seek.
    ass_seen: std::collections::HashSet<(i64, i64, String)>,
    /// Next ReadOrder to assign. libass drops events whose ReadOrder it has
    /// seen, and FFmpeg restarts the numbering whenever a decoder is
    /// reopened, so we renumber events ourselves.
    ass_order: u64,
}

impl std::fmt::Debug for SubtitleState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SubtitleState")
            .field("active", &self.active)
            .field("libass", &self.renderer.is_some())
            .finish()
    }
}

impl SubtitleState {
    pub(crate) fn new(style: &Subtitles, fonts: &[(String, Vec<u8>)]) -> Self {
        let mut renderer = AssRenderer::new();
        if let Some(r) = renderer.as_mut() {
            for (name, data) in fonts {
                r.add_font(name, data);
            }
        }
        let mut s = Self {
            track: None,
            renderer,
            style: style.clone(),
            native_ass: false,
            bitmaps: Vec::new(),
            bitmap_bytes: 0,
            texts: Vec::new(),
            externals: Vec::new(),
            active: None,
            generation: 0,
            last: None,
            ass_seen: std::collections::HashSet::new(),
            ass_order: 0,
        };
        s.apply_style();
        s
    }

    fn apply_style(&mut self) {
        let st = ass_style(&self.style);
        if let Some(r) = self.renderer.as_mut() {
            r.configure(
                Some(&st),
                f64::from(self.style.font_scale.clamp(0.25, 4.0)),
                self.style.override_ass,
                f64::from(self.style.position.clamp(0.0, 100.0)),
            );
        }
        self.last = None;
    }

    pub(crate) fn set_style(&mut self, style: &Subtitles) {
        if &self.style != style {
            self.style = style.clone();
            self.apply_style();
        }
    }

    pub(crate) fn active(&self) -> Option<TrackId> {
        self.active
    }

    /// Switches to `id` (or none). For embedded tracks `header` is the
    /// decoder's ASS header and events arrive later via [`add`](Self::add).
    pub(crate) fn select(&mut self, id: Option<TrackId>, header: &[u8], native_ass: bool) {
        self.track = None;
        self.bitmaps.clear();
        self.bitmap_bytes = 0;
        self.texts.clear();
        self.last = None;
        self.ass_seen.clear();
        self.ass_order = 0;
        self.active = id;
        let (header, native_ass, events) = match id {
            Some(id @ TrackId::External(_)) => {
                match self.externals.iter().find(|e| e.info.id == id) {
                    Some(e) => (e.header.clone(), e.native_ass, e.events.clone()),
                    None => {
                        self.active = None;
                        return;
                    }
                }
            }
            Some(TrackId::Embedded(_)) => (header.to_vec(), native_ass, Vec::new()),
            None => return,
        };
        self.native_ass = native_ass;
        if let Some(r) = self.renderer.as_mut()
            && !header.is_empty()
        {
            self.track = r.new_track(&header, native_ass);
        }
        for ev in events {
            self.add(ev);
        }
    }

    pub(crate) fn add(&mut self, ev: SubEvent) {
        match ev {
            SubEvent::Ass {
                line,
                start_ms,
                dur_ms,
            } => {
                if let Some(t) = self.track.as_mut() {
                    // Event lines are "ReadOrder,Layer,Style,...".
                    let body = line.split_once(',').map_or(line.as_str(), |(_, rest)| rest);
                    if self.ass_seen.len() < MAX_ASS_EVENTS
                        && self.ass_seen.insert((start_ms, dur_ms, body.to_owned()))
                    {
                        let renumbered = format!("{},{body}", self.ass_order);
                        self.ass_order += 1;
                        t.add_event(&renumbered, start_ms, dur_ms);
                    }
                } else {
                    let start = MediaTime::from_millis(start_ms);
                    let text = ass_plain_text(&line);
                    if !text.is_empty()
                        && !self
                            .texts
                            .iter()
                            .any(|t| t.start == start && t.text == text)
                    {
                        self.texts.push(TextEvent {
                            start,
                            end: start + MediaTime::from_millis(dur_ms),
                            text,
                        });
                    }
                }
            }
            SubEvent::Text(t) => {
                if !self
                    .texts
                    .iter()
                    .any(|x| x.start == t.start && x.text == t.text)
                {
                    self.texts.push(t);
                }
            }
            SubEvent::Bitmap(b) => {
                if self.bitmaps.iter().any(|x| x.start == b.start) {
                    return; // re-read after a seek
                }
                // An open-ended event ends where the next one starts.
                for prev in self.bitmaps.iter_mut().filter(|p| p.start < b.start) {
                    if prev.end.is_none_or(|e| e > b.start) {
                        prev.end = Some(b.start);
                    }
                }
                self.bitmap_bytes += b.rects.iter().map(|r| r.rgba.len()).sum::<usize>();
                let pos = self.bitmaps.partition_point(|x| x.start < b.start);
                self.bitmaps.insert(pos, b);
                self.prune_bitmaps();
            }
            SubEvent::Clear(at) => {
                for prev in self.bitmaps.iter_mut().filter(|p| p.start <= at) {
                    if prev.end.is_none_or(|e| e > at) {
                        prev.end = Some(at);
                    }
                }
            }
        }
    }

    fn prune_bitmaps(&mut self) {
        while self.bitmap_bytes > BITMAP_BUDGET && !self.bitmaps.is_empty() {
            let b = self.bitmaps.remove(0);
            self.bitmap_bytes -= b.rects.iter().map(|r| r.rgba.len()).sum::<usize>();
        }
    }

    /// Renders the overlay at media time `now` for a `canvas`-sized video
    /// area (in physical pixels; used by libass for text).
    pub(crate) fn render(
        &mut self,
        now: MediaTime,
        canvas: (u32, u32),
    ) -> Option<Arc<SubtitleOverlay>> {
        self.active?;
        let canvas = (canvas.0.clamp(16, 8192), canvas.1.clamp(16, 8192));
        if let (Some(r), Some(t)) = (self.renderer.as_mut(), self.track.as_mut()) {
            // (x, y, w, h, colour, owned alpha mask) per libass image.
            type AssImage = (i32, i32, u32, u32, [u8; 4], Vec<u8>);
            let mut imgs: Vec<AssImage> = Vec::new();
            let changed = r.render(t, canvas.0, canvas.1, now.as_millis(), |img| {
                // Copy the mask rows (libass reuses its buffers on the next render).
                let mut mask = Vec::with_capacity(img.w as usize * img.h as usize);
                for row in 0..img.h as usize {
                    mask.extend_from_slice(
                        &img.alpha[row * img.stride..row * img.stride + img.w as usize],
                    );
                }
                imgs.push((img.x, img.y, img.w, img.h, img.rgba, mask));
            });
            let key = CacheKey::Ass(canvas);
            if changed == 0
                && let Some((k, o)) = &self.last
                && *k == key
            {
                return Some(Arc::clone(o));
            }
            if imgs.is_empty() {
                self.last = None;
                return None;
            }
            let layers: Vec<Layer<'_>> = imgs
                .iter()
                .map(|(x, y, w, h, c, m)| Layer {
                    x: *x,
                    y: *y,
                    w: *w,
                    h: *h,
                    src: Src::Mask(*c, m),
                })
                .collect();
            return self.finish(key, canvas, &layers, Vec::new());
        }
        if !self.bitmaps.is_empty() {
            let active: Vec<usize> = (0..self.bitmaps.len())
                .filter(|&i| {
                    let b = &self.bitmaps[i];
                    b.start <= now && b.end.is_none_or(|e| now < e)
                })
                .collect();
            if active.is_empty() {
                self.last = None;
                return None;
            }
            let key = CacheKey::Bitmap(active.clone());
            if let Some((k, o)) = &self.last
                && *k == key
            {
                return Some(Arc::clone(o));
            }
            let bcanvas = self.bitmaps[active[0]].canvas;
            let bitmaps = std::mem::take(&mut self.bitmaps);
            let layers: Vec<Layer<'_>> = active
                .iter()
                .flat_map(|&i| bitmaps[i].rects.iter())
                .map(|r| Layer {
                    x: r.x,
                    y: r.y,
                    w: r.w,
                    h: r.h,
                    src: Src::Rgba(&r.rgba),
                })
                .collect();
            let out = self.finish(key, bcanvas, &layers, Vec::new());
            drop(layers);
            self.bitmaps = bitmaps;
            return out;
        }
        let active: Vec<usize> = (0..self.texts.len())
            .filter(|&i| self.texts[i].start <= now && now < self.texts[i].end)
            .collect();
        if active.is_empty() {
            self.last = None;
            return None;
        }
        let key = CacheKey::Text(active.clone());
        if let Some((k, o)) = &self.last
            && *k == key
        {
            return Some(Arc::clone(o));
        }
        let mut sorted = active;
        sorted.sort_by_key(|&i| self.texts[i].start);
        let text = sorted.iter().map(|&i| self.texts[i].text.clone()).collect();
        self.finish(key, canvas, &[], text)
    }

    fn finish(
        &mut self,
        key: CacheKey,
        canvas: (u32, u32),
        layers: &[Layer<'_>],
        text: Vec<String>,
    ) -> Option<Arc<SubtitleOverlay>> {
        let (x, y, width, height, rgba) = composite(canvas, layers);
        self.generation += 1;
        let o = Arc::new(SubtitleOverlay {
            generation: self.generation,
            canvas,
            x,
            y,
            width,
            height,
            rgba,
            text,
        });
        self.last = Some((key, Arc::clone(&o)));
        Some(o)
    }
}

enum Src<'a> {
    /// libass glyph mask tinted with a straight-alpha colour.
    Mask([u8; 4], &'a [u8]),
    /// Straight-alpha RGBA bitmap.
    Rgba(&'a [u8]),
}

struct Layer<'a> {
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    src: Src<'a>,
}

/// Composites `layers` (back to front) into one premultiplied RGBA image
/// covering their union, clipped to the canvas.
fn composite(canvas: (u32, u32), layers: &[Layer<'_>]) -> (i32, i32, u32, u32, Vec<u8>) {
    let (cw, ch) = (canvas.0 as i64, canvas.1 as i64);
    let (mut x0, mut y0, mut x1, mut y1) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
    for l in layers {
        x0 = x0.min(l.x as i64);
        y0 = y0.min(l.y as i64);
        x1 = x1.max(l.x as i64 + l.w as i64);
        y1 = y1.max(l.y as i64 + l.h as i64);
    }
    let (x0, y0, x1, y1) = (x0.max(0), y0.max(0), x1.min(cw), y1.min(ch));
    if layers.is_empty() || x1 <= x0 || y1 <= y0 {
        return (0, 0, 0, 0, Vec::new());
    }
    let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let mut buf = vec![0u8; w * h * 4];
    for l in layers {
        for row in 0..l.h as i64 {
            let dy = l.y as i64 + row - y0;
            if dy < 0 || dy >= h as i64 {
                continue;
            }
            for col in 0..l.w as i64 {
                let dx = l.x as i64 + col - x0;
                if dx < 0 || dx >= w as i64 {
                    continue;
                }
                let (r, g, b, a) = match l.src {
                    Src::Mask(c, m) => {
                        let mv = m[(row * l.w as i64 + col) as usize] as u32;
                        (c[0], c[1], c[2], ((c[3] as u32 * mv + 127) / 255) as u8)
                    }
                    Src::Rgba(px) => {
                        let i = ((row * l.w as i64 + col) * 4) as usize;
                        (px[i], px[i + 1], px[i + 2], px[i + 3])
                    }
                };
                if a == 0 {
                    continue;
                }
                let o = (dy as usize * w + dx as usize) * 4;
                let a32 = a as u32;
                let inv = 255 - a32;
                let premul = |c: u8| (c as u32 * a32 + 127) / 255;
                buf[o] = (premul(r) + (buf[o] as u32 * inv + 127) / 255) as u8;
                buf[o + 1] = (premul(g) + (buf[o + 1] as u32 * inv + 127) / 255) as u8;
                buf[o + 2] = (premul(b) + (buf[o + 2] as u32 * inv + 127) / 255) as u8;
                buf[o + 3] = (a32 + (buf[o + 3] as u32 * inv + 127) / 255) as u8;
            }
        }
    }
    (x0 as i32, y0 as i32, w as u32, h as u32, buf)
}

/// Shared handle used by the demuxer (producer) and the presenter (renderer).
pub(crate) type SharedSubs = Mutex<SubtitleState>;

pub(crate) fn render_shared(
    subs: &SharedSubs,
    now: MediaTime,
    canvas: (u32, u32),
) -> Option<Arc<SubtitleOverlay>> {
    lock(subs).render(now, canvas)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_ass_markup() {
        assert_eq!(
            ass_plain_text("0,0,Default,,0,0,0,,Hello {\\i1}world{\\i0}\\Nline two"),
            "Hello world\nline two"
        );
        assert_eq!(ass_plain_text("3,0,Default,,0,0,0,,a, b, c"), "a, b, c");
        assert_eq!(ass_plain_text("plain"), "plain");
    }

    #[test]
    fn composites_premultiplied_over() {
        let red = [255u8, 0, 0, 255];
        let mask = [255u8, 128];
        let layers = [
            Layer {
                x: 2,
                y: 3,
                w: 2,
                h: 1,
                src: Src::Mask(red, &mask),
            },
            Layer {
                x: 3,
                y: 3,
                w: 1,
                h: 1,
                src: Src::Rgba(&[0, 0, 255, 255]),
            },
        ];
        let (x, y, w, h, buf) = composite((10, 10), &layers);
        assert_eq!((x, y, w, h), (2, 3, 2, 1));
        assert_eq!(&buf[0..4], &[255, 0, 0, 255]);
        assert_eq!(
            &buf[4..8],
            &[0, 0, 255, 255],
            "opaque blue covers the half-transparent red"
        );
        // Clipped entirely outside the canvas.
        let off = [Layer {
            x: 20,
            y: 20,
            w: 1,
            h: 1,
            src: Src::Rgba(&[1, 2, 3, 4]),
        }];
        assert_eq!(composite((10, 10), &off).2, 0);
    }

    #[test]
    fn bitmap_events_close_open_ended_predecessors() {
        let mut s = SubtitleState::new(&Subtitles::default(), &[]);
        s.renderer = None; // exercise the bitmap path deterministically
        s.active = Some(TrackId::Embedded(3));
        let ev = |ms: i64| BitmapEvent {
            start: MediaTime::from_millis(ms),
            end: None,
            canvas: (100, 100),
            rects: vec![BitmapRect {
                x: 10,
                y: 80,
                w: 2,
                h: 2,
                rgba: vec![255; 16],
            }],
        };
        s.add(SubEvent::Bitmap(ev(1000)));
        s.add(SubEvent::Bitmap(ev(3000)));
        s.add(SubEvent::Bitmap(ev(1000))); // duplicate after a seek
        assert_eq!(s.bitmaps.len(), 2);
        assert_eq!(s.bitmaps[0].end, Some(MediaTime::from_millis(3000)));
        s.add(SubEvent::Clear(MediaTime::from_millis(4000)));
        assert!(s.render(MediaTime::from_millis(500), (100, 100)).is_none());
        let a = s.render(MediaTime::from_millis(1500), (100, 100)).unwrap();
        let b = s.render(MediaTime::from_millis(2000), (100, 100)).unwrap();
        assert_eq!(a.generation, b.generation, "unchanged content is cached");
        let c = s.render(MediaTime::from_millis(3500), (100, 100)).unwrap();
        assert_ne!(a.generation, c.generation);
        assert!(s.render(MediaTime::from_millis(4500), (100, 100)).is_none());
    }

    #[test]
    fn detects_legacy_encodings() {
        let dir = std::env::temp_dir().join(format!("aether-charenc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let utf8 = dir.join("a.srt");
        std::fs::write(&utf8, "1\n00:00:01,000 --> 00:00:02,000\nCafé\n").unwrap();
        let latin = dir.join("b.srt");
        std::fs::write(&latin, b"1\n00:00:01,000 --> 00:00:02,000\nCaf\xe9\n").unwrap();
        assert_eq!(guess_charenc(&utf8, "auto"), None);
        assert_eq!(
            guess_charenc(&latin, "auto").as_deref(),
            Some("WINDOWS-1252")
        );
        assert_eq!(
            guess_charenc(&latin, "ISO-8859-2").as_deref(),
            Some("ISO-8859-2")
        );
        let _ = std::fs::remove_dir_all(dir);
    }
    #[test]
    fn ass_events_with_colliding_read_orders_all_render() {
        if !aether_ffmpeg::libass_available() {
            return;
        }
        // FFmpeg restarts ReadOrder at 0 when a decoder is reopened (seek,
        // track switch); libass would silently drop the second event.
        const HEADER: &str = "[Script Info]\nScriptType: v4.00+\nPlayResX: 384\nPlayResY: 288\n\n\
            [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
            Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, \
            Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,16,&Hffffff,&Hffffff,&H0,&H0,0,0,0,0,\
            100,100,0,0,1,1,0,2,10,10,10,0\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, \
            MarginV, Effect, Text\n";
        let mut s = SubtitleState::new(&Subtitles::default(), &[]);
        s.select(Some(TrackId::Embedded(0)), HEADER.as_bytes(), false);
        let ev = |text: &str, start_ms| SubEvent::Ass {
            line: format!("0,0,Default,,0,0,0,,{text}"),
            start_ms,
            dur_ms: 1000,
        };
        s.add(ev("Later", 3000));
        s.add(ev("Earlier", 500));
        s.add(ev("Earlier", 500)); // decoded again after a seek: ignored
        assert_eq!(s.ass_seen.len(), 2);
        assert!(
            s.render(MediaTime::from_millis(800), (640, 360)).is_some(),
            "first event renders"
        );
        assert!(
            s.render(MediaTime::from_millis(3200), (640, 360)).is_some(),
            "second event renders"
        );
        assert!(s.render(MediaTime::from_millis(2000), (640, 360)).is_none());
    }
}
