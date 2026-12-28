use super::*;
use rusqlite::OptionalExtension;
use std::collections::HashMap;

impl Scan<'_> {
    fn remove(&mut self, id: i64, name: &str, folder: bool) -> Result<()> {
        if folder {
            let children = self
                .c
                .prepare_cached("SELECT id,name,kind FROM items WHERE parent=?")?
                .query_map([id], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for (child, n, k) in children {
                self.remove(child, &n, k == 1)?;
            }
            self.c.execute("DELETE FROM dirs WHERE id=?", [id])?;
        }
        self.c
            .prepare_cached("INSERT INTO names(names,rowid,name) VALUES('delete',?,?)")?
            .execute(params![id, name])?;
        self.c
            .prepare_cached("DELETE FROM items WHERE id=?")?
            .execute([id])?;
        self.stats.entries -= 1;
        Ok(())
    }
    fn refresh(&mut self, parent: i64, path: &Path, drive: &str, frn: i64) -> Result<bool> {
        let file = match ntfs::open(path, 129) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => return Ok(false),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(true),
            Err(e) => return Err(e.into()),
        };
        if ntfs::info(&file)? != frn {
            return Ok(true);
        }
        let mut old = self
            .c
            .prepare_cached(
                "SELECT id,name,kind,size,modified,allocated FROM items WHERE parent=?",
            )?
            .query_map([parent], |r| {
                Ok((
                    r.get::<_, String>(1)?,
                    (
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, Option<i64>>(5)?,
                    ),
                ))
            })?
            .collect::<rusqlite::Result<HashMap<_, _>>>()?;
        let mut new = Vec::new();
        ntfs::entries(&file, &mut self.buf, |e| {
            if e.name.is_empty()
                || (e.kind != 0
                    && (path.join(&e.name) == self.db || excluded(&path.join(&e.name), &self.skip)))
            {
                return Ok(());
            }
            if let Some(&(id, kind, size, modified, allocated)) = old.get(&e.name) {
                let same = kind != 1
                    || self
                        .c
                        .query_row("SELECT frn FROM dirs WHERE id=?", [id], |r| {
                            r.get::<_, i64>(0)
                        })
                        .optional()?
                        .is_none_or(|f| f == e.frn);
                if kind == e.kind && same {
                    old.remove(&e.name);
                    let disk = if allocated == Some(-1) {
                        -1
                    } else {
                        e.allocated
                    };
                    if size != e.size || allocated != Some(disk) {
                        self.c
                            .prepare_cached(
                                "UPDATE items SET size=?,modified=?,allocated=? WHERE id=?",
                            )?
                            .execute(params![e.size, e.modified, disk, id])?;
                    } else if modified != e.modified {
                        // Timestamp edits do not invalidate subtree totals.
                        self.c
                            .prepare_cached("UPDATE items SET modified=? WHERE id=?")?
                            .execute(params![e.modified, id])?;
                    }
                    return Ok(());
                }
            }
            new.push(e);
            Ok(())
        })?;
        for (name, (id, k, ..)) in old {
            self.remove(id, &name, k == 1)?;
        }
        for e in new {
            let id = add(self.c, parent, &e)?;
            self.stats.entries += 1;
            if e.kind == 1 {
                self.walk(path.join(&e.name), id, drive)?;
            }
        }
        Ok(true)
    }
}

fn volumes(c: &Connection) -> Result<Vec<(String, i64, i64)>> {
    Ok(c.prepare("SELECT drive,journal,cursor FROM volumes")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?)
}

fn saved_exclusions(c: &Connection) -> Result<Option<Vec<String>>> {
    if !c.table_exists(None, "build_exclusions")? {
        return Ok(None);
    }
    Ok(Some(
        c.prepare("SELECT path FROM build_exclusions ORDER BY rowid")?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?,
    ))
}
impl LiveIndex {
    fn cursor(&self, drive: &str, j: i64, persisted: i64, end: i64) -> i64 {
        self.positions
            .get(drive)
            .filter(|&&(id, base, pos)| id == j && base == persisted && pos <= end)
            .map_or(persisted, |v| v.2)
    }

