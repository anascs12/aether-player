//! The media library: watched folders, scanned media, play history and
//! resume positions, stored in a local SQLite database.
//!
//! Nothing here leaves the machine. History can be cleared at any time and
//! the UI does not record anything when history is disabled in Privacy
//! settings.

use aether_core::MediaSource;
use aether_core::media::{FileClass, classify};
use aether_core::playlist::scan_folder;
use aether_core::time::MediaTime;
use rusqlite::{Connection, OptionalExtension, Row, params};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Upper bound on files indexed per folder scan.
pub const MAX_FILES_PER_FOLDER: usize = 50_000;

const SCHEMA_VERSION: i32 = 1;

#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("cannot read folder: {0}")]
    Io(#[from] std::io::Error),
    #[error("the library database was created by a newer version (schema {0})")]
    NewerSchema(i32),
    #[error("the path is not valid UTF-8")]
    NonUtf8Path,
}

pub type Result<T> = std::result::Result<T, LibraryError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Video,
    Audio,
    /// Network streams and anything not classified by extension.
    Other,
}

impl Kind {
    fn to_i64(self) -> i64 {
        match self {
            Kind::Video => 0,
            Kind::Audio => 1,
            Kind::Other => 2,
        }
    }
    fn from_i64(v: i64) -> Self {
        match v {
            0 => Kind::Video,
            1 => Kind::Audio,
            _ => Kind::Other,
        }
    }
    fn of(source: &MediaSource) -> Self {
        match source.as_path().map(classify) {
            Some(FileClass::Video) => Kind::Video,
            Some(FileClass::Audio) => Kind::Audio,
            _ => Kind::Other,
        }
    }
}

/// One media item.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: i64,
    pub source: MediaSource,
    pub title: String,
    pub kind: Kind,
    pub duration: Option<MediaTime>,
    pub size: Option<u64>,
    /// Unix seconds.
    pub added: i64,
    /// Unix seconds.
    pub last_played: Option<i64>,
    pub play_count: u32,
    pub resume: Option<MediaTime>,
    /// Library folder the file was found in (`None`: history only).
    pub folder: Option<i64>,
}

