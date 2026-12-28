use super::*;
use std::io::{Read, Seek};
use std::os::windows::fs::MetadataExt;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
type Cancel = Option<(Arc<AtomicUsize>, usize)>;
fn check(cancel: &Cancel) -> Result<()> {
    ensure!(
        !cancel
            .as_ref()
            .is_some_and(|(v, id)| v.load(Ordering::Relaxed) != *id),
        "Cancelled"
    );
    Ok(())
}
fn local(path: &Path) -> Result<fs::File> {
    let m = fs::symlink_metadata(path)?;
    ensure!(
        m.is_file() && m.file_attributes() & (0x400 | 0x1000 | 0x40000 | 0x400000) == 0,
        "Select a locally available regular file"
    );
    Ok(fs::File::open(path)?)
}
pub fn preview(path: &Path) -> Result<String> {
    let f = local(path)?;
    let mut v = Vec::new();
    f.take(8192).read_to_end(&mut v)?;
    if !v.contains(&0)
        && let Ok(text) = std::str::from_utf8(&v)
    {
        return Ok(text.replace("\r\n", "\n").replace('\n', "\r\n"));
    }
    let mut out = String::new();
    for (i, line) in v.chunks(16).enumerate() {
        out.push_str(&format!("{:06X}   ", i * 16));
        for b in line {
            out.push_str(&format!("{b:02X} "));
        }
        out.push_str("  ");
        for &b in line {
            out.push(if b.is_ascii_graphic() { b as char } else { '.' });
        }
        out.push_str("\r\n");
    }
    Ok(out)
}
fn equal(a: &mut fs::File, b: &mut fs::File, bytes: u64, cancel: &Cancel) -> Result<bool> {
    let mut x = [0u8; 32768];
    let mut y = [0u8; 32768];
    let mut left = bytes;
    a.rewind()?;
    while left > 0 {
        check(cancel)?;
        let n = left.min(x.len() as u64) as usize;
        a.read_exact(&mut x[..n])?;
        b.read_exact(&mut y[..n])?;
        if x[..n] != y[..n] {
            return Ok(false);
        }
        left -= n as u64;
    }
    Ok(a.metadata()?.len() == bytes && b.metadata()?.len() == bytes)
}
pub fn duplicates(db: &Path, source: &Path, offset: usize, cancel: Cancel) -> Result<Vec<Hit>> {
    let mut f = local(source)?;
    let size = f.metadata()?.len();
    ensure!(size > 0, "Empty files are excluded");
    let id = ntfs::info(&f)?;
    let c = reader(db)?;
    let mut hits = Vec::new();
    let mut skip = offset;
    let mut stmt=c.prepare("SELECT d.path||i.name,i.modified FROM items i JOIN dirs d ON d.id=i.parent WHERE i.size=? AND i.kind=0")?;
    let mut rows = stmt.query([size as i64])?;
    while let Some(r) = rows.next()? {
        check(&cancel)?;
        let path: String = r.get(0)?;
        let Ok(mut candidate) = local(Path::new(&path)) else {
            continue;
        };
        if source.components().next() == Path::new(&path).components().next()
            && ntfs::info(&candidate).ok() == Some(id)
        {
            continue;
        }
        if candidate.metadata()?.len() != size
            || !equal(&mut f, &mut candidate, size, &cancel).unwrap_or(false)
        {
            continue;
        }
        if skip != 0 {
            skip -= 1;
            continue;
        }
        hits.push(Hit {
            path,
            bytes: size as i64,
            modified: r.get(1)?,
            folder: false,
        });
        if hits.len() > PAGE {
            break;
        }
    }
    check(&cancel)?;
    Ok(hits)
}
/// A single insertion, deletion, substitution or adjacent transposition
/// anywhere in a substring. Long queries use two disjoint FTS anchors.
pub(super) fn near(text: &str, needle: &[char]) -> bool {
    let s = text.to_lowercase().chars().collect::<Vec<_>>();
    for i in 0..s.len() {
        let a = &s[i..];
        if a.len() + 1 < needle.len() {
            break;
        }
        let k = a.iter().zip(needle).take_while(|(x, y)| x == y).count();
        if k == needle.len() {
            return true;
        }
        let a = &a[k..];
        let b = &needle[k..];
        if a.starts_with(&b[1..])
            || (!a.is_empty() && (a[1..].starts_with(b) || a[1..].starts_with(&b[1..])))
            || (a.len() >= 2
                && b.len() >= 2
                && a[0] == b[1]
                && a[1] == b[0]
                && a[2..].starts_with(&b[2..]))
        {
            return true;
        }
    }
    false
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inspect_library() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("work");
        fs::create_dir(&root)?;
        let db = tmp.path().join("db");
        let a = root.join("workspace.txt");
        fs::write(&a, "example")?;
        fs::write(root.join("copy"), "example")?;
        fs::write(root.join("other"), "examplX")?;
        let skip = root.join("skip");
        fs::create_dir(&skip)?;
        fs::write(skip.join("secret"), "example")?;
        toggle(&db, "exclude", skip.to_str().unwrap())?;
        build(&db, &[root], |_| true)?;
        assert_eq!(duplicates(&db, &a, 0, None)?.len(), 1);
        assert_eq!(preview(&a)?, "example");
        assert!(search(&db, "secret", 0)?.is_empty());
        for q in ["~workspcae", "~workpace", "~workxspace", "~warkspace"] {
            assert_eq!(search(&db, q, 0)?.len(), 1, "{q}");
        }
        assert!(search(&db, "~warkspxce", 0)?.is_empty());
        assert!(toggle(&db, "saved", "type:code")?);
        assert!(!toggle(&db, "saved", "type:code")?);
        Ok(())
    }
}
