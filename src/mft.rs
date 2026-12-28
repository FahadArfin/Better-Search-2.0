use super::*;
use std::{io, os::windows::io::AsRawHandle};
use windows_sys::Win32::System::{IO::DeviceIoControl, Ioctl::*};

// File-layout records contain relative byte offsets. Validate before every
// read, including variable-length names and the linked stream list.
fn num<const N: usize>(b: &[u8], pos: usize) -> Result<[u8; N]> {
    Ok(b.get(pos..pos + N)
        .ok_or_else(|| anyhow::anyhow!("Truncated file layout"))?
        .try_into()?)
}
fn u(b: &[u8], pos: usize) -> Result<usize> {
    Ok(u32::from_le_bytes(num(b, pos)?) as usize)
}
fn big(b: &[u8], pos: usize) -> Result<i64> {
    Ok(i64::from_le_bytes(num(b, pos)?))
}
fn string(b: &[u8], p: usize, len: usize) -> Result<String> {
    ensure!(
        len.is_multiple_of(2) && p + len <= b.len(),
        "Invalid UTF16 field"
    );
    Ok(String::from_utf16(
        &b[p..p + len]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|v| u16::from_le_bytes(*v))
            .collect::<Vec<_>>(),
    )
    .unwrap_or_default())
}
fn records(
    b: &[u8],
    mut emit: impl FnMut(i64, i64, &str, i64, i64, i64, i64) -> Result<()>,
) -> Result<()> {
    let mut p = u(b, 4)?;
    for i in 0..u(b, 0)? {
        let frn = big(b, p + 16)?;
        let folder = u(b, p + 12)? & 16 != 0;
        let info = u(b, p + 32)?;
        let when = if info == 0 {
            0
        } else {
            big(b, p + info + 16)? / 10_000_000 - 11644473600
        };
        let mut size = 0;
        let mut allocated = 0;
        let mut off = u(b, p + 28)?;
        while off != 0 {
            let s = p + off;
            if u(b, s + 36)? == 128 {
                let stream = string(b, s + 48, u(b, s + 44)?)?;
                if stream.is_empty() || stream == "::$DATA" || stream == "$DATA" {
                    size = big(b, s + 24)?.max(0);
                    allocated = big(b, s + 16)?.max(0);
                    break;
                }
            }
            let step = u(b, s + 4)?;
            if step == 0 {
                break;
            }
            off += step;
        }
        let mut off = u(b, p + 24)?;
        while off != 0 {
            let n = p + off;
            let flags = u(b, n + 4)?;
            if flags & 2 == 0 || flags & 1 != 0 {
                let parent = big(b, n + 8)?;
                let name = string(b, n + 24, u(b, n + 16)?)?;
                if frn != parent
                    && !name.is_empty()
                    && !name.contains(['\\', '/', char::from(0)])
                    && name != "."
                    && name != ".."
                {
                    emit(frn, parent, &name, folder as i64, size, when, allocated)?;
                    allocated = -1;
                }
            }
            let step = u(b, n)?;
            if step == 0 {
                break;
            }
            off += step;
        }
        let step = u(b, p + 4)?;
        ensure!(step != 0 || i + 1 == u(b, 0)?, "Incomplete file chain");
        p += step;
    }
    Ok(())
}