impl Entry {
    /// Fraction watched (for progress indicators).
    pub fn progress(&self) -> Option<f32> {
        let (r, d) = (self.resume?, self.duration?);
        (d.as_micros() > 0).then(|| (r.as_secs_f64() / d.as_secs_f64()).clamp(0.0, 1.0) as f32)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub id: i64,
    pub path: PathBuf,
    /// Unix seconds of the last completed scan.
    pub scanned: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    #[default]
    Title,
    RecentlyAdded,
    RecentlyPlayed,
    Duration,
}

#[derive(Debug, Clone, Default)]
pub struct Query {
    /// Case-insensitive substring of the title or location.
    pub search: String,
    pub kind: Option<Kind>,
    pub folder: Option<i64>,
    pub sort: Sort,
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ScanReport {
    pub added: usize,
    pub removed: usize,
    pub total: usize,
    /// The scan stopped at [`MAX_FILES_PER_FOLDER`].
    pub truncated: bool,
}

pub struct Library {
    conn: Connection,
}

impl std::fmt::Debug for Library {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Library")
    }
}

fn now_s() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn location(source: &MediaSource) -> Result<(String, bool)> {
    match source {
        MediaSource::File(p) => Ok((
            p.to_str().ok_or(LibraryError::NonUtf8Path)?.to_owned(),
            false,
        )),
        MediaSource::Url(u) => Ok((u.clone(), true)),
    }
}

fn like_pattern(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('%');
    for c in s.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('%');
    out
}

const COLUMNS: &str = "id, location, is_url, title, kind, duration_us, size, added, last_played, play_count, resume_us, folder_id";

fn entry(row: &Row<'_>) -> rusqlite::Result<Entry> {
    let loc: String = row.get(1)?;
    let is_url: bool = row.get(2)?;
    Ok(Entry {
        id: row.get(0)?,
        source: if is_url {
            MediaSource::Url(loc)
        } else {
            MediaSource::File(PathBuf::from(loc))
        },
        title: row.get(3)?,
        kind: Kind::from_i64(row.get(4)?),
        duration: row.get::<_, Option<i64>>(5)?.map(MediaTime::from_micros),
        size: row.get::<_, Option<i64>>(6)?.map(|v| v.max(0) as u64),
        added: row.get(7)?,
        last_played: row.get(8)?,
        play_count: row.get::<_, i64>(9)?.clamp(0, u32::MAX as i64) as u32,
        resume: row.get::<_, Option<i64>>(10)?.map(MediaTime::from_micros),
        folder: row.get(11)?,
    })
}

impl Library {
    /// Opens (creating if needed) the database at `path`.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.busy_timeout(std::time::Duration::from_secs(2))?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        // WAL is not available for in-memory databases; ignore failures.
        let _ = conn.pragma_update(None, "journal_mode", "WAL");
        let version: i32 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version > SCHEMA_VERSION {
            return Err(LibraryError::NewerSchema(version));
        }
        if version < 1 {
            conn.execute_batch(
                "BEGIN;
                 CREATE TABLE IF NOT EXISTS folders (
                     id INTEGER PRIMARY KEY,
                     path TEXT NOT NULL UNIQUE,
                     scanned INTEGER
                 );
                 CREATE TABLE IF NOT EXISTS media (
                     id INTEGER PRIMARY KEY,
                     location TEXT NOT NULL UNIQUE,
                     is_url INTEGER NOT NULL DEFAULT 0,
                     title TEXT NOT NULL,
                     kind INTEGER NOT NULL DEFAULT 2,
                     duration_us INTEGER,
                     size INTEGER,
                     mtime INTEGER,
                     added INTEGER NOT NULL,
                     last_played INTEGER,
                     play_count INTEGER NOT NULL DEFAULT 0,
                     resume_us INTEGER,
                     folder_id INTEGER REFERENCES folders(id) ON DELETE SET NULL
                 );
                 CREATE INDEX IF NOT EXISTS media_folder ON media(folder_id);
                 CREATE INDEX IF NOT EXISTS media_last_played ON media(last_played);
                 PRAGMA user_version = 1;
                 COMMIT;",
            )?;
        }
        Ok(Self { conn })
    }

    // -- folders ----------------------------------------------------------

    pub fn add_folder(&self, path: &Path) -> Result<i64> {
        let p = path.to_str().ok_or(LibraryError::NonUtf8Path)?;
        self.conn
            .execute("INSERT OR IGNORE INTO folders(path) VALUES (?1)", [p])?;
        Ok(self
            .conn
            .query_row("SELECT id FROM folders WHERE path = ?1", [p], |r| r.get(0))?)
    }