    // Called only on explicit Refresh. Never replace an index on a timer.
    pub fn rebuild_reason(&self, db: &Path, drives: &[PathBuf]) -> Result<Option<&'static str>> {
        if !db.exists() {
            return Ok(Some("No index yet."));
        }
        let _guard = lock(db)?;
        let same_file = self.file == Some(ntfs::info(&fs::File::open(db)?)?);
        let c = reader(db)?;
        let v = volumes(&c)?;
        let roots = c
            .prepare("SELECT path,drive FROM dirs WHERE id<0")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if roots.len() != drives.len()
            || drives
                .iter()
                .any(|d| !roots.iter().any(|r| d == Path::new(&r.0)))
        {
            return Ok(Some(
                "The indexed folders differ from the current fixed drives.",
            ));
        }
        if roots.iter().any(|root| !v.iter().any(|x| x.0 == root.1)) {
            return Ok(Some("Some drives lack journal coverage."));
        }
        let saved = saved_exclusions(&c)?.unwrap_or_default();
        if saved != lines(db, "exclude") {
            return Ok(Some("Folder exclusions have changed."));
        }
        for (drive, id, cursor) in v {
            let Ok((current, first, end)) = ntfs::journal(Path::new(&drive)) else {
                return Ok(Some("Windows could not read a drive journal."));
            };
            let cursor = if same_file {
                self.cursor(&drive, id, cursor, end)
            } else {
                cursor
            };
            if id != current || !(first..=end).contains(&cursor) {
                return Ok(Some(
                    "Windows no longer has all changes since the last update.",
                ));
            }
        }
        Ok(None)
    }
}

#[derive(Default)]
pub struct LiveIndex {
    // One scratch block across polls. Only cache no-op progress, never uncommitted changes.
    buffer: Vec<u8>,
    positions: HashMap<String, (i64, i64, i64)>,
    file: Option<i64>,
    pub commits: u64,
    pub changed: usize,
    retry_after: HashMap<String, i64>,
}

pub fn sync(db: &Path) -> Result<usize> {
    LiveIndex::default().sync(db)
}

impl LiveIndex {
    pub fn sync(&mut self, db: &Path) -> Result<usize> {
        self.changed = 0;
        let _guard = lock(db)?;
        let file = ntfs::info(&fs::File::open(db)?)?;
        if self.file.replace(file) != Some(file) {
            self.positions.clear();
            self.retry_after.clear();
        }
        let mut c = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        c.execute_batch("PRAGMA mmap_size=0; PRAGMA temp_store=FILE;")?;
        tune(&c, db, 2)?;
        let volumes = volumes(&c)?;
        ensure!(
            !volumes.is_empty(),
            "No readable NTFS journal. Reindex manually."
        );
        let mut errors = Vec::new();
        for volume in volumes {
            if let Err(e) = self.sync_volume(db, &mut c, volume) {
                errors.push(e.to_string());
            }
        }
        ensure!(errors.is_empty(), "{}", errors.join(" / "));
        Ok(self.changed)
    }

