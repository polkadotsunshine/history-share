//! Firefox profile discovery + `places.sqlite` reader. We copy the DB
//! (and `-wal`/`-shm` sidecars) before opening read-only to avoid
//! contending with a live Firefox.

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

pub(super) fn locate_db(override_path: Option<&Path>) -> Option<PathBuf> {
    locate_db_in(override_path, &profile_roots())
}

fn locate_db_in(override_path: Option<&Path>, roots: &[PathBuf]) -> Option<PathBuf> {
    if let Some(p) = override_path {
        if p.is_file() {
            return Some(p.to_path_buf());
        }
        if p.is_dir() {
            let db = p.join("places.sqlite");
            if db.exists() {
                return Some(db);
            }
        }
        return None;
    }
    for root in roots {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        // Preference: `.default-release` > `.default-esr` > `.default`.
        let mut esr_fallback: Option<PathBuf> = None;
        let mut default_fallback: Option<PathBuf> = None;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let db = entry.path().join("places.sqlite");
            if name.ends_with(".default-release") && db.exists() {
                return Some(db);
            }
            if name.ends_with(".default-esr") && db.exists() && esr_fallback.is_none() {
                esr_fallback = Some(db);
            } else if name.ends_with(".default") && db.exists() && default_fallback.is_none() {
                default_fallback = Some(db);
            }
        }
        if let Some(p) = esr_fallback.or(default_fallback) {
            return Some(p);
        }
    }
    None
}

pub(super) fn copy_db(src: &Path, dst: &Path) -> io::Result<()> {
    fs::copy(src, dst)?;
    // include WAL/SHM so we see uncommitted recent visits
    for ext in ["sqlite-wal", "sqlite-shm"] {
        let s = src.with_extension(ext);
        if s.exists() {
            let _ = fs::copy(&s, dst.with_extension(ext));
        }
    }
    Ok(())
}

pub(super) fn read_urls(db: &Path, since_micros: i64) -> rusqlite::Result<Vec<String>> {
    let conn = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let mut stmt = conn.prepare(
        "SELECT url FROM moz_places WHERE last_visit_date > ?1 ORDER BY last_visit_date ASC",
    )?;
    let rows = stmt.query_map([since_micros], |row| row.get::<_, String>(0))?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

/// Roots that were searched but didn't yield a profile. Used to enrich
/// the "could not locate Firefox" error message. The bare error
/// "places.sqlite not found" is hard to act on without knowing *where*
/// we looked.
pub(super) fn searched_roots() -> Vec<PathBuf> {
    profile_roots().into_iter().filter(|p| p.exists()).collect()
}

/// Candidate roots tried in order. Cross-platform list; irrelevant
/// entries just don't exist.
fn profile_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(home) = env::var("HOME") {
        let home = PathBuf::from(home);
        roots.push(home.join("Library/Application Support/Firefox/Profiles"));
        roots.push(home.join(".mozilla/firefox"));
        roots.push(home.join(".config/mozilla/firefox"));
    }
    if let Ok(appdata) = env::var("APPDATA") {
        roots.push(PathBuf::from(appdata).join("Mozilla/Firefox/Profiles"));
    }
    roots
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_urls_filters_by_date() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("places.sqlite");
        let conn = Connection::open(&db).unwrap();
        conn.execute(
            "CREATE TABLE moz_places (url TEXT, last_visit_date INTEGER)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO moz_places VALUES ('https://tantegel.example/', 1000), \
             ('https://charlock.example/', 5000)",
            [],
        )
        .unwrap();
        drop(conn);

        let urls = read_urls(&db, 2000).unwrap();
        assert_eq!(urls, vec!["https://charlock.example/".to_string()]);
    }

    #[test]
    fn copy_db_copies_sidecars_when_present() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("places.sqlite");
        let wal = dir.path().join("places.sqlite-wal");
        fs::write(&src, b"tantegel").unwrap();
        fs::write(&wal, b"charlock").unwrap();

        let dst_dir = tempfile::tempdir().unwrap();
        let dst = dst_dir.path().join("places.sqlite");
        copy_db(&src, &dst).unwrap();

        assert_eq!(fs::read(&dst).unwrap(), b"tantegel");
        assert_eq!(
            fs::read(dst_dir.path().join("places.sqlite-wal")).unwrap(),
            b"charlock"
        );
    }

    #[test]
    fn override_path_uses_file_directly() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("places.sqlite");
        fs::write(&db, b"x").unwrap();
        let found = locate_db(Some(&db)).unwrap();
        assert_eq!(found, db);
    }

    #[test]
    fn override_path_uses_dir() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("places.sqlite");
        fs::write(&db, b"x").unwrap();
        let found = locate_db(Some(dir.path())).unwrap();
        assert_eq!(found, db);
    }

    #[test]
    fn override_path_missing_returns_none() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("nope");
        assert!(locate_db(Some(&missing)).is_none());
    }

    fn make_profile(parent: &Path, suffix: &str) -> PathBuf {
        let dir = parent.join(format!("aaaaaaaa.{suffix}"));
        fs::create_dir_all(&dir).unwrap();
        let db = dir.join("places.sqlite");
        fs::write(&db, b"erdrick").unwrap();
        db
    }

    #[test]
    fn override_path_at_esr_profile_dir() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path();
        let _esr_db = make_profile(parent, "default-esr");
        let profile_dir = parent.join("aaaaaaaa.default-esr");
        let found = locate_db(Some(&profile_dir)).unwrap();
        assert_eq!(found, profile_dir.join("places.sqlite"));
    }

    #[test]
    fn locate_db_in_prefers_default_release_over_esr() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let _esr = make_profile(&root, "default-esr");
        let release_db = root.join("zzzzzzzz.default-release");
        fs::create_dir_all(&release_db).unwrap();
        let release_places = release_db.join("places.sqlite");
        fs::write(&release_places, b"x").unwrap();

        let found = locate_db_in(None, &[root]).unwrap();
        assert_eq!(found, release_places);
    }

    #[test]
    fn locate_db_in_falls_back_to_esr_when_no_release() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let esr_db = make_profile(&root, "default-esr");
        let found = locate_db_in(None, &[root]).unwrap();
        assert_eq!(found, esr_db);
    }

    #[test]
    fn locate_db_in_returns_none_when_no_roots_exist() {
        let bogus = PathBuf::from("/this/path/should/not/exist/firefox");
        assert!(locate_db_in(None, &[bogus]).is_none());
    }
}
