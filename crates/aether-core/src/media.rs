//! Media sources, URL validation, file classification and discovery helpers.

use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::fmt;
use std::path::{Path, PathBuf};

/// Where media comes from. Constructed only through [`MediaSource::parse`]
/// or [`MediaSource::file`], which validate the input.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MediaSource {
    File(PathBuf),
    Url(String),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SourceError {
    #[error("the location is empty")]
    Empty,
    #[error("the location is too long")]
    TooLong,
    #[error("the location contains control characters")]
    ControlCharacters,
    #[error("unsupported protocol \u{201c}{0}\u{201d}")]
    UnsupportedScheme(String),
    #[error("malformed URL")]
    Malformed,
}

/// Network protocols the player will open. Everything else (e.g. `pipe:`,
/// `concat:`, `subfile:`) is refused before reaching FFmpeg.
pub const ALLOWED_SCHEMES: &[&str] = &[
    "http", "https", "rtsp", "rtsps", "rtmp", "rtmps", "rtp", "udp", "mms", "mmsh", "ftp", "sftp",
    "smb",
];

const MAX_URL_LEN: usize = 8 * 1024;

impl MediaSource {
    pub fn file(path: impl Into<PathBuf>) -> Self {
        Self::File(path.into())
    }

    /// Parses user input: a local path, a `file://` URL or a network URL.
    pub fn parse(input: &str) -> Result<Self, SourceError> {
        let s = input.trim();
        if s.is_empty() {
            return Err(SourceError::Empty);
        }
        // A file:// URI can be three times longer than its path, because any
        // byte may be percent-encoded; the path itself is checked below.
        if s.len() > 3 * MAX_URL_LEN {
            return Err(SourceError::TooLong);
        }
        if s.chars().any(|c| c.is_control()) {
            return Err(SourceError::ControlCharacters);
        }
        let Some((scheme, rest)) = split_scheme(s) else {
            if s.len() > MAX_URL_LEN {
                return Err(SourceError::TooLong);
            }
            return Ok(Self::File(PathBuf::from(s)));
        };
        let scheme_l = scheme.to_ascii_lowercase();
        if scheme_l == "file" {
            let path = rest.strip_prefix("//").ok_or(SourceError::Malformed)?;
            // file://host/path — only empty host or localhost is local.
            let path = path.strip_prefix("localhost").unwrap_or(path);
            if !path.starts_with('/') {
                return Err(SourceError::Malformed);
            }
            let decoded = percent_decode(path).ok_or(SourceError::Malformed)?;
            if decoded.len() > MAX_URL_LEN {
                return Err(SourceError::TooLong);
            }
            #[cfg(windows)]
            let decoded = decoded.trim_start_matches('/').replace('/', "\\");
            return Ok(Self::File(PathBuf::from(decoded)));
        }
        if s.len() > MAX_URL_LEN {
            return Err(SourceError::TooLong);
        }
        if !ALLOWED_SCHEMES.contains(&scheme_l.as_str()) {
            return Err(SourceError::UnsupportedScheme(scheme.to_owned()));
        }
        let host_part = rest.strip_prefix("//").ok_or(SourceError::Malformed)?;
        let host = host_part.split(['/', '?', '#']).next().unwrap_or("");
        let host = host.rsplit('@').next().unwrap_or(host);
        if host.is_empty() && scheme_l != "udp" && scheme_l != "rtp" {
            return Err(SourceError::Malformed);
        }
        if s.contains(char::is_whitespace) {
            return Err(SourceError::Malformed);
        }
        Ok(Self::Url(s.to_owned()))
    }

    /// The string handed to FFmpeg.
    pub fn to_ffmpeg_url(&self) -> String {
        match self {
            // Prefix with file: so a local name like "http:foo" or "pipe:0"
            // is never interpreted as a protocol.
            Self::File(p) => format!("file:{}", p.display()),
            Self::Url(u) => u.clone(),
        }
    }

