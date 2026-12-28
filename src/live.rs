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
    fn refresh(&mut self, parent: i64, path: &Path, drive: &str, frn: i64) -> Result<()> {
        let file = match ntfs::open(path, 129) {
            Ok(f) => f,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied
                ) =>
            {
                return Ok(());
            }
            Err(e) => return Err(e.into()),
        };
        if ntfs::info(&file)? != frn {
            return Ok(());
        }
        let mut old = self
            .c
            .prepare_cached("SELECT id,name,kind,size,modified FROM items WHERE parent=?")?
            .query_map([parent], |r| {
                Ok((
                    r.get::<_, String>(1)?,
                    (
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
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
            if let Some(&(id, kind, size, modified)) = old.get(&e.name) {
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
                    if (size, modified) != (e.size, e.modified) {
                        self.c.execute(
                            "UPDATE items SET size=?,modified=?,allocated=CASE WHEN allocated=-1 THEN -1 ELSE ? END WHERE id=?",
                            params![e.size, e.modified,e.allocated, id],
                        )?;
                    }
                    return Ok(());
                }
            }
            new.push(e);
            Ok(())
        })?;
        for (name, (id, k, _, _)) in old {
            self.remove(id, &name, k == 1)?;
        }
        for e in new {
            let id = add(self.c, parent, &e)?;
            self.stats.entries += 1;
            if e.kind == 1 {
                self.walk(path.join(&e.name), id, drive)?;
            }
        }
        Ok(())
    }
}

pub fn sync(db: &Path) -> Result<usize> {
    let _guard = lock(db)?;
    let mut c = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    c.execute_batch("PRAGMA cache_size=-4096; PRAGMA mmap_size=0; PRAGMA temp_store=FILE;")?;
    tune(&c, db, 2)?;
    if c.prepare("SELECT allocated FROM items LIMIT 0").is_err() {
        c.execute_batch("ALTER TABLE items ADD COLUMN allocated INTEGER;")?;
    }
    let volumes = c
        .prepare("SELECT drive,journal,cursor FROM volumes")?
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    ensure!(
        !volumes.is_empty(),
        "No readable NTFS journal. Reindex manually."
    );
    let mut count = 0;
    for (drive, j, mut cursor) in volumes {
        let root = Path::new(&drive);
        let (current, first, end) = ntfs::journal(root)?;
        ensure!(
            current == j && cursor >= first && cursor <= end,
            "Journal gap on {drive} — rebuild index"
        );
        while cursor < end {
            let (next, parents) = ntfs::changed(root, j, cursor)?;
            ensure!(next > cursor, "Journal stalled on {drive}");
            let tx = c.transaction()?;
            let mut scan = Scan {
                c: &tx,
                db: db.parent().unwrap(),
                stats: Stats::default(),
                buf: vec![0; 8192],
                progress: &mut |_| true,
                batch: false,
                skip: lines(db, "exclude"),
            };
            for frn in parents {
                let dirs = tx
                    .prepare_cached("SELECT id,path FROM dirs WHERE drive=? AND frn=?")?
                    .query_map(params![drive, frn], |r| {
                        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                for (id, path) in dirs {
                    scan.refresh(id, Path::new(&path), &drive, frn)?;
                    count += 1;
                }
            }
            if scan.stats.entries != 0 || scan.stats.skipped != 0 {
                tx.execute(
                    "UPDATE stats SET entries=entries+?,skipped=skipped+?",
                    params![scan.stats.entries, scan.stats.skipped],
                )?;
            }
            // Avoid a perpetual feedback loop caused by the database journal itself.
            if count > 0 || end - cursor > 1048576 || next < end {
                tx.execute(
                    "UPDATE volumes SET cursor=? WHERE drive=?",
                    params![next, drive],
                )?;
            }
            storage::flush(&tx)?;
            tx.commit()?;
            cursor = next;
        }
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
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
