//! Playlist model (ordering, repeat, shuffle) and M3U/M3U8/PLS import/export.

use crate::media::{FileClass, MediaSource, classify};
use crate::time::MediaTime;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RepeatMode {
    #[default]
    Off,
    One,
    All,
}

impl RepeatMode {
    pub fn cycle(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaylistItem {
    pub id: u64,
    pub source: MediaSource,
    pub title: Option<String>,
    pub duration: Option<MediaTime>,
}

impl PlaylistItem {
    pub fn display_title(&self) -> String {
        self.title
            .clone()
            .unwrap_or_else(|| self.source.display_name())
    }
}

/// An ordered list of media with a cursor, repeat and shuffle.
#[derive(Debug, Clone, Default)]
pub struct Playlist {
    items: Vec<PlaylistItem>,
    current: Option<usize>,
    pub repeat: RepeatMode,
    shuffle: bool,
    /// Permutation of item indexes used while shuffling.
    order: Vec<usize>,
    next_id: u64,
    rng: u64,
}

impl Playlist {
    pub fn new() -> Self {
        Self {
            rng: 0x9E37_79B9_7F4A_7C15,
            ..Self::default()
        }
    }

    pub fn with_seed(seed: u64) -> Self {
        Self {
            rng: seed | 1,
            ..Self::default()
        }
    }

    pub fn items(&self) -> &[PlaylistItem] {
        &self.items
    }
    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    pub fn current_index(&self) -> Option<usize> {
        self.current
    }
    pub fn current(&self) -> Option<&PlaylistItem> {
        self.current.and_then(|i| self.items.get(i))
    }
    pub fn get_mut(&mut self, index: usize) -> Option<&mut PlaylistItem> {
        self.items.get_mut(index)
    }
    pub fn shuffle(&self) -> bool {
        self.shuffle
    }

    fn rand(&mut self) -> u64 {
        // xorshift64*: tiny, deterministic, good enough for track order.
        let mut x = self.rng.max(1);
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn rebuild_order(&mut self) {
        self.order = (0..self.items.len()).collect();
        if self.shuffle {
            for i in (1..self.order.len()).rev() {
                let j = (self.rand() % (i as u64 + 1)) as usize;
                self.order.swap(i, j);
            }
            // Keep the current item first so "next" continues from here.
            if let Some(c) = self.current
                && let Some(pos) = self.order.iter().position(|&i| i == c)
            {
                self.order.remove(pos);
                self.order.insert(0, c);
            }
        }
    }

    pub fn set_shuffle(&mut self, on: bool) {
        self.shuffle = on;
        self.rebuild_order();
    }

    pub fn push(&mut self, source: MediaSource) -> usize {
        self.push_item(source, None, None)
    }

    pub fn push_item(
        &mut self,
        source: MediaSource,
        title: Option<String>,
        duration: Option<MediaTime>,
    ) -> usize {
        self.next_id += 1;
        self.items.push(PlaylistItem {
            id: self.next_id,
            source,
            title,
            duration,
        });
        let idx = self.items.len() - 1;
        if self.shuffle {
            // Insert at a random position after the current one.
            let start = self.order_pos().map_or(0, |p| p + 1);
            let span = self.order.len() - start + 1;
            let at = start + (self.rand() % span as u64) as usize;
            self.order.insert(at.min(self.order.len()), idx);
        } else {
            self.order.push(idx);
        }
        idx
    }

    pub fn remove(&mut self, index: usize) -> Option<PlaylistItem> {
        if index >= self.items.len() {
            return None;
        }
        let item = self.items.remove(index);
        self.current = match self.current {
            Some(c) if c == index => None,
            Some(c) if c > index => Some(c - 1),
            c => c,
        };
        self.order.retain(|&i| i != index);
        for i in &mut self.order {
            if *i > index {
                *i -= 1;
            }
        }
        Some(item)
    }

    /// Moves an item, keeping the cursor on the same media.
    pub fn move_item(&mut self, from: usize, to: usize) {
        if from >= self.items.len() || to >= self.items.len() || from == to {
            return;
        }
        let cur_id = self.current().map(|i| i.id);
        let item = self.items.remove(from);
        self.items.insert(to, item);
        self.current = cur_id.and_then(|id| self.items.iter().position(|i| i.id == id));
        self.rebuild_order();
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.order.clear();
        self.current = None;
    }

    pub fn set_current(&mut self, index: Option<usize>) {
        self.current = index.filter(|&i| i < self.items.len());
    }

    fn order_pos(&self) -> Option<usize> {
        let c = self.current?;
        self.order.iter().position(|&i| i == c)
    }

    /// The item to play after the current one.
    /// `auto` = triggered by end of media (honours [`RepeatMode::One`]).
    pub fn peek_next(&self, auto: bool) -> Option<usize> {
        if self.items.is_empty() {
            return None;
        }
        let Some(pos) = self.order_pos() else {
            return self.order.first().copied();
        };
        if auto && self.repeat == RepeatMode::One {
            return self.current;
        }
        match self.order.get(pos + 1) {
            Some(&i) => Some(i),
            None if self.repeat == RepeatMode::All => self.order.first().copied(),
            None => None,
        }
    }

    /// Advances the cursor; returns the new current index.
    pub fn next(&mut self, auto: bool) -> Option<usize> {
        let n = self.peek_next(auto);
        if let Some(i) = n {
            let wrapped = self.order_pos().is_some_and(|p| p + 1 >= self.order.len());
            self.current = Some(i);
            if wrapped && self.shuffle && !(auto && self.repeat == RepeatMode::One) {
                self.rebuild_order();
            }
        }
        n
    }

    pub fn previous(&mut self) -> Option<usize> {
        if self.items.is_empty() {
            return None;
        }
        let p = match self.order_pos() {
            Some(0) if self.repeat == RepeatMode::All => self.order.last().copied(),
            Some(0) => self.current,
            Some(pos) => self.order.get(pos - 1).copied(),
            None => self.order.first().copied(),
        };
        self.current = p;
        p
    }
}

// ---------------------------------------------------------------------------
// Import / export
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedEntry {
    pub source: MediaSource,
    pub title: Option<String>,
    pub duration: Option<MediaTime>,
}

/// Resolves a playlist entry relative to the playlist's directory.
fn resolve_entry(raw: &str, base: Option<&Path>) -> Option<MediaSource> {
    let src = MediaSource::parse(raw).ok()?;
    Some(match src {
        MediaSource::File(p) if p.is_relative() => {
            let p = PathBuf::from(
                p.to_string_lossy()
                    .replace('\\', std::path::MAIN_SEPARATOR_STR),
            );
            MediaSource::File(base.map_or(p.clone(), |b| b.join(&p)))
        }
        other => other,
    })
}

/// Parses M3U / extended M3U / M3U8 text. Entries that are not valid media
/// sources (unsupported protocols etc.) are skipped. HLS media playlists
/// (with `#EXT-X-TARGETDURATION` or segment tags) are *not* split here; the
/// caller should open such a file directly as a stream.
pub fn parse_m3u(text: &str, base: Option<&Path>) -> Vec<ParsedEntry> {
    let mut out = Vec::new();
    let mut pending_title = None;
    let mut pending_dur = None;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(info) = line.strip_prefix("#EXTINF:") {
            let (dur, title) = info.split_once(',').unwrap_or((info, ""));
            let dur = dur
                .split_whitespace()
                .next()
                .unwrap_or("")
                .parse::<f64>()
                .ok();
            pending_dur = dur.filter(|d| *d > 0.0).map(MediaTime::from_secs_f64);
            let title = title.trim();
            pending_title = (!title.is_empty()).then(|| title.to_owned());
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        if let Some(source) = resolve_entry(line, base) {
            out.push(ParsedEntry {
                source,
                title: pending_title.take(),
                duration: pending_dur.take(),
            });
        }
        pending_title = None;
        pending_dur = None;
    }
    out
}

/// True if this M3U8 text is an HLS media/master playlist rather than a list of files.
pub fn is_hls(text: &str) -> bool {
    text.lines().any(|l| {
        let l = l.trim();
        l.starts_with("#EXT-X-TARGETDURATION")
            || l.starts_with("#EXT-X-STREAM-INF")
            || l.starts_with("#EXT-X-MEDIA-SEQUENCE")
    })
}

/// Parses a PLS (`[playlist]`, `FileN=`, `TitleN=`, `LengthN=`) file.
pub fn parse_pls(text: &str, base: Option<&Path>) -> Vec<ParsedEntry> {
    use std::collections::BTreeMap;
    #[derive(Default)]
    struct E {
        file: Option<String>,
        title: Option<String>,
        len: Option<f64>,
    }
    let mut entries: BTreeMap<u32, E> = BTreeMap::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let Some((k, v)) = line.trim().split_once('=') else {
            continue;
        };
        let k = k.trim().to_ascii_lowercase();
        let v = v.trim();
        let (field, num) = if let Some(n) = k.strip_prefix("file") {
            ("file", n)
        } else if let Some(n) = k.strip_prefix("title") {
            ("title", n)
        } else if let Some(n) = k.strip_prefix("length") {
            ("length", n)
        } else {
            continue;
        };
        let Ok(n) = num.parse::<u32>() else { continue };
        let e = entries.entry(n).or_default();
        match field {
            "file" => e.file = Some(v.to_owned()),
            "title" => e.title = (!v.is_empty()).then(|| v.to_owned()),
            _ => e.len = v.parse().ok(),
        }
    }
    entries
        .into_values()
        .filter_map(|e| {
            let source = resolve_entry(e.file.as_deref()?, base)?;
            Some(ParsedEntry {
                source,
                title: e.title,
                duration: e.len.filter(|d| *d > 0.0).map(MediaTime::from_secs_f64),
            })
        })
        .collect()
}

/// Parses a playlist file by extension (m3u/m3u8/pls).
pub fn parse_playlist_file(path: &Path) -> std::io::Result<Vec<ParsedEntry>> {
    const MAX: u64 = 16 * 1024 * 1024;
    let meta = std::fs::metadata(path)?;
    if meta.len() > MAX {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "playlist file is too large",
        ));
    }
    let bytes = std::fs::read(path)?;
    let text = String::from_utf8_lossy(&bytes);
    let base = path.parent();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    Ok(if ext == "pls" {
        parse_pls(&text, base)
    } else {
        parse_m3u(&text, base)
    })
}