    /// Removes a folder and the items found in it that have no history.
    pub fn remove_folder(&self, id: i64) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM media WHERE folder_id = ?1 AND last_played IS NULL",
            [id],
        )?;
        tx.execute("DELETE FROM folders WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(())
    }

    pub fn folders(&self) -> Result<Vec<Folder>> {
        let mut st = self
            .conn
            .prepare("SELECT id, path, scanned FROM folders ORDER BY path")?;
        let rows = st.query_map([], |r| {
            Ok(Folder {
                id: r.get(0)?,
                path: PathBuf::from(r.get::<_, String>(1)?),
                scanned: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn folder_path(&self, id: i64) -> Result<PathBuf> {
        let p: String =
            self.conn
                .query_row("SELECT path FROM folders WHERE id = ?1", [id], |r| r.get(0))?;
        Ok(PathBuf::from(p))
    }

    /// Indexes the playable files under a folder (recursively), and forgets
    /// files that disappeared from it. Blocks on file-system I/O: callers
    /// with a UI should list files with [`list_folder`] on another thread
    /// and pass the result to [`Library::index_files`].
    pub fn scan(&self, folder_id: i64) -> Result<ScanReport> {
        let files = list_folder(&self.folder_path(folder_id)?)?;
        self.index_files(folder_id, &files)
    }

    /// Records `files` as the content of a folder.
    pub fn index_files(&self, folder_id: i64, files: &[FileFact]) -> Result<ScanReport> {
        let mut report = ScanReport {
            total: files.len(),
            truncated: files.len() >= MAX_FILES_PER_FOLDER,
            ..Default::default()
        };
        let now = now_s();
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut existing = std::collections::HashSet::new();
            let mut st = tx.prepare("SELECT location FROM media WHERE folder_id = ?1")?;
            for loc in st.query_map([folder_id], |r| r.get::<_, String>(0))? {
                existing.insert(loc?);
            }
            let mut insert = tx.prepare(
                "INSERT INTO media(location, is_url, title, kind, size, mtime, added, folder_id)
                 VALUES (?1, 0, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(location) DO UPDATE SET folder_id = excluded.folder_id,
                     size = excluded.size, mtime = excluded.mtime",
            )?;
            let mut seen = std::collections::HashSet::new();
            for f in files {
                let Some(loc) = f.path.to_str() else { continue };
                seen.insert(loc.to_owned());
                let src = MediaSource::File(f.path.clone());
                insert.execute(params![
                    loc,
                    src.display_name(),
                    Kind::of(&src).to_i64(),
                    f.size.map(|v| v as i64),
                    f.mtime,
                    now,
                    folder_id
                ])?;
                if !existing.contains(loc) {
                    report.added += 1;
                }
            }
            let mut del =
                tx.prepare("DELETE FROM media WHERE location = ?1 AND last_played IS NULL")?;
            let mut detach = tx.prepare("UPDATE media SET folder_id = NULL WHERE location = ?1")?;
            // A truncated scan cannot tell vanished files from unvisited ones.
            if !report.truncated {
                for gone in existing.difference(&seen) {
                    if del.execute([gone])? == 0 {
                        detach.execute([gone])?;
                    }
                    report.removed += 1;
                }
            }
            tx.execute(
                "UPDATE folders SET scanned = ?1 WHERE id = ?2",
                params![now, folder_id],
            )?;
        }
        tx.commit()?;
        Ok(report)
    }

    // -- items ------------------------------------------------------------

    pub fn query(&self, q: &Query) -> Result<Vec<Entry>> {
        let order = match q.sort {
            Sort::Title => "title COLLATE NOCASE ASC",
            Sort::RecentlyAdded => "added DESC, title COLLATE NOCASE",
            Sort::RecentlyPlayed => "last_played IS NULL, last_played DESC",
            Sort::Duration => "duration_us IS NULL, duration_us DESC",
        };
        let sql = format!(
            "SELECT {COLUMNS} FROM media
             WHERE folder_id IS NOT NULL
               AND (?1 = '%%' OR title LIKE ?1 ESCAPE '\\' OR location LIKE ?1 ESCAPE '\\')
               AND (?2 IS NULL OR kind = ?2)
               AND (?3 IS NULL OR folder_id = ?3)
             ORDER BY {order} LIMIT ?4"
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(
            params![
                like_pattern(q.search.trim()),
                q.kind.map(Kind::to_i64),
                q.folder,
                q.limit.map_or(-1, i64::from)
            ],
            entry,
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn get(&self, source: &MediaSource) -> Result<Option<Entry>> {
        let (loc, _) = location(source)?;
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {COLUMNS} FROM media WHERE location = ?1"),
                [loc],
                entry,
            )
            .optional()?)
    }

    /// Recently played items, newest first.
    pub fn recent(&self, limit: u32) -> Result<Vec<Entry>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {COLUMNS} FROM media WHERE last_played IS NOT NULL ORDER BY last_played DESC, id DESC LIMIT ?1"
        ))?;
        let rows = st.query_map([limit], entry)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn upsert(&self, source: &MediaSource, title: &str) -> Result<String> {
        let (loc, is_url) = location(source)?;
        let title = if title.is_empty() {
            source.display_name()
        } else {
            title.to_owned()
        };
        self.conn.execute(
            "INSERT INTO media(location, is_url, title, kind, added) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(location) DO NOTHING",
            params![loc, is_url, title, Kind::of(source).to_i64(), now_s()],
        )?;
        Ok(loc)
    }

    /// Records that `source` started playing.
    pub fn record_play(
        &self,
        source: &MediaSource,
        title: &str,
        duration: Option<MediaTime>,
    ) -> Result<()> {
        let loc = self.upsert(source, title)?;
        self.conn.execute(
            "UPDATE media SET last_played = ?2, play_count = play_count + 1,
                 duration_us = COALESCE(?3, duration_us),
                 title = CASE WHEN ?4 != '' THEN ?4 ELSE title END
             WHERE location = ?1",
            params![loc, now_s(), duration.map(MediaTime::as_micros), title],
        )?;
        Ok(())
    }

    /// Stores (or with `None` clears) the resume position.
    pub fn set_resume(&self, source: &MediaSource, position: Option<MediaTime>) -> Result<()> {
        let (loc, _) = location(source)?;
        self.conn.execute(
            "UPDATE media SET resume_us = ?2 WHERE location = ?1",
            params![loc, position.map(MediaTime::as_micros)],
        )?;
        Ok(())
    }

    pub fn resume(&self, source: &MediaSource) -> Result<Option<MediaTime>> {
        Ok(self.get(source)?.and_then(|e| e.resume))
    }

    pub fn set_duration(&self, source: &MediaSource, duration: MediaTime) -> Result<()> {
        let (loc, _) = location(source)?;
        self.conn.execute(
            "UPDATE media SET duration_us = ?2 WHERE location = ?1",
            params![loc, duration.as_micros()],
        )?;
        Ok(())
    }

    /// Removes one item from the history (it stays in the library if it is
    /// in a library folder).
    pub fn forget(&self, source: &MediaSource) -> Result<()> {
        let (loc, _) = location(source)?;
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM media WHERE location = ?1 AND folder_id IS NULL",
            [&loc],
        )?;
        tx.execute("UPDATE media SET last_played = NULL, play_count = 0, resume_us = NULL WHERE location = ?1", [&loc])?;
        tx.commit()?;
        Ok(())
    }

    /// Erases all history and resume positions.
    pub fn clear_history(&self) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM media WHERE folder_id IS NULL", [])?;
        tx.execute(
            "UPDATE media SET last_played = NULL, play_count = 0, resume_us = NULL",
            [],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Number of items in library folders.
    pub fn count(&self) -> Result<u64> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM media WHERE folder_id IS NOT NULL",
            [],
            |r| r.get(0),
        )?;
        Ok(n as u64)
    }
}

/// A file found by a folder scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFact {
    pub path: PathBuf,
    pub size: Option<u64>,
    /// Modification time, unix seconds.
    pub mtime: Option<i64>,
}