pub(super) fn load(scan: &mut Scan<'_>, root: &Path, root_id: i64, drive: &str) -> Result<()> {
    ensure!(
        root == Path::new(drive) && drive.len() == 3,
        "Provide a fixed NTFS drive root"
    );
    let vol = fs::File::open(format!(r"\\.\{}", &drive[..2]))
        .map_err(|e| anyhow::anyhow!("Opening {drive} needs Windows elevation: {e}"))?;
    let frn = ntfs::info(&ntfs::open(root, 128)?)?;
    let c = scan.c;
    c.execute_batch("CREATE TEMP TABLE stage(id INTEGER PRIMARY KEY,frn INTEGER,parent INTEGER,name TEXT,kind INTEGER,size INTEGER,modified INTEGER,allocated INTEGER);")?;
    let base: i64 = c.query_row("SELECT coalesce(max(id),0) FROM items", [], |r| r.get(0))?;
    let mut id = base;
    let mut req = QUERY_FILE_LAYOUT_INPUT {
        Flags: QUERY_FILE_LAYOUT_RESTART
            | QUERY_FILE_LAYOUT_INCLUDE_NAMES
            | QUERY_FILE_LAYOUT_INCLUDE_STREAMS
            | QUERY_FILE_LAYOUT_INCLUDE_STREAMS_WITH_NO_CLUSTERS_ALLOCATED
            | QUERY_FILE_LAYOUT_INCLUDE_EXTRA_INFO,
        ..Default::default()
    };
    let mut buf = vec![0u8; 1024 * 1024];
    let mut n = 0;
    loop {
        if unsafe {
            DeviceIoControl(
                vol.as_raw_handle(),
                FSCTL_QUERY_FILE_LAYOUT,
                (&req as *const QUERY_FILE_LAYOUT_INPUT).cast(),
                std::mem::size_of_val(&req) as u32,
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
        req.Flags &= !QUERY_FILE_LAYOUT_RESTART;
        ensure!(n >= 16 && u(&buf, 0)? > 0, "Empty layout block");
        let mut stmt = c.prepare_cached("INSERT INTO stage VALUES(?,?,?,?,?,?,?,?)")?;
        records(
            &buf[..n as usize],
            |f, parent, name, k, size, modified, allocated| {
                if f == frn {
                    return Ok(());
                }
                id += 1;
                stmt.execute(params![id, f, parent, name, k, size, modified, allocated])?;
                Ok(())
            },
        )?;
    }
    ensure!(id > base, "No MFT entries");
    resolve(scan, root_id, drive, frn)?;
    Ok(())
}

fn resolve(scan: &mut Scan<'_>, root_id: i64, drive: &str, frn: i64) -> Result<()> {
    let c = scan.c;
    c.execute_batch("CREATE INDEX temp.edges ON stage(parent) WHERE kind=1; CREATE TEMP TABLE omit(path TEXT PRIMARY KEY COLLATE NOCASE);")?;
    for v in scan.skip.iter().map(Path::new).chain([scan.db]) {
        c.execute("INSERT OR IGNORE INTO omit VALUES(?)", [prefix(v)])?;
    }
    c.execute(
        "WITH RECURSIVE tree(id,frn,path) AS (
 SELECT ?1,?2,?3 UNION ALL
 SELECT s.id,s.frn,t.path||s.name||'\\' FROM tree t JOIN stage s ON s.parent=t.frn AND s.kind=1
 WHERE length(t.path)<32768 AND NOT EXISTS(SELECT 1 FROM omit WHERE path=t.path||s.name||'\\'))
 INSERT INTO dirs(id,drive,frn,path) SELECT id,?3,frn,path FROM tree",
        params![root_id, frn, drive],
    )?;
    let mut last: i64 = c.query_row("SELECT min(id)-1 FROM stage", [], |r| r.get(0))?;
    loop {
        let stop: Option<i64> = c.query_row(
            "SELECT max(id) FROM (SELECT id FROM stage WHERE id>? ORDER BY id LIMIT 8192)",
            [last],
            |r| r.get(0),
        )?;
        let Some(stop) = stop else { break };
        let n=c.execute("INSERT INTO items(id,parent,name,kind,size,modified,allocated)
 SELECT s.id,d.id,s.name,s.kind,s.size,s.modified,s.allocated FROM stage s CROSS JOIN dirs d ON d.frn=s.parent AND d.drive=?1
 WHERE s.id>?2 AND s.id<=?3 AND (s.kind=0 OR EXISTS(SELECT 1 FROM dirs WHERE id=s.id))",params![drive,last,stop])?;
        c.execute(
            "INSERT INTO names(rowid,name) SELECT id,name FROM items WHERE id>? AND id<=?",
            params![last, stop],
        )?;
        scan.stats.entries += n as i64;
        ensure!((scan.progress)(scan.stats), "Cancelled");
        c.execute_batch("COMMIT;BEGIN;")?;
        last = stop;
    }
    let (total, files, nonempty, dated): (i64, i64, i64, i64) = c.query_row(
        "SELECT count(*),sum(kind=0),sum(size>0),sum(modified>0) FROM stage",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    ensure!(
        files < 100 || (nonempty > 0 && dated > 0),
        "MFT metadata unavailable on {drive}: {nonempty} nonempty, {dated} dated"
    );
    let indexed: i64 = c.query_row(
        "SELECT count(*) FROM items WHERE id>=(SELECT min(id) FROM stage)",
        [],
        |r| r.get(0),
    )?;
    ensure!(indexed > 0, "No resolved MFT paths");
    scan.stats.skipped += total - indexed;
    c.execute_batch("DROP TABLE stage;DROP TABLE omit;")?;
    Ok(())
}

pub fn build_mft(db: &Path, roots: &[PathBuf]) -> Result<i64> {
    Ok(build_inner(db, roots, |_| true, true)?.entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn layout_metadata_and_truncation() -> Result<()> {
        let mut b = [0u8; 200];
        b[0] = 1;
        b[4] = 16;
        b[32] = 7;
        b[40] = 40;
        b[44] = 80;
        b[48] = 136;
        b[64] = 5;
        b[72] = 6;
        b[80] = 65;
        b[82] = 66;
        b[84] = 67;
        b[132] = 128;
        b[120] = 42;
        b[168..176].copy_from_slice(&116444736010000000i64.to_le_bytes());
        let mut count = 0;
        records(&b, |id, p, name, k, size, date, _| {
            count += 1;
            assert_eq!((id, p, name, k, size, date), (7, 5, "ABC", 0, 42, 1));
            Ok(())
        })?;
        assert_eq!(count, 1);
        assert!(records(&b[..80], |_, _, _, _, _, _, _| Ok(())).is_err());
        Ok(())
    }
}