    /// A URI suitable for handing to other programs (e.g. desktop media
    /// widgets): `file://` with percent-encoding for local files; for
    /// network URLs any `user:password@` part is removed so credentials are
    /// never shared.
    pub fn to_uri(&self) -> String {
        match self {
            Self::File(p) => {
                #[cfg(unix)]
                let bytes = std::os::unix::ffi::OsStrExt::as_bytes(p.as_os_str()).to_vec();
                #[cfg(not(unix))]
                let bytes = {
                    let s = p.to_string_lossy().replace('\\', "/");
                    if s.starts_with('/') {
                        s
                    } else {
                        format!("/{s}")
                    }
                    .into_bytes()
                };
                let mut out = String::from("file://");
                for b in bytes {
                    // ':' stays literal so Windows drives read "file:///C:/…".
                    if b.is_ascii_alphanumeric() || b"/-._~:".contains(&b) {
                        out.push(b as char);
                    } else {
                        out.push_str(&format!("%{b:02X}"));
                    }
                }
                out
            }
            Self::Url(u) => match u.split_once("://") {
                Some((scheme, rest)) => {
                    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
                    let (authority, tail) = rest.split_at(end);
                    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
                    format!("{scheme}://{host}{tail}")
                }
                None => u.clone(),
            },
        }
    }

    /// The full location for showing on screen (tooltips, media
    /// information): the plain path for files, and the URL without any
    /// `user:password@` part for network sources. Playlist export and
    /// "Copy location" use [`Display`](fmt::Display) instead, which keeps the
    /// URL intact so it can be replayed.
    pub fn location_for_display(&self) -> String {
        match self {
            Self::File(p) => p.display().to_string(),
            Self::Url(_) => self.to_uri(),
        }
    }

    pub fn is_network(&self) -> bool {
        matches!(self, Self::Url(_))
    }

    pub fn as_path(&self) -> Option<&Path> {
        match self {
            Self::File(p) => Some(p),
            Self::Url(_) => None,
        }
    }

    /// Short name for titles and lists.
    pub fn display_name(&self) -> String {
        match self {
            Self::File(p) => p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.display().to_string()),
            Self::Url(_) => {
                // Work from the credential-free form so a `user:password@`
                // authority can never become a title.
                let u = &self.to_uri();
                let no_query = u.split(['?', '#']).next().unwrap_or(u);
                let last = no_query
                    .trim_end_matches('/')
                    .rsplit('/')
                    .next()
                    .unwrap_or(no_query);
                percent_decode(last)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| u.clone())
            }
        }
    }

    /// Stable key for resume positions and history (path or URL).
    pub fn key(&self) -> String {
        match self {
            Self::File(p) => p.to_string_lossy().into_owned(),
            Self::Url(u) => u.clone(),
        }
    }
}

impl fmt::Display for MediaSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(p) => write!(f, "{}", p.display()),
            Self::Url(u) => f.write_str(u),
        }
    }
}

fn split_scheme(s: &str) -> Option<(&str, &str)> {
    let idx = s.find(':')?;
    let scheme = &s[..idx];
    // Windows drive letters ("C:\...") are paths, not schemes.
    if scheme.len() < 2 || !scheme.chars().next()?.is_ascii_alphabetic() {
        return None;
    }
    if !scheme
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return None;
    }
    Some((scheme, &s[idx + 1..]))
}

/// Decodes `%XX` escapes; returns `None` on malformed escapes or invalid UTF-8.
pub fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = b.get(i + 1..i + 3)?;
            let v = u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

// ---------------------------------------------------------------------------
// File classification
// ---------------------------------------------------------------------------

