mod inspect;
pub mod storage;
pub use inspect::{Content, duplicates, preview};
mod live;
mod mft;
pub use mft::build_mft;
mod settings;
pub use settings::{cache, compress, lines, save_lines, toggle};
use settings::{excluded, tune};
mod ntfs;
use anyhow::{Result, ensure};
pub use live::{LiveIndex, sync};
use rusqlite::{Connection, OpenFlags, params};
use std::{
    env, fs,
    path::{Path, PathBuf},
};
pub fn database() -> Result<PathBuf> {
    let dir = PathBuf::from(
        env::var_os("LOCALAPPDATA").ok_or_else(|| anyhow::anyhow!("Missing LOCALAPPDATA"))?,
    )
    .join("BetterSearch");
    fs::create_dir_all(&dir)?;
    Ok(dir.join("index-v2.sqlite"))
}
#[derive(Default, Clone, Copy, Debug)]
pub struct Stats {
    pub entries: i64,
    pub skipped: i64,
}
fn lock(db: &Path) -> Result<fs::File> {
    let f = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(db.with_extension("lock"))?;
    f.try_lock().map_err(|_| anyhow::anyhow!("Index busy"))?;
    Ok(f)
}
fn add(c: &Connection, parent: i64, e: &ntfs::Entry) -> Result<i64> {
    c.prepare_cached(
        "INSERT INTO items(parent,name,kind,size,modified,allocated) VALUES(?,?,?,?,?,?)",
    )?
    .execute(params![
        parent,
        e.name,
        e.kind,
        e.size,
        e.modified,
        e.allocated
    ])?;
    let id = c.last_insert_rowid();
    c.prepare_cached("INSERT INTO names(rowid,name) VALUES(?,?)")?
        .execute(params![id, e.name])?;
    Ok(id)
}
fn prefix(path: &Path) -> String {
    format!("{}\\", path.to_string_lossy().trim_end_matches('\\'))
}
struct Scan<'a> {
    c: &'a Connection,
    db: &'a Path,
    stats: Stats,
    buf: Vec<u64>,
    progress: &'a mut dyn FnMut(Stats) -> bool,
    batch: bool,
    skip: Vec<String>,
}
impl Scan<'_> {
    fn walk(&mut self, root: PathBuf, id: i64, drive: &str) -> Result<()> {
        let mut queue = vec![(root, id)];
        while let Some((path, parent)) = queue.pop() {
            let file = match ntfs::open(&path, 129) {
                Ok(f) => f,
                Err(e) if parent < 0 => return Err(e.into()),
                Err(_) => {
                    self.stats.skipped += 1;
                    continue;
                }
            };
            let frn = ntfs::info(&file)?;
            let pre = prefix(&path);
            self.c
                .prepare_cached("INSERT INTO dirs(id,drive,frn,path) VALUES(?,?,?,?)")?
                .execute(params![parent, drive, frn, pre])?;
            let result = ntfs::entries(&file, &mut self.buf, |e| {
                if e.name.is_empty() {
                    self.stats.skipped += 1;
                    return Ok(());
                }
                if e.kind != 0
                    && (path.join(&e.name) == self.db || excluded(&path.join(&e.name), &self.skip))
                {
                    return Ok(());
                }
                let id = add(self.c, parent, &e)?;
                if e.kind == 1 {
                    queue.push((path.join(e.name), id))
                } else if e.kind == 2 {
                    self.stats.skipped += 1
                }
                self.stats.entries += 1;
                if self.stats.entries % 8192 == 0 {
                    ensure!((self.progress)(self.stats), "Cancelled");
                    if self.batch {
                        self.c.execute_batch("COMMIT; BEGIN;")?;
                    }
                }
                Ok(())
            });
            if let Err(err) = result {
                if err.is::<std::io::Error>() && parent >= 0 {
                    self.stats.skipped += 1;
                } else {
                    return Err(err);
                }
            }
        }
        Ok(())
    }
}
pub fn build(db: &Path, roots: &[PathBuf], progress: impl FnMut(Stats) -> bool) -> Result<Stats> {
    build_inner(db, roots, progress, false)
}
fn build_inner(
    db: &Path,
    roots: &[PathBuf],
    mut progress: impl FnMut(Stats) -> bool,
    elevated: bool,
) -> Result<Stats> {
    ensure!(
        !roots.is_empty() && roots.iter().all(|p| p.is_absolute() && p.is_dir()),
        "Choose accessible absolute folder paths"
    );
    let dir = db.parent().unwrap();
    let _guard = lock(db)?;
    let tmp = tempfile::NamedTempFile::new_in(dir)?.into_temp_path();
    let c = Connection::open(&tmp)?;
    c.execute_batch("PRAGMA cache_size=-8192; PRAGMA mmap_size=0; PRAGMA temp_store=FILE;
 PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF;
 CREATE TABLE items(id INTEGER PRIMARY KEY,parent INTEGER,name TEXT,kind INTEGER,size INTEGER,modified INTEGER,allocated INTEGER);
 
 CREATE TABLE dirs(id INTEGER PRIMARY KEY,drive TEXT,frn INTEGER,path TEXT);
 CREATE INDEX refs ON dirs(drive,frn);
 CREATE VIRTUAL TABLE names USING fts5(name,content='items',content_rowid='id',tokenize='trigram',columnsize=0);
 CREATE TABLE build_exclusions(path TEXT);
 CREATE TABLE volumes(drive TEXT PRIMARY KEY,journal INTEGER,cursor INTEGER);
 CREATE TABLE stats(entries INTEGER,skipped INTEGER,scope TEXT);
 BEGIN;")?;
    tune(&c, db, 4)?;
    let mut scan = Scan {
        c: &c,
        db: dir,
        stats: Stats::default(),
        buf: vec![0; 8192],
        progress: &mut progress,
        batch: true,
        skip: lines(db, "exclude"),
    };
    for skip in &scan.skip {
        c.execute("INSERT INTO build_exclusions VALUES(?)", [skip])?;
    }
    for (i, root) in roots.iter().enumerate() {
        ensure!(!excluded(root, &scan.skip), "Root excluded");
        let drive = root
            .ancestors()
            .last()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        if let Ok((j, _, cursor)) = ntfs::journal(Path::new(&drive)) {
            c.execute(
                "INSERT OR IGNORE INTO volumes VALUES(?,?,?)",
                params![drive, j, cursor],
            )?;
        }
        if elevated {
            mft::load(&mut scan, root, -1 - i as i64, &drive)?;
        } else {
            scan.walk(root.clone(), -1 - i as i64, &drive)?;
        }
    }
    let stats = scan.stats;
    ensure!(progress(stats), "Cancelled");
    c.execute(
        "INSERT INTO stats VALUES(?,?,?)",
        params![
            stats.entries,
            stats.skipped,
            roots
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ],
    )?;
    c.execute_batch("COMMIT;")?;
    c.execute_batch("CREATE INDEX children ON items(parent);")?;
    sort_indexes(&c, || progress(stats))?;
    storage::init(&c)?;
    ensure!(progress(stats), "Cancelled");
    c.close().map_err(|(_, e)| e)?;
    fs::File::options().write(true).open(&tmp)?.sync_all()?;
    if lines(db, "compression").first().is_none_or(|v| v != "off")
        && let Err(e) = compress(&tmp, true)
    {
        eprintln!("NTFS compression unavailable: {e}");
    }
    tmp.persist(db)?;
    Ok(stats)
}
fn reader(db: &Path) -> Result<Connection> {
    let c = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    c.execute_batch("PRAGMA cache_size=-2048; PRAGMA mmap_size=0; PRAGMA temp_store=FILE;")?;
    tune(&c, db, 1)?;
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
mod query;
pub use query::{Hit, query, search};

// Use exactly the same expression in CREATE INDEX and WHERE so SQLite
// can seek common extensions, including single-letter ones such as C and H.
const SUFFIX: &str = "CASE
 WHEN substr(name,-2,1)='.' THEN lower(substr(name,-1))
 WHEN substr(name,-3,1)='.' THEN lower(substr(name,-2))
 WHEN substr(name,-4,1)='.' THEN lower(substr(name,-3))
 WHEN substr(name,-5,1)='.' THEN lower(substr(name,-4))
 WHEN substr(name,-6,1)='.' THEN lower(substr(name,-5))
 END";
fn sort_indexes(c: &Connection, mut keep_going: impl FnMut() -> bool) -> Result<()> {
    let suffix = format!("CREATE INDEX IF NOT EXISTS suffix ON items({SUFFIX}) WHERE kind=0");
    for ddl in [
        &suffix[..],
        "CREATE INDEX IF NOT EXISTS newest ON items(modified DESC,id)",
        "CREATE INDEX IF NOT EXISTS largest ON items(size DESC,id)",
        "CREATE INDEX IF NOT EXISTS alphabetical ON items(name COLLATE NOCASE,id)",
    ] {
        ensure!(keep_going(), "Cancelled");
        c.execute_batch(ddl)?;
    }
    Ok(())
}
pub fn optimize(db: &Path) -> Result<()> {
    let _guard = lock(db)?;
    let c = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    c.execute_batch("PRAGMA cache_size=-8192; PRAGMA mmap_size=0; PRAGMA temp_store=FILE;")?;
    sort_indexes(&c, || true)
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