/// Writes an extended M3U8 (UTF-8) playlist.
pub fn write_m3u8(items: &[PlaylistItem]) -> String {
    let mut s = String::from("#EXTM3U\n");
    for it in items {
        let dur = it.duration.map_or(-1, |d| d.as_micros() / 1_000_000);
        let title = it.display_title().replace(['\n', '\r'], " ");
        s.push_str(&format!("#EXTINF:{dur},{title}\n"));
        s.push_str(&it.source.to_string());
        s.push('\n');
    }
    s
}

/// Writes a PLS playlist.
pub fn write_pls(items: &[PlaylistItem]) -> String {
    let mut s = String::from("[playlist]\n");
    for (i, it) in items.iter().enumerate() {
        let n = i + 1;
        s.push_str(&format!("File{n}={}\n", it.source));
        s.push_str(&format!(
            "Title{n}={}\n",
            it.display_title().replace(['\n', '\r'], " ")
        ));
        s.push_str(&format!(
            "Length{n}={}\n",
            it.duration.map_or(-1, |d| d.as_micros() / 1_000_000)
        ));
    }
    s.push_str(&format!("NumberOfEntries={}\nVersion=2\n", items.len()));
    s
}

/// Lists playable files in a folder (optionally recursive), naturally sorted.
pub fn scan_folder(dir: &Path, recursive: bool, limit: usize) -> std::io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut stack = vec![(dir.to_path_buf(), 0u32)];
    while let Some((d, depth)) = stack.pop() {
        // Only the root must be readable; unreadable subfolders are skipped.
        let rd = match std::fs::read_dir(&d) {
            Ok(rd) => rd,
            Err(e) if depth == 0 => return Err(e),
            Err(_) => continue,
        };
        let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
        crate::media::sort_natural(&mut entries);
        let mut subdirs = Vec::new();
        for p in entries {
            // Do not follow symlinked directories (avoids cycles).
            let Ok(ft) = std::fs::symlink_metadata(&p).map(|m| m.file_type()) else {
                continue;
            };
            if ft.is_dir() {
                if recursive && depth < 16 {
                    subdirs.push(p);
                }
            } else if matches!(classify(&p), FileClass::Video | FileClass::Audio) {
                out.push(p);
                if out.len() >= limit {
                    return Ok(out);
                }
            }
        }
        for s in subdirs.into_iter().rev() {
            stack.push((s, depth + 1));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pl(n: usize) -> Playlist {
        let mut p = Playlist::with_seed(42);
        for i in 0..n {
            p.push(MediaSource::File(format!("/m/{i}.mkv").into()));
        }
        p
    }

    #[test]
    fn sequential_navigation_and_repeat() {
        let mut p = pl(3);
        assert_eq!(p.next(false), Some(0));
        assert_eq!(p.next(true), Some(1));
        assert_eq!(p.next(true), Some(2));
        assert_eq!(p.next(true), None, "repeat off stops at the end");
        p.repeat = RepeatMode::All;
        assert_eq!(p.next(true), Some(0));
        p.repeat = RepeatMode::One;
        assert_eq!(p.next(true), Some(0), "repeat-one replays on auto advance");
        assert_eq!(p.next(false), Some(1), "manual next ignores repeat-one");
        assert_eq!(p.previous(), Some(0));
        assert_eq!(p.previous(), Some(0), "previous at start stays");
    }

    #[test]
    fn shuffle_visits_every_item_once() {
        let mut p = pl(20);
        p.set_shuffle(true);
        let mut seen = vec![p.next(false).unwrap()];
        while let Some(i) = p.next(true) {
            seen.push(i);
        }
        let mut sorted = seen.clone();
        sorted.sort();
        assert_eq!(sorted, (0..20).collect::<Vec<_>>());
        assert_ne!(
            seen,
            (0..20).collect::<Vec<_>>(),
            "order should be shuffled"
        );
    }

    #[test]
    fn removal_keeps_cursor_consistent() {
        let mut p = pl(4);
        p.set_current(Some(2));
        p.remove(0);
        assert_eq!(p.current_index(), Some(1));
        assert_eq!(
            p.current().unwrap().source,
            MediaSource::File("/m/2.mkv".into())
        );
        p.remove(1);
        assert_eq!(p.current_index(), None);
        assert_eq!(p.len(), 2);
        assert_eq!(p.next(false), Some(0));
    }

    #[test]
    fn move_keeps_current_media() {
        let mut p = pl(4);
        p.set_current(Some(1));
        p.move_item(1, 3);
        assert_eq!(p.current_index(), Some(3));
        assert_eq!(
            p.current().unwrap().source,
            MediaSource::File("/m/1.mkv".into())
        );
    }

    #[test]
    fn parses_extended_m3u() {
        let text = "\u{feff}#EXTM3U\n#EXTINF:123,Artist - Song\nsong.mp3\n\n# comment\nhttps://x.org/a.mp4\npipe:0\n#EXTINF:-1,Live\nhttp://radio.example/stream\n";
        let e = parse_m3u(text, Some(Path::new("/music")));
        assert_eq!(e.len(), 3, "pipe: is rejected");
        assert_eq!(e[0].source, MediaSource::File("/music/song.mp3".into()));
        assert_eq!(e[0].title.as_deref(), Some("Artist - Song"));
        assert_eq!(e[0].duration, Some(MediaTime::from_millis(123_000)));
        assert_eq!(e[1].title, None);
        assert_eq!(e[2].duration, None);
        assert_eq!(e[2].title.as_deref(), Some("Live"));
    }

    #[test]
    fn parses_pls() {
        let text = "[playlist]\nFile2=b.flac\nFile1=http://s.example/x\nTitle1=Stream\nLength1=-1\nLength2=61\nNumberOfEntries=2\n";
        let e = parse_pls(text, Some(Path::new("/d")));
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].source, MediaSource::Url("http://s.example/x".into()));
        assert_eq!(e[0].title.as_deref(), Some("Stream"));
        assert_eq!(e[1].source, MediaSource::File("/d/b.flac".into()));
        assert_eq!(e[1].duration, Some(MediaTime::from_millis(61_000)));
    }

    #[test]
    fn round_trips_through_m3u8_and_pls() {
        let mut p = pl(2);
        p.get_mut(0).unwrap().title = Some("First".into());
        let m3u = write_m3u8(p.items());
        let back = parse_m3u(&m3u, None);
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].title.as_deref(), Some("First"));
        assert_eq!(back[1].source, p.items()[1].source);
        let pls = write_pls(p.items());
        assert_eq!(parse_pls(&pls, None).len(), 2);
    }

    #[test]
    fn detects_hls() {
        assert!(is_hls("#EXTM3U\n#EXT-X-TARGETDURATION:6\nseg1.ts\n"));
        assert!(!is_hls("#EXTM3U\n#EXTINF:1,a\na.mp3\n"));
    }

    #[test]
    fn repeat_cycles() {
        assert_eq!(RepeatMode::Off.cycle(), RepeatMode::All);
        assert_eq!(RepeatMode::All.cycle(), RepeatMode::One);
        assert_eq!(RepeatMode::One.cycle(), RepeatMode::Off);
    }
}
