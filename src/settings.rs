use super::*;
use std::io::Write;

pub fn lines(db: &Path, key: &str) -> Vec<String> {
    let path = db.with_file_name(format!("{key}.txt"));
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|v| !v.is_empty())
        .map(String::from)
        .collect()
}
pub fn save_lines(db: &Path, key: &str, lines: &[String]) -> Result<()> {
    ensure!(
        key.chars().all(|c| c.is_ascii_alphanumeric()),
        "Invalid setting"
    );
    let mut f = tempfile::NamedTempFile::new_in(db.parent().unwrap())?;
    for line in lines {
        ensure!(!line.contains(['\n', '\r']), "Use one line per entry");
        writeln!(f, "{line}")?;
    }
    f.persist(db.with_file_name(format!("{key}.txt")))?;
    Ok(())
}
pub fn toggle(db: &Path, key: &str, value: &str) -> Result<bool> {
    ensure!(
        !value.trim().is_empty(),
        "Select a result or enter a query first"
    );
    let mut v = lines(db, key);
    let add = if let Some(i) = v.iter().position(|s| s == value) {
        v.remove(i);
        false
    } else {
        v.push(value.into());
        true
    };
    save_lines(db, key, &v)?;
    Ok(add)
}
pub fn cache(db: &Path) -> i64 {
    lines(db, "cache")
        .first()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1i64)
        .clamp(1, 32)
}
pub(super) fn tune(c: &Connection, db: &Path, factor: i64) -> Result<()> {
    c.pragma_update(None, "cache_size", -1024 * cache(db) * factor)?;
    Ok(())
}
pub(super) fn excluded(path: &Path, skip: &[String]) -> bool {
    !skip.is_empty()
        && skip.iter().any(|v| {
            path.to_string_lossy()
                .trim_end_matches('\\')
                .eq_ignore_ascii_case(v.trim_end_matches('\\'))
        })
}
pub fn compress(path: &Path, on: bool) -> Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::{IO::DeviceIoControl, Ioctl::FSCTL_SET_COMPRESSION};
    let f = fs::OpenOptions::new().read(true).write(true).open(path)?;
    let mode = u16::from(on);
    let mut count = 0;
    if unsafe {
        DeviceIoControl(
            f.as_raw_handle(),
            FSCTL_SET_COMPRESSION,
            (&mode as *const u16).cast(),
            2,
            std::ptr::null_mut(),
            0,
            &mut count,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}
