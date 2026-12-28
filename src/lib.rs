use anyhow::{Result, ensure};
use rusqlite::{Connection, OpenFlags};
use std::{
    env, fs,
    path::{Path, PathBuf},
};
use walkdir::WalkDir;

pub fn database() -> Result<PathBuf> {
    let dir = PathBuf::from(
        env::var_os("LOCALAPPDATA").ok_or_else(|| anyhow::anyhow!("Missing LOCALAPPDATA"))?,
    )
    .join("BetterSearch");
    fs::create_dir_all(&dir)?;
    Ok(dir.join("files.sqlite"))
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Stats {
    pub entries: i64,
    pub skipped: i64,
}

pub fn build(
    db: &Path,
    roots: &[PathBuf],
    mut progress: impl FnMut(Stats) -> bool,
) -> Result<Stats> {
    ensure!(
        !roots.is_empty() && roots.iter().all(|p| p.is_absolute() && p.is_dir()),
        "Choose accessible absolute folder paths"
    );
    let dir = db.parent().unwrap();
    let _lock = fs::File::create(dir.join("build.lock"))?;
    _lock
        .try_lock()
        .map_err(|_| anyhow::anyhow!("Index build already running"))?;
    let tmp = tempfile::NamedTempFile::new_in(dir)?.into_temp_path();
    let mut c = Connection::open(&tmp)?;
    c.execute_batch(
        "PRAGMA cache_size=-4096; PRAGMA mmap_size=0; PRAGMA temp_store=FILE;
        PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF;
        CREATE VIRTUAL TABLE files USING fts5(name, path UNINDEXED, tokenize='trigram');
        CREATE TABLE stats(entries INTEGER, skipped INTEGER, scope TEXT);",
    )?;
    let mut stats = Stats::default();
    let mut tx = c.transaction()?;
    for root in roots {
        let mut walk = WalkDir::new(root).follow_links(false).into_iter();
        while let Some(item) = walk.next() {
            let Ok(e) = item else {
                stats.skipped += 1;
                continue;
            };
            if e.depth() == 0 {
                continue;
            }
            if e.path() == dir {
                walk.skip_current_dir();
                continue;
            }
            if e.file_type().is_dir() {
                use std::os::windows::fs::MetadataExt;
                if e.metadata().is_ok_and(|m| m.file_attributes() & 0x400 != 0) {
                    walk.skip_current_dir();
                    stats.skipped += 1;
                }
            }
            let (Some(name), Some(path)) = (e.file_name().to_str(), e.path().to_str()) else {
                stats.skipped += 1;
                continue;
            };
            tx.prepare_cached("INSERT INTO files VALUES(?1,?2)")?
                .execute([name, path])?;
            stats.entries += 1;
            if stats.entries % 2048 == 0 {
                ensure!(progress(stats), "Cancelled");
                tx.commit()?;
                tx = c.transaction()?;
            }
        }
    }
    ensure!(progress(stats), "Cancelled");
    tx.execute(
        "INSERT INTO stats VALUES(?1,?2,?3)",
        rusqlite::params![
            stats.entries,
            stats.skipped,
            roots
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ],
    )?;
    tx.commit()?;
    c.close().map_err(|(_, e)| e)?;
    fs::File::options().write(true).open(&tmp)?.sync_all()?;
    tmp.persist(db)?;
    Ok(stats)
}

fn reader(db: &Path) -> Result<Connection> {
    let c = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    c.execute_batch("PRAGMA cache_size=-2048; PRAGMA mmap_size=0; PRAGMA temp_store=FILE;")?;
    Ok(c)
}
pub fn stats(db: &Path) -> Result<Stats> {
    Ok(reader(db)?.query_row("SELECT * FROM stats", [], |r| {
        Ok(Stats {
            entries: r.get(0)?,
            skipped: r.get(1)?,
        })
    })?)
}
pub fn scope(db: &Path) -> Result<String> {
    Ok(reader(db)?.query_row("SELECT scope FROM stats", [], |r| r.get(0))?)
}
pub const PAGE: usize = 200;
pub fn search(db: &Path, q: &str, offset: usize) -> Result<Vec<String>> {
    let c = reader(db)?;
    let (sql, key) = if q.chars().count() >= 3 {
        (
            "SELECT path FROM files WHERE files MATCH ?1 LIMIT ?2 OFFSET ?3",
            format!("\"{}\"", q.replace('"', "\"\"")),
        )
    } else {
        (
            "SELECT path FROM files WHERE instr(lower(name),lower(?1))>0 LIMIT ?2 OFFSET ?3",
            q.to_string(),
        )
    };
    let mut stmt = c.prepare(sql)?;
    Ok(stmt
        .query_map(
            rusqlite::params![key, (PAGE + 1) as i64, offset as i64],
            |r| r.get(0),
        )?
        .collect::<rusqlite::Result<_>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disk_search_and_replacement() -> Result<()> {
        let d = tempfile::tempdir()?;
        let root = d.path().join("data");
        fs::create_dir(&root)?;
        let db = d.path().join("test.sqlite");
        let build_once = || build(&db, std::slice::from_ref(&root), |_| true);
        for i in 0..205 {
            fs::write(root.join(format!("Budget_100%Été-{i}.txt")), "")?;
        }
        build_once()?;
        assert_eq!(stats(&db)?.entries, 205);
        assert_eq!(scope(&db)?, root.display().to_string());
        for q in ["DGE", "100%", "_", "%", "ÉTÉ", ".txt"] {
            assert_eq!(search(&db, q, 200)?.len(), 5);
        }
        assert!(search(&db, "\" OR *", 0)?.is_empty());
        fs::remove_file(root.join("Budget_100%Été-0.txt"))?;
        assert!(build(&db, std::slice::from_ref(&root), |_| false).is_err());
        assert_eq!(stats(&db)?.entries, 205);
        assert_eq!(scope(&db)?, root.display().to_string());
        build_once()?;
        assert_eq!(stats(&db)?.entries, 204);
        Ok(())
    }
}