pub const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "m4v", "mkv", "webm", "mov", "avi", "wmv", "asf", "flv", "f4v", "mpg", "mpeg", "m2v",
    "ts", "m2ts", "mts", "vob", "ogv", "3gp", "3g2", "mxf", "divx", "rm", "rmvb", "y4m", "dv",
    "hevc", "264", "265", "av1", "ivf",
];
pub const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "aac", "m4a", "m4b", "flac", "wav", "ogg", "oga", "opus", "wma", "aiff", "aif", "alac",
    "ape", "wv", "mka", "ac3", "eac3", "dts", "mpc", "tta", "caf", "amr", "au", "mid", "spx",
];
pub const SUBTITLE_EXTENSIONS: &[&str] = &[
    "srt", "ass", "ssa", "vtt", "sub", "idx", "sup", "smi", "txt", "ttml",
];
pub const PLAYLIST_EXTENSIONS: &[&str] = &["m3u", "m3u8", "pls"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileClass {
    Video,
    Audio,
    Subtitle,
    Playlist,
    Other,
}

pub fn classify(path: &Path) -> FileClass {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return FileClass::Other;
    };
    let ext = ext.to_ascii_lowercase();
    let e = ext.as_str();
    if VIDEO_EXTENSIONS.contains(&e) {
        FileClass::Video
    } else if AUDIO_EXTENSIONS.contains(&e) {
        FileClass::Audio
    } else if PLAYLIST_EXTENSIONS.contains(&e) {
        FileClass::Playlist
    } else if SUBTITLE_EXTENSIONS.contains(&e) && e != "txt" {
        FileClass::Subtitle
    } else {
        FileClass::Other
    }
}

pub fn is_playable(path: &Path) -> bool {
    matches!(classify(path), FileClass::Video | FileClass::Audio)
}

/// Natural ("human") ordering: "Episode 2" < "Episode 10", case-insensitive.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut ai, mut bi) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(c) = ai.peek().copied().filter(char::is_ascii_digit) {
                    na.push(c);
                    ai.next();
                }
                let mut nb = String::new();
                while let Some(c) = bi.peek().copied().filter(char::is_ascii_digit) {
                    nb.push(c);
                    bi.next();
                }
                let ta = na.trim_start_matches('0');
                let tb = nb.trim_start_matches('0');
                let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(x), Some(y)) => {
                let ord = x.to_lowercase().cmp(y.to_lowercase());
                if ord != Ordering::Equal {
                    return ord;
                }
                ai.next();
                bi.next();
            }
        }
    }
}

/// Sorts paths by file name using [`natural_cmp`].
pub fn sort_natural(paths: &mut [PathBuf]) {
    paths.sort_by(|a, b| {
        let an = a
            .file_name()
            .map(|n| n.to_string_lossy())
            .unwrap_or_default();
        let bn = b
            .file_name()
            .map(|n| n.to_string_lossy())
            .unwrap_or_default();
        natural_cmp(&an, &bn)
    });
}

/// External subtitles for `video` among `candidates` (typically the files in
/// its directory): same stem, optionally followed by `.lang`/`.forced` tags.
/// Best matches (exact stem) first.
pub fn find_external_subtitles(video: &Path, candidates: &[PathBuf]) -> Vec<PathBuf> {
    let Some(stem) = video
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
    else {
        return Vec::new();
    };
    let mut found: Vec<(u8, PathBuf)> = candidates
        .iter()
        .filter(|c| classify(c) == FileClass::Subtitle)
        // .sub next to .idx is VobSub data, opened through the .idx
        .filter(|c| {
            !(c.extension().is_some_and(|e| e.eq_ignore_ascii_case("sub"))
                && c.with_extension("idx").exists())
        })
        .filter_map(|c| {
            let cs = c.file_stem()?.to_string_lossy().to_lowercase();
            if cs == stem {
                Some((0, c.clone()))
            } else if cs.starts_with(&stem) && cs[stem.len()..].starts_with(['.', '_', '-']) {
                Some((1, c.clone()))
            } else {
                None
            }
        })
        .collect();
    found.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| natural_cmp(&a.1.to_string_lossy(), &b.1.to_string_lossy()))
    });
    found.into_iter().map(|(_, p)| p).collect()
}

