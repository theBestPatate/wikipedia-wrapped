//! Safe copy + schema validation.
//!
//! The live browser DB may be open and in WAL mode. Copying only the main
//! file then silently loses every visit since the last checkpoint, so we
//! copy `db` first and `db-wal` right after (if it still exists , it may
//! have been checkpointed away between the two, which is a *better*
//! outcome). `-shm` is skipped.
//!
//! If the copy still does not open cleanly, we retry once and that's it.

use std::fs;
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

#[derive(Debug)]
pub enum CopyError {
    Copy { file: PathBuf, why: std::io::Error },
    Open { path: PathBuf, why: rusqlite::Error },
    BadSchema(String),
    Probe(rusqlite::Error),
}

impl std::fmt::Display for CopyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CopyError::Copy { file, why } => write!(f, "copy {} failed: {why}", file.display()),
            CopyError::Open { path, why } => write!(f, "open {} failed: {why}", path.display()),
            CopyError::BadSchema(s) => write!(f, "unexpected schema: {s}"),
            CopyError::Probe(e) => write!(f, "probe query failed: {e}"),
        }
    }
}

/// A connection to a scratch copy of a browser DB, plus the scratch dir to
/// clean up (drop it to remove the copy).
pub struct Snapshot {
    pub conn: Connection,
    pub scratch: Option<PathBuf>,
}

impl Snapshot {
    /// Run the family-appropriate schema check, then the wikipedia probe.
    pub fn validate_and_probe(&self, family: Family) -> Result<i64, CopyError> {
        check_schema(&self.conn, family)?;
        probe_wikipedia(&self.conn, family).map_err(CopyError::Probe)
    }
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        if let Some(dir) = self.scratch.take() {
            let _ = fs::remove_dir_all(&dir);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Firefox,
    Chromium,
}

impl Family {
    pub fn from_browser(name: &str) -> Option<Family> {
        match name {
            "firefox" => Some(Family::Firefox),
            "chrome" | "chromium" | "edge" | "brave" | "vivaldi" | "opera" => {
                Some(Family::Chromium)
            }
            _ => None,
        }
    }
}

/// Copy `src` (plus its `-wal`/`-journal` if present) into a fresh scratch
/// dir, open the copy, and return it. The tempdir is owned by the Snapshot
/// and removed on drop.
pub fn snapshot(src: &Path) -> Result<Snapshot, CopyError> {
    // One retry: a transient sharing violation on Windows is the common
    // failure and clears up in milliseconds.
    match snapshot_once(src) {
        Ok(s) => Ok(s),
        Err(CopyError::Copy { .. }) | Err(CopyError::Open { .. }) => {
            sleep(Duration::from_millis(250));
            snapshot_once(src)
        }
        Err(e) => Err(e),
    }
}

fn snapshot_once(src: &Path) -> Result<Snapshot, CopyError> {
    let dir = std::env::temp_dir().join(format!(
        "wikipedia-wrapped-{}-{}",
        std::process::id(),
        unix_nanos()
    ));
    fs::create_dir_all(&dir).map_err(|e| CopyError::Copy {
        file: dir.clone(),
        why: e,
    })?;

    let name = src.file_name().unwrap_or_default();
    let dst = dir.join(name);

    // DB first.
    fs::copy(src, &dst).map_err(|e| CopyError::Copy {
        file: src.into(),
        why: e,
    })?;

    // Then the WAL and rollback journal, if they exist. Re-reading the dir
    // here is deliberate: the browser may have checkpointed-and-deleted the
    // WAL between the two copies, which leaves the copied DB complete.
    for suffix in ["-wal", "-journal"] {
        let mut side = src.as_os_str().to_owned();
        side.push(suffix);
        let side = PathBuf::from(side);
        if side.exists() {
            let mut side_dst = dst.as_os_str().to_owned();
            side_dst.push(suffix);
            let side_dst = PathBuf::from(side_dst);
            fs::copy(&side, &side_dst).map_err(|e| CopyError::Copy {
                file: side.clone(),
                why: e,
            })?;
        }
    }

    let conn = Connection::open_with_flags(
        &dst,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| CopyError::Open {
        path: dst.clone(),
        why: e,
    })?;

    Ok(Snapshot {
        conn,
        scratch: Some(dir),
    })
}

fn unix_nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn check_schema(conn: &Connection, family: Family) -> Result<(), CopyError> {
    let required: &[(&str, &str)] = match family {
        Family::Firefox => &[
            ("moz_places", "visit_count"),
            ("moz_historyvisits", "place_id"),
            ("moz_historyvisits", "visit_date"),
        ],
        Family::Chromium => &[
            ("urls", "last_visit_time"),
            ("visits", "url"),
            ("visits", "visit_time"),
        ],
    };
    for (table, column) in required {
        let present: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info(?1) WHERE name = ?2",
                rusqlite::params![table, column],
                |r| r.get(0),
            )
            .map_err(|e| CopyError::BadSchema(format!("{table}.{column}: {e}")))?;
        if present == 0 {
            return Err(CopyError::BadSchema(format!("missing {table}.{column}")));
        }
    }
    Ok(())
}

/// Count wikipedia article visits. Reads `url` in the WHERE clause only and
/// returns a single number
fn probe_wikipedia(conn: &Connection, family: Family) -> Result<i64, rusqlite::Error> {
    let sql = match family {
        // Firefox stores visit_date as microseconds since the Unix epoch.
        Family::Firefox => {
            "SELECT COUNT(*) FROM moz_historyvisits hv \
             JOIN moz_places p ON p.id = hv.place_id \
             WHERE p.url LIKE '%wikipedia.org/wiki/%'                AND p.url NOT LIKE '%wikipedia.org/wiki/Special:%'                AND p.url NOT LIKE '%wikipedia.org/wiki/Main_Page%'                AND p.hidden = 0"
        }
        // Chromium stores visit_time as microseconds since 1601-01-01 UTC,
        // a different epoch from Firefox. We do not convert here, but any
        // date arithmetic must subtract the 11644473600-second offset:
        //     (visit_time / 1000000) - 11644473600
        Family::Chromium => {
            "SELECT COUNT(*) FROM visits v \
             JOIN urls u ON u.id = v.url \
             WHERE u.url LIKE '%wikipedia.org/wiki/%'                AND u.url NOT LIKE '%wikipedia.org/wiki/Special:%'                AND u.url NOT LIKE '%wikipedia.org/wiki/Main_Page%'                AND u.hidden = 0"
        }
    };
    conn.query_row(sql, [], |r| r.get(0))
}
