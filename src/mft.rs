use super::*;
use std::{io, os::windows::io::AsRawHandle};
use windows_sys::Win32::System::{IO::DeviceIoControl, Ioctl::FSCTL_ENUM_USN_DATA};

fn records(mut b: &[u8], mut emit: impl FnMut(i64, i64, bool, String) -> Result<()>) -> Result<()> {
    while !b.is_empty() {
        ensure!(b.len() >= 60, "Incomplete MFT record");
        let n = u32::from_le_bytes(b[..4].try_into()?) as usize;
        ensure!(
            n >= 60 && n <= b.len() && b[4..6] == [2, 0],
            "Unsupported MFT record"
        );
        let frn = i64::from_le_bytes(b[8..16].try_into()?);
        let parent = i64::from_le_bytes(b[16..24].try_into()?);
        let dir = b[52] & 16 != 0;
        let len = u16::from_le_bytes(b[56..58].try_into()?) as usize;
        let start = u16::from_le_bytes(b[58..60].try_into()?) as usize;
        ensure!(
            start >= 60 && start + len <= n && len.is_multiple_of(2),
            "Invalid MFT name"
        );
        let units = b[start..start + len]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|v| u16::from_le_bytes([v[0], v[1]]))
            .collect::<Vec<_>>();
        if let Ok(name) = String::from_utf16(&units)
            && !name.is_empty()
            && frn != parent
        {
            emit(frn, parent, dir, name)?;
        }
        b = &b[n..];
    }
    Ok(())
}
fn enumerate(root: &Path, c: &Connection) -> Result<i64> {
    let drive = root.to_string_lossy().to_uppercase();
    ensure!(
        drive.len() == 3 && drive.ends_with(":\\") && drive.as_bytes()[0].is_ascii_alphabetic(),
        "Specify drive roots only"
    );
    let volume = fs::File::open(format!(r"\\.\{}", &drive[..2])).map_err(|e| {
        anyhow::anyhow!("Opening {drive} for MFT enumeration requires Windows elevation: {e}")
    })?;
    let root_id = ntfs::info(&ntfs::open(root, 128)?)?;
    c.execute(
        "INSERT INTO tree VALUES(?,?,?,?)",
        params![drive, root_id, root_id, ""],
    )?;
    let mut buf = vec![0u8; 1024 * 1024];
    let mut req = [0u64, 0, i64::MAX as u64];
    let mut n = 0;
    let mut count = 0i64;
    loop {
        if unsafe {
            DeviceIoControl(
                volume.as_raw_handle(),
                FSCTL_ENUM_USN_DATA,
                req.as_ptr().cast(),
                24,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut n,
                std::ptr::null_mut(),
            )
        } == 0
        {
            let e = io::Error::last_os_error();
            if e.raw_os_error() == Some(38) {
                break;
            }
            return Err(e.into());
        }
        ensure!(n >= 8, "Invalid MFT response");
        let next = u64::from_le_bytes(buf[..8].try_into()?);
        ensure!(next > req[0], "MFT enumeration stalled");
        req[0] = next;
        records(&buf[8..n as usize], |id, parent, folder, name| {
            if id == root_id {
                return Ok(());
            }
            if folder {
                c.prepare_cached("INSERT OR REPLACE INTO tree VALUES(?,?,?,?)")?
                    .execute(params![drive, id, parent, name])?;
            }
            c.prepare_cached("INSERT INTO names(name,drive,parent,folder) VALUES(?,?,?,?)")?
                .execute(params![name, drive, parent, folder])?;
            count += 1;
            if count % 8192 == 0 {
                c.execute_batch("COMMIT;BEGIN;")?;
            }
            Ok(())
        })?;
    }
    ensure!(count > 0, "No MFT records");
    Ok(count)
}
pub fn build_mft(db: &Path, roots: &[PathBuf]) -> Result<i64> {
    ensure!(!roots.is_empty(), "Provide drive roots");
    ensure!(
        lines(db, "exclude").is_empty(),
        "MFT mode is volume-wide. Use regular indexing with exclusions."
    );
    let dest = db.with_file_name("mft.sqlite");
    let _guard = lock(&dest)?;
    let temp = tempfile::NamedTempFile::new_in(db.parent().unwrap())?.into_temp_path();
    let c = Connection::open(&temp)?;
    tune(&c, db, 4)?;
    c.execute_batch("PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF; PRAGMA temp_store=FILE; PRAGMA mmap_size=0;
 CREATE TABLE tree(drive TEXT,id INTEGER,parent INTEGER,name TEXT,PRIMARY KEY(drive,id)) WITHOUT ROWID;
 CREATE VIRTUAL TABLE names USING fts5(name,drive UNINDEXED,parent UNINDEXED,folder UNINDEXED,tokenize='trigram',columnsize=0);BEGIN;")?;
    let mut count = 0;
    for root in roots {
        count += enumerate(root, &c)?;
    }
    c.execute_batch("COMMIT")?;
    drop(c);
    fs::OpenOptions::new().write(true).open(&temp)?.sync_all()?;
    temp.persist(dest)?;
    Ok(count)
}
pub(super) fn find(db: &Path, text: &str, offset: usize) -> Result<Vec<Hit>> {
    let c = reader(&db.with_file_name("mft.sqlite"))
        .map_err(|_| anyhow::anyhow!("Create an elevated MFT snapshot with bs mft first"))?;
    let (cond, key) = if text.chars().count() >= 3 {
        (
            "names MATCH ?",
            format!("\"{}\"", text.replace('"', "\"\"")),
        )
    } else {
        ("instr(lower(name),lower(?))>0", text.to_owned())
    };
    let mut q = c.prepare(&format!(
        "SELECT name,drive,parent,folder FROM names WHERE {cond} LIMIT ? OFFSET ?"
    ))?;
    let mut paths=c.prepare("WITH RECURSIVE p(id,parent,path,depth) AS (SELECT id,parent,name,1 FROM tree WHERE drive=?1 AND id=?2 UNION ALL SELECT t.id,t.parent,t.name||'\\'||p.path,p.depth+1 FROM p JOIN tree t ON t.drive=?1 AND t.id=p.parent WHERE p.parent!=p.id AND depth<1024) SELECT path FROM p WHERE id=parent")?;
    let mut rows = q.query(params![key, (PAGE + 1) as i64, offset as i64])?;
    let mut hits = Vec::new();
    while let Some(row) = rows.next()? {
        let drive: String = row.get(1)?;
        let name: String = row.get(0)?;
        let parent: i64 = row.get(2)?;
        let folder: bool = row.get(3)?;
        let dir = paths
            .query_row(params![drive, parent], |r| r.get::<_, String>(0))
            .unwrap_or_else(|_| "<unresolved>".into());
        let path = if dir.is_empty() {
            format!("{drive}{name}")
        } else {
            format!("{}{}\\{}", drive, dir.trim_start_matches('\\'), name)
        };
        hits.push(Hit {
            path,
            folder,
            bytes: -1,
            modified: 0,
        });
    }
    Ok(hits)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn record_bounds() -> Result<()> {
        let mut b = [0u8; 64];
        b[0] = 64;
        b[4] = 2;
        b[8] = 4;
        b[16] = 3;
        b[52] = 16;
        b[56] = 4;
        b[58] = 60;
        b[60] = 65;
        b[62] = 66;
        let mut seen = false;
        records(&b, |f, p, d, s| {
            assert_eq!((f, p, d, s), (4, 3, true, "AB".into()));
            seen = true;
            Ok(())
        })?;
        assert!(seen);
        b[56] = 20;
        assert!(records(&b, |_, _, _, _| Ok(())).is_err());
        Ok(())
    }
}
