use super::*;
use rusqlite::OptionalExtension;
use std::collections::HashMap;

// SQLite maintains indexes and fires UPDATE OF triggers based on the SET list.
// An allocation-only edit must not rewrite either sort index.
fn update_metadata(
    c: &Connection,
    id: i64,
    old: (i64, i64, Option<i64>),
    new: (i64, i64, i64),
) -> Result<()> {
    let sql = match (old.0 != new.0, old.1 != new.1, old.2 != Some(new.2)) {
        (false, false, false) => return Ok(()),
        (false, true, false) => "UPDATE items SET modified=?2 WHERE id=?4",
        (false, false, true) => "UPDATE items SET allocated=?3 WHERE id=?4",
        (false, true, true) => "UPDATE items SET modified=?2,allocated=?3 WHERE id=?4",
        (true, false, _) => "UPDATE items SET size=?1,allocated=?3 WHERE id=?4",
        (true, true, _) => "UPDATE items SET size=?1,modified=?2,allocated=?3 WHERE id=?4",
    };
    c.prepare_cached(sql)?
        .execute(params![new.0, new.1, new.2, id])?;
    Ok(())
}

// Keep only a bounded set of recurring folders. Age out one-off paths under churn.
#[derive(Default)]
struct HotFolders(HashMap<String, u64>);
impl HotFolders {
    fn record(&mut self, path: &str) {
        if let Some(n) = self.0.get_mut(path) {
            *n += 1;
            return;
        }
        if self.0.len() == 128 {
            self.0.retain(|_, n| {
                *n -= 1;
                *n > 0
            });
            return;
        }
        if path.len() <= 1024 {
            self.0.insert(path.to_owned(), 1);
        }
    }
    fn summary(&self) -> String {
        let mut rows: Vec<_> = self.0.iter().collect();
        rows.sort_unstable_by_key(|(path, n)| (std::cmp::Reverse(**n), *path));
        rows.iter()
            .take(5)
            .map(|(path, n)| format!("{n} × {path}"))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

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
                    update_metadata(
                        self.c,
                        id,
                        (size, modified, allocated),
                        (e.size, e.modified, disk),
                    )?;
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
    hot: HotFolders,
    pub commits: u64,
    pub changed: usize,
    retry_after: HashMap<String, i64>,
}

pub fn sync(db: &Path) -> Result<usize> {
    LiveIndex::default().sync(db)
}

impl LiveIndex {
    pub fn busy_folders(&self) -> String {
        self.hot.summary()
    }

    // Probe only journal headers while the write budget delays a scan. Act well
    // before wraparound and include progress that is still only in memory.
    pub fn journal_pressure(&self) -> bool {
        self.positions.iter().any(
            |(drive, &(id, base, _))| match ntfs::journal(Path::new(drive)) {
                Ok((current, first, end)) => {
                    current != id
                        || base < first
                        || base > end
                        || end - base >= ((end - first) / 4).max(1 << 20)
                }
                Err(_) => true,
            },
        )
    }

    pub fn sync(&mut self, db: &Path) -> Result<usize> {
        self.changed = 0;
        let _guard = lock(db)?;
        let file = ntfs::info(&fs::File::open(db)?)?;
        if self.file.replace(file) != Some(file) {
            self.positions.clear();
            self.hot = HotFolders::default();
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
        self.positions.insert(drive.clone(), (j, persisted, cursor));
        while cursor < end || !retry.is_empty() || persisted < first {
            self.buffer.resize(256 * 1024, 0);
            let mut parents = retry.clone();
            // Reuse one block across bursts. Stop at a block boundary to keep the cursor atomic.
            for _ in 0..64 {
                if cursor >= end || parents.len() >= 2048 {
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
            let mut recent = Vec::new();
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
                    if tx.total_changes() != before {
                        changed += 1;
                        if recent.len() < 128 && path.len() <= 1024 {
                            recent.push(path);
                        }
                    }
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
            let checkpoint = persisted < first
                || tx.total_changes() != before_batch
                || cursor - persisted >= ((end - first) / 4).max(1 << 20);
            if checkpoint && persisted != cursor {
                tx.execute(
                    "UPDATE volumes SET cursor=? WHERE drive=?",
                    params![cursor, drive],
                )?;
            }
            tx.commit()?;
            for path in recent {
                self.hot.record(&path);
            }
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
    fn touches_only_affected_indexes() -> Result<()> {
        let c = Connection::open_in_memory()?;
        c.execute_batch(
            "CREATE TABLE items(id INTEGER PRIMARY KEY,size,modified,allocated);
        INSERT INTO items VALUES(1,1,2,3);
        CREATE TABLE audit(k);
        CREATE TRIGGER m AFTER UPDATE OF modified ON items BEGIN INSERT INTO audit VALUES('m'); END;
        CREATE TRIGGER s AFTER UPDATE OF size ON items BEGIN INSERT INTO audit VALUES('s'); END;",
        )?;
        for mask in 0..8 {
            c.execute_batch("UPDATE items SET size=1,modified=2,allocated=3;DELETE FROM audit;")?;
            let new = (1 + (mask & 1), 2 + (mask & 2), 3 + (mask & 4));
            let before = c.total_changes();
            update_metadata(&c, 1, (1, 2, Some(3)), new)?;
            assert_eq!(
                c.query_row("SELECT size,modified,allocated FROM items", [], |r| Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?
                )))?,
                new
            );
            assert_eq!(
                c.total_changes() - before,
                u64::from(mask != 0) + (mask & 3).count_ones() as u64
            );
        }
        Ok(())
    }

    #[test]
    fn bounded_hot_folders() {
        let mut hot = HotFolders::default();
        for n in 0..1000 {
            hot.record("frequent");
            hot.record(&n.to_string());
        }
        assert!(hot.0.len() <= 128);
        assert!(hot.summary().lines().next().unwrap().ends_with("frequent"));
    }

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