/// Guesses an ISO-639 language tag from a subtitle file name such as
/// `Movie.en.srt` or `Movie.eng.forced.srt`.
pub fn subtitle_language_hint(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_string_lossy().to_lowercase();
    let tokens: Vec<&str> = stem.split(['.', '_', '-']).skip(1).collect();
    tokens
        .into_iter()
        .rev()
        .find(|t| {
            (t.len() == 2 || t.len() == 3)
                && t.chars().all(|c| c.is_ascii_alphabetic())
                && *t != "sdh"
        })
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_paths_and_urls() {
        assert_eq!(
            MediaSource::parse("/tmp/a.mkv").unwrap(),
            MediaSource::File("/tmp/a.mkv".into())
        );
        assert_eq!(
            MediaSource::parse("  movie.mp4 ").unwrap(),
            MediaSource::File("movie.mp4".into())
        );
        assert_eq!(
            MediaSource::parse("C:\\Videos\\a.mkv").unwrap(),
            MediaSource::File("C:\\Videos\\a.mkv".into())
        );
        assert_eq!(
            MediaSource::parse("https://example.com/live.m3u8").unwrap(),
            MediaSource::Url("https://example.com/live.m3u8".into())
        );
        assert_eq!(
            MediaSource::parse("udp://@:1234").unwrap(),
            MediaSource::Url("udp://@:1234".into())
        );
        #[cfg(not(windows))]
        assert_eq!(
            MediaSource::parse("file:///tmp/a%20b.mkv").unwrap(),
            MediaSource::File("/tmp/a b.mkv".into())
        );
    }

    #[test]
    fn rejects_dangerous_or_malformed_input() {
        assert_eq!(MediaSource::parse(""), Err(SourceError::Empty));
        assert!(matches!(
            MediaSource::parse("pipe:0"),
            Err(SourceError::UnsupportedScheme(_))
        ));
        assert!(matches!(
            MediaSource::parse("concat:a|b"),
            Err(SourceError::UnsupportedScheme(_))
        ));
        assert!(matches!(
            MediaSource::parse("javascript:alert(1)"),
            Err(SourceError::UnsupportedScheme(_))
        ));
        assert_eq!(
            MediaSource::parse("http:/nohost"),
            Err(SourceError::Malformed)
        );
        assert_eq!(
            MediaSource::parse("http://a b"),
            Err(SourceError::Malformed)
        );
        assert_eq!(
            MediaSource::parse("file://remote/x"),
            Err(SourceError::Malformed)
        );
        assert_eq!(
            MediaSource::parse("/tmp/a\u{0}b"),
            Err(SourceError::ControlCharacters)
        );
        assert_eq!(
            MediaSource::parse(&"a".repeat(9000)),
            Err(SourceError::TooLong)
        );
    }

    #[cfg(unix)]
    #[test]
    fn long_paths_survive_percent_encoding() {
        // Found by the media_source fuzz target: a path within the limit
        // can triple in length as a file:// URI.
        let src = MediaSource::File(PathBuf::from(format!("/{}", "(".repeat(4000))));
        let uri = src.to_uri();
        assert!(uri.len() > MAX_URL_LEN);
        assert_eq!(MediaSource::parse(&uri), Ok(src));
        let too_long = format!("file:///{}", "%28".repeat(MAX_URL_LEN));
        assert_eq!(MediaSource::parse(&too_long), Err(SourceError::TooLong));
    }

    #[test]
    fn local_files_never_become_protocols() {
        assert_eq!(
            MediaSource::File("pipe:0".into()).to_ffmpeg_url(),
            "file:pipe:0"
        );
    }

    #[test]
    fn uris_round_trip_and_hide_credentials() {
        #[cfg(not(windows))]
        let (path, want) = ("/tmp/a b/ü#1:2.mkv", "file:///tmp/a%20b/%C3%BC%231:2.mkv");
        #[cfg(windows)]
        let (path, want) = (r"C:\tmp\a b\ü#1.mkv", "file:///C:/tmp/a%20b/%C3%BC%231.mkv");
        let f = MediaSource::File(path.into());
        let uri = f.to_uri();
        assert_eq!(uri, want);
        assert_eq!(MediaSource::parse(&uri).unwrap(), f);
        let u = MediaSource::parse("https://user:secret@example.com/live/a.m3u8?x=1").unwrap();
        assert_eq!(u.to_uri(), "https://example.com/live/a.m3u8?x=1");
        let u = MediaSource::parse("http://example.com/a@b").unwrap();
        assert_eq!(u.to_uri(), "http://example.com/a@b");
    }

    #[test]
    fn locations_shown_on_screen_hide_credentials() {
        let u = MediaSource::Url("https://user:secret@x.org/a.mkv".into());
        assert_eq!(u.location_for_display(), "https://x.org/a.mkv");
        assert_eq!(u.to_string(), "https://user:secret@x.org/a.mkv");
        let f = MediaSource::File("/a b/c.mkv".into());
        assert_eq!(f.location_for_display(), "/a b/c.mkv");
    }

    #[test]
    fn display_names() {
        assert_eq!(
            MediaSource::File("/a/b/Movie.mkv".into()).display_name(),
            "Movie.mkv"
        );
        assert_eq!(
            MediaSource::Url("https://x.org/v/My%20Clip.mp4?t=1".into()).display_name(),
            "My Clip.mp4"
        );
        assert_eq!(
            MediaSource::Url("https://x.org/".into()).display_name(),
            "x.org"
        );
        assert_eq!(
            MediaSource::Url("https://user:secret@x.org/".into()).display_name(),
            "x.org"
        );
        assert_eq!(
            MediaSource::Url("rtsp://user:secret@cam.local".into()).display_name(),
            "cam.local"
        );
    }

    #[test]
    fn classification() {
        assert_eq!(classify(Path::new("a.MKV")), FileClass::Video);
        assert_eq!(classify(Path::new("a.flac")), FileClass::Audio);
        assert_eq!(classify(Path::new("a.srt")), FileClass::Subtitle);
        assert_eq!(classify(Path::new("a.m3u8")), FileClass::Playlist);
        assert_eq!(classify(Path::new("a.txt")), FileClass::Other);
        assert_eq!(classify(Path::new("noext")), FileClass::Other);
    }

    #[test]
    fn natural_sorting() {
        let mut v = vec!["Ep 10.mkv", "ep 2.mkv", "Ep 1.mkv", "Ep 02b.mkv"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["Ep 1.mkv", "ep 2.mkv", "Ep 02b.mkv", "Ep 10.mkv"]);
    }

    #[test]
    fn subtitle_discovery() {
        let c: Vec<PathBuf> = [
            "Movie.en.srt",
            "Movie.srt",
            "Movie 2.srt",
            "Other.srt",
            "Movie.mkv",
            "Movie.forced.ass",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        let found = find_external_subtitles(Path::new("Movie.mkv"), &c);
        assert_eq!(found[0], PathBuf::from("Movie.srt"));
        assert!(found.contains(&PathBuf::from("Movie.en.srt")));
        assert!(found.contains(&PathBuf::from("Movie.forced.ass")));
        assert!(
            !found.contains(&PathBuf::from("Movie 2.srt")),
            "a different title must not match"
        );
        assert!(!found.contains(&PathBuf::from("Other.srt")));
        assert_eq!(
            subtitle_language_hint(Path::new("Movie.en.srt")).as_deref(),
            Some("en")
        );
        assert_eq!(
            subtitle_language_hint(Path::new("Movie.eng.forced.srt")).as_deref(),
            Some("eng")
        );
        assert_eq!(subtitle_language_hint(Path::new("Movie.srt")), None);
    }
}