impl FileFact {
    pub fn new(path: PathBuf) -> Self {
        let meta = std::fs::metadata(&path).ok();
        let size = meta.as_ref().map(|m| m.len());
        let mtime = meta
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64);
        Self { path, size, mtime }
    }
}

/// Lists the playable files under `dir` recursively (file-system I/O only;
/// safe to call from any thread).
pub fn list_folder(dir: &Path) -> Result<Vec<FileFact>> {
    Ok(scan_folder(dir, true, MAX_FILES_PER_FOLDER)?
        .into_iter()
        .map(FileFact::new)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(p: &str) -> MediaSource {
        MediaSource::File(PathBuf::from(p))
    }

    fn fact(p: &str) -> FileFact {
        FileFact {
            path: PathBuf::from(p),
            size: None,
            mtime: None,
        }
    }

    #[test]
    fn history_and_resume() {
        let lib = Library::open_in_memory().unwrap();
        let a = file("/m/a.mkv");
        let u = MediaSource::Url("https://example.com/live.m3u8".into());
        lib.record_play(&a, "a.mkv", Some(MediaTime::from_millis(60_000)))
            .unwrap();
        lib.record_play(&u, "", None).unwrap();
        lib.set_resume(&a, Some(MediaTime::from_millis(15_000)))
            .unwrap();
        let recent = lib.recent(10).unwrap();
        assert_eq!(recent.len(), 2);
        let ea = recent.iter().find(|e| e.source == a).unwrap();
        assert_eq!(ea.resume, Some(MediaTime::from_millis(15_000)));
        assert_eq!(ea.progress(), Some(0.25));
        assert_eq!(ea.kind, Kind::Video);
        let eu = recent.iter().find(|e| e.source == u).unwrap();
        assert_eq!((eu.kind, eu.title.as_str()), (Kind::Other, "live.m3u8"));
        lib.record_play(&a, "a.mkv", None).unwrap();
        let ea = lib.get(&a).unwrap().unwrap();
        assert_eq!(
            (ea.play_count, ea.duration),
            (2, Some(MediaTime::from_millis(60_000)))
        );
        lib.forget(&u).unwrap();
        assert_eq!(lib.recent(10).unwrap().len(), 1);
        lib.clear_history().unwrap();
        assert!(lib.recent(10).unwrap().is_empty());
        assert!(lib.get(&a).unwrap().is_none());
    }

    #[test]
    fn folders_index_and_rescan() {
        let lib = Library::open_in_memory().unwrap();
        let f = lib.add_folder(Path::new("/lib")).unwrap();
        assert_eq!(
            lib.add_folder(Path::new("/lib")).unwrap(),
            f,
            "adding twice is idempotent"
        );
        let files = vec![
            fact("/lib/Show S01E02.mkv"),
            fact("/lib/Show S01E10.mkv"),
            fact("/lib/song.flac"),
        ];
        let r = lib.index_files(f, &files).unwrap();
        assert_eq!((r.added, r.removed, r.total), (3, 0, 3));
        assert_eq!(lib.count().unwrap(), 3);

        let audio = lib
            .query(&Query {
                kind: Some(Kind::Audio),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(audio.len(), 1);
        assert_eq!(audio[0].title, "song.flac");
        let found = lib
            .query(&Query {
                search: "s01e1".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(found.len(), 1);
        // LIKE wildcards in the search are literal.
        assert!(
            lib.query(&Query {
                search: "%".into(),
                ..Default::default()
            })
            .unwrap()
            .is_empty()
        );

        // Played items survive their file vanishing from the folder, unplayed ones do not.
        lib.record_play(&MediaSource::File(files[0].path.clone()), "", None)
            .unwrap();
        let r = lib.index_files(f, &files[2..]).unwrap();
        assert_eq!((r.added, r.removed), (0, 2));
        assert_eq!(lib.count().unwrap(), 1);
        assert_eq!(
            lib.recent(5).unwrap()[0].title,
            "Show S01E02.mkv",
            "empty title keeps the old one"
        );

        lib.remove_folder(f).unwrap();
        assert!(lib.folders().unwrap().is_empty());
        assert_eq!(lib.count().unwrap(), 0);
        assert_eq!(
            lib.recent(5).unwrap().len(),
            1,
            "history outlives the folder"
        );
    }

    #[test]
    fn scans_a_real_folder_and_reopens() {
        let dir = std::env::temp_dir().join(format!("aether-lib-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("one.mp4"), b"x").unwrap();
        std::fs::write(dir.join("sub/two.mp3"), b"yy").unwrap();
        std::fs::write(dir.join("notes.txt"), b"z").unwrap();
        let db = dir.join("library.sqlite3");
        {
            let lib = Library::open(&db).unwrap();
            let f = lib.add_folder(&dir).unwrap();
            let r = lib.scan(f).unwrap();
            assert_eq!(r.added, 2);
            let all = lib.query(&Query::default()).unwrap();
            assert_eq!(
                all.iter().map(|e| e.size).collect::<Vec<_>>(),
                vec![Some(1), Some(2)]
            );
        }
        let lib = Library::open(&db).unwrap();
        assert_eq!(lib.count().unwrap(), 2);
        assert!(lib.folders().unwrap()[0].scanned.is_some());
        drop(lib);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