    fn sync_volume(
        &mut self,
        db: &Path,
        c: &mut Connection,
        (drive, j, mut persisted): (String, i64, i64),
    ) -> Result<()> {
        let root = Path::new(&drive);
        let (current, first, end) = ntfs::journal(root)?;
        let mut cursor = self.cursor(&drive, j, persisted, end);
        ensure!(
            current == j && (first..=end).contains(&cursor),
            "Journal gap on {drive} - select Refresh to rebuild"
        );
        // Retry a rotating subset of permission failures once per check. Pending
        // references survive restarts, without blocking updates to readable folders.
        let mut retry = std::collections::BTreeSet::new();
        if c.table_exists(None, "pending_dirs")? {
            let after = self.retry_after.get(&drive).copied().unwrap_or(i64::MIN);
            for entry in c
                .prepare(
                    "SELECT frn FROM pending_dirs WHERE drive=? AND frn>? ORDER BY frn LIMIT 64",
                )?
                .query_map(params![drive, after], |r| r.get::<_, i64>(0))?
            {
                retry.insert(entry?);
            }
            self.retry_after.insert(
                drive.clone(),
                if retry.len() == 64 {
                    *retry.last().unwrap()
                } else {
                    i64::MIN
                },
            );
        }
        while cursor < end || !retry.is_empty() {
            self.buffer.resize(256 * 1024, 0);
            let mut parents = retry.clone();
            // Bound each transaction to four journal blocks, coalescing repeated parents.
            for _ in 0..4 {
                if cursor >= end {
                    break;
                }
                let next = ntfs::changed(root, j, cursor, &mut self.buffer, &mut parents)?;
                ensure!(next > cursor, "Journal stalled on {drive}");
                cursor = next;
                if cursor >= end {
                    break;
                }
            }
            let tx = c.transaction()?;
            if !tx.column_exists(None, c"items", c"allocated")? {
                tx.execute_batch("ALTER TABLE items ADD COLUMN allocated INTEGER;")?;
            }
            let mut scan = Scan {
                c: &tx,
                db: db.parent().unwrap(),
                stats: Stats::default(),
                buf: vec![0; 8192],
                progress: &mut |_| true,
                batch: false,
                skip: saved_exclusions(&tx)?.unwrap_or_else(|| lines(db, "exclude")),
            };
            let mut changed = 0;
            let before_batch = tx.total_changes();
            for frn in parents {
                let dirs = tx
                    .prepare_cached("SELECT id,path FROM dirs WHERE drive=? AND frn=?")?
                    .query_map(params![drive, frn], |r| {
                        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                let mut accessible = true;
                for (id, path) in dirs {
                    let before = tx.total_changes();
                    accessible &= scan.refresh(id, Path::new(&path), &drive, frn)?;
                    changed += usize::from(tx.total_changes() != before);
                }
                if !accessible && !retry.contains(&frn) {
                    tx.execute_batch("CREATE TABLE IF NOT EXISTS pending_dirs(drive TEXT,frn INTEGER,PRIMARY KEY(drive,frn)) WITHOUT ROWID")?;
                    tx.execute(
                        "INSERT OR IGNORE INTO pending_dirs VALUES(?,?)",
                        params![drive, frn],
                    )?;
                } else if accessible && retry.contains(&frn) {
                    tx.execute(
                        "DELETE FROM pending_dirs WHERE drive=? AND frn=?",
                        params![drive, frn],
                    )?;
                }
            }
            retry.clear();
            if scan.stats.entries != 0 || scan.stats.skipped != 0 {
                tx.execute(
                    "UPDATE stats SET entries=entries+?,skipped=skipped+?",
                    params![scan.stats.entries, scan.stats.skipped],
                )?;
            }
            if changed > 0 {
                storage::flush(&tx)?;
            }
            // Persist progress atomically with real changes. During unrelated churn
            // checkpoint only after a quarter of the retained journal (minimum 1 MiB).
            let checkpoint = tx.total_changes() != before_batch
                || cursor - persisted >= ((end - first) / 4).max(1 << 20);
            if checkpoint {
                tx.execute(
                    "UPDATE volumes SET cursor=? WHERE drive=?",
                    params![cursor, drive],
                )?;
            }
            tx.commit()?;
            if checkpoint {
                persisted = cursor;
                self.commits += 1;
            }
            self.positions.insert(drive.clone(), (j, persisted, cursor));
            self.changed += changed;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coalesces_edits_and_skips_noop_writes() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("root");
        let db = tmp.path().join("live.sqlite");
        let drive = root.ancestors().last().unwrap().to_owned();
        fs::create_dir(&root)?;
        if ntfs::journal(&drive).is_err() {
            return Ok(());
        }
        let file = root.join("repeated.txt");
        fs::write(&file, "start")?;
        build(&db, std::slice::from_ref(&root), |_| true)?;
        let mut live = LiveIndex::default();
        assert!(
            live.rebuild_reason(&db, std::slice::from_ref(&drive))?
                .is_some()
        );
        assert_eq!(live.rebuild_reason(&db, std::slice::from_ref(&root))?, None);
        for i in 1..=50 {
            fs::write(&file, vec![0; i])?;
        }
        assert_eq!(live.sync(&db)?, 1);
        assert_eq!(live.commits, 1);
        assert_eq!(query(&db, "repeated", 0, None)?[0].bytes, 50);
        assert_eq!(storage::browse(&db, None, 0)?.total, 50);
        let before = fs::read(&db)?;
        let stamp = fs::metadata(&file)?.modified()?;
        fs::File::options()
            .write(true)
            .open(&file)?
            .set_modified(stamp)?;
        assert_eq!(live.sync(&db)?, 0);
        assert_eq!(live.sync(&db)?, 0);
        assert_eq!(live.commits, 1);
        assert_eq!(fs::read(&db)?, before);
        assert_eq!(live.buffer.len(), 256 * 1024);
        save_lines(&db, "exclude", &["unused".into()])?;
        assert!(LiveIndex::default().rebuild_reason(&db, &[root])?.is_some());
        Ok(())
    }

    #[test]
    fn gap_requires_confirmation_and_never_advances_cursor() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("root");
        fs::create_dir(&root)?;
        let db = tmp.path().join("test.sqlite");
        let drive = root.ancestors().last().unwrap().to_owned();
        if ntfs::journal(&drive).is_err() {
            return Ok(());
        }
        build(&db, std::slice::from_ref(&root), |_| true)?;
        Connection::open(&db)?.execute("UPDATE volumes SET cursor=-1", [])?;
        let before = fs::read(&db)?;
        assert!(LiveIndex::default().rebuild_reason(&db, &[root])?.is_some());
        assert!(sync(&db).is_err());
        assert_eq!(before, fs::read(&db)?);
        Ok(())
    }

    #[test]
    fn retries_pending_directory_and_honors_saved_exclusions() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("data");
        let sub = root.join("sub");
        fs::create_dir_all(&sub)?;
        let drive = root.ancestors().last().unwrap();
        if ntfs::journal(drive).is_err() {
            return Ok(());
        }
        let db = tmp.path().join("test.sqlite");
        build(&db, std::slice::from_ref(&root), |_| true)?;
        save_lines(&db, "exclude", &[sub.display().to_string()])?;
        fs::write(sub.join("delayed.txt"), "data")?;
        let c = Connection::open(&db)?;
        c.execute_batch("CREATE TABLE pending_dirs(drive TEXT,frn INTEGER,PRIMARY KEY(drive,frn)) WITHOUT ROWID;
            INSERT INTO pending_dirs SELECT drive,frn FROM dirs WHERE id>0;")?;
        c.execute("UPDATE volumes SET cursor=?", [ntfs::journal(drive)?.2])?;
        fs::write(root.join("other.txt"), "other")?;
        sync(&db)?;
        assert_eq!(search(&db, "delayed", 0)?.len(), 1);
        assert_eq!(search(&db, "other", 0)?.len(), 1);
        assert_eq!(
            c.query_row("SELECT count(*) FROM pending_dirs", [], |r| r
                .get::<_, i64>(0))?,
            0
        );
        Ok(())
    }

    #[test]
    fn live_changes() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("root");
        fs::create_dir(&root)?;
        if ntfs::journal(root.ancestors().last().unwrap()).is_err() {
            return Ok(());
        }
        let db = tmp.path().join("live.sqlite");
        build(&db, std::slice::from_ref(&root), |_| true)?;
        let dir = root.join("before");
        fs::create_dir(&dir)?;
        fs::write(dir.join("hello-world"), "a")?;
        sync(&db)?;
        assert_eq!(search(&db, "hello", 0)?.len(), 1);
        fs::rename(&dir, root.join("after"))?;
        sync(&db)?;
        assert!(search(&db, "hello", 0)?[0].contains("after"));
        fs::remove_file(root.join("after/hello-world"))?;
        sync(&db)?;
        assert!(search(&db, "hello", 0)?.is_empty());
        assert_eq!(stats(&db)?.entries, 1);
        Ok(())
    }
}
