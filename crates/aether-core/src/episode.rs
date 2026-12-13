//! Next-episode detection from file names ("Show.S01E02.mkv", "Show 1x03",
//! "Show - 04.mkv").

use crate::media::{is_playable, natural_cmp};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpisodeKey {
    /// Normalised series name (lowercase alphanumerics).
    pub series: String,
    pub season: u32,
    pub episode: u32,
}

fn normalise(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn digits_at(b: &[u8], i: usize, max: usize) -> Option<(u32, usize)> {
    let mut j = i;
    while j < b.len() && j - i < max && b[j].is_ascii_digit() {
        j += 1;
    }
    if j == i || (j < b.len() && b[j].is_ascii_digit()) {
        return None;
    }
    std::str::from_utf8(&b[i..j])
        .ok()?
        .parse()
        .ok()
        .map(|n| (n, j))
}

/// Parses an episode key from a file stem.
pub fn parse_episode(stem: &str) -> Option<EpisodeKey> {
    let lower = stem.to_ascii_lowercase();
    let b = lower.as_bytes();
    // S01E02 / s1e2
    for i in 0..b.len() {
        if b[i] == b's'
            && (i == 0 || !b[i - 1].is_ascii_alphanumeric())
            && let Some((season, j)) = digits_at(b, i + 1, 2)
            && j < b.len()
            && b[j] == b'e'
            && let Some((episode, _)) = digits_at(b, j + 1, 3)
        {
            return Some(EpisodeKey {
                series: normalise(&stem[..i]),
                season,
                episode,
            });
        }
    }
    // 1x02
    for i in 0..b.len() {
        if b[i].is_ascii_digit()
            && (i == 0 || !b[i - 1].is_ascii_alphanumeric())
            && let Some((season, j)) = digits_at(b, i, 2)
            && j < b.len()
            && b[j] == b'x'
            && let Some((episode, _)) = digits_at(b, j + 1, 3)
        {
            return Some(EpisodeKey {
                series: normalise(&stem[..i]),
                season,
                episode,
            });
        }
    }
    // "Episode 4", "Ep.04", "E04"
    for marker in ["episode", "ep", "e"] {
        let mut from = 0;
        while let Some(pos) = lower[from..].find(marker) {
            let i = from + pos;
            from = i + 1;
            if i > 0 && b[i - 1].is_ascii_alphanumeric() {
                continue;
            }
            let mut j = i + marker.len();
            while j < b.len() && matches!(b[j], b' ' | b'.' | b'_' | b'-') {
                j += 1;
            }
            if let Some((episode, _)) = digits_at(b, j, 3) {
                return Some(EpisodeKey {
                    series: normalise(&stem[..i]),
                    season: 1,
                    episode,
                });
            }
        }
    }
    // "Show - 04" : trailing number after a separator, ignoring years/resolutions.
    let trimmed = lower.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
    let tb = trimmed.as_bytes();
    let mut k = tb.len();
    while k > 0 && tb[k - 1].is_ascii_digit() {
        k -= 1;
    }
    let num = &trimmed[k..];
    if !num.is_empty() && num.len() <= 3 && k > 0 && matches!(tb[k - 1], b' ' | b'-' | b'_' | b'.')
    {
        let episode: u32 = num.parse().ok()?;
        return Some(EpisodeKey {
            series: normalise(&stem[..k]),
            season: 1,
            episode,
        });
    }
    None
}

/// Finds the next episode of `current` among `siblings` (files in the same
/// folder). Falls back to `None` when the name carries no episode number.
pub fn find_next_episode(current: &Path, siblings: &[PathBuf]) -> Option<PathBuf> {
    let key = parse_episode(&current.file_stem()?.to_string_lossy())?;
    let mut best: Option<(u32, u32, &PathBuf)> = None;
    for s in siblings {
        if s == current || !is_playable(s) {
            continue;
        }
        let Some(k) = s
            .file_stem()
            .and_then(|st| parse_episode(&st.to_string_lossy()))
        else {
            continue;
        };
        if k.series != key.series {
            continue;
        }
        let after = (k.season, k.episode) > (key.season, key.episode);
        if !after {
            continue;
        }
        let better = match best {
            None => true,
            Some((bs, be, bp)) => {
                (k.season, k.episode) < (bs, be)
                    || ((k.season, k.episode) == (bs, be)
                        && natural_cmp(&s.to_string_lossy(), &bp.to_string_lossy()).is_lt())
            }
        };
        if better {
            best = Some((k.season, k.episode, s));
        }
    }
    best.map(|(_, _, p)| p.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_patterns() {
        let k = parse_episode("The.Show.S02E05.1080p.WEB").unwrap();
        assert_eq!((k.series.as_str(), k.season, k.episode), ("theshow", 2, 5));
        let k = parse_episode("Show 1x03 Title").unwrap();
        assert_eq!((k.season, k.episode), (1, 3));
        let k = parse_episode("Anime - Episode 12").unwrap();
        assert_eq!((k.series.as_str(), k.episode), ("anime", 12));
        let k = parse_episode("[Group] Anime - 07").unwrap();
        assert_eq!(k.episode, 7);
        assert!(parse_episode("Movie (2019)").is_none());
        assert!(parse_episode("Holiday video").is_none());
    }

    #[test]
    fn finds_next_including_season_rollover() {
        let files: Vec<PathBuf> = [
            "Show.S01E01.mkv",
            "Show.S01E02.mkv",
            "Show.S01E10.mkv",
            "Show.S02E01.mkv",
            "Other.S01E03.mkv",
            "Show.S01E03.srt",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        assert_eq!(
            find_next_episode(Path::new("Show.S01E01.mkv"), &files),
            Some(PathBuf::from("Show.S01E02.mkv"))
        );
        assert_eq!(
            find_next_episode(Path::new("Show.S01E02.mkv"), &files),
            Some(PathBuf::from("Show.S01E10.mkv"))
        );
        assert_eq!(
            find_next_episode(Path::new("Show.S01E10.mkv"), &files),
            Some(PathBuf::from("Show.S02E01.mkv"))
        );
        assert_eq!(
            find_next_episode(Path::new("Show.S02E01.mkv"), &files),
            None
        );
    }
}
