use super::*;
use std::{fs, path::Path};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessIoCounters, IO_COUNTERS};

// Separate from the short-lived index writer lock so the CLI and elevated
// rebuild helper can still run. Wait briefly for an updater handoff.
pub fn desktop(db: &Path) -> anyhow::Result<Option<fs::File>> {
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(db.with_extension("desktop.lock"))?;
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--after-update")) {
        // The updater starts its child before tearing down video and native controls.
        file.lock()?;
        return Ok(Some(file));
    }
    for _ in 0..20 {
        match file.try_lock() {
            Ok(()) => return Ok(Some(file)),
            Err(fs::TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(30)),
            Err(fs::TryLockError::Error(e)) => return Err(e.into()),
        }
    }
    Ok(None)
}

pub struct Activity {
    pub quiet: bool,
    started: Instant,
    idle: u32,
    polls: u64,
    commits: u64,
    last: String,
}

impl Activity {
    pub fn new(db: &Path) -> Self {
        Self {
            quiet: lines(db, "ssd").first().is_none_or(|x| x != "off"),
            started: Instant::now(),
            idle: 0,
            polls: 0,
            commits: 0,
            last: "Waiting for first check".into(),
        }
    }
    pub fn interval(&self) -> Duration {
        let (base, limit) = if self.quiet { (60, 180) } else { (5, 60) };
        Duration::from_secs((base << self.idle.min(4)).min(limit))
    }
    pub fn record(&mut self, result: &Result<usize, String>, commits: u64) -> Duration {
        self.polls += 1;
        self.commits = commits;
        self.last = match result {
            Ok(n) => format!("{n} changed folders"),
            Err(err) => format!("Journal update issue. {err}"),
        };
        self.idle = if matches!(result, Ok(0)) {
            (self.idle + 1).min(4)
        } else {
            0
        };
        if result.is_err() {
            Duration::from_secs(300)
        } else {
            self.interval()
        }
    }
    pub fn describe(&self, next: Instant, syncing: bool) -> String {
        let mut io = IO_COUNTERS::default();
        let totals = if unsafe { GetProcessIoCounters(GetCurrentProcess(), &mut io) } != 0 {
            format!(
                "Read    {}\nWritten    {}",
                ui::size(io.ReadTransferCount as i64),
                ui::size(io.WriteTransferCount as i64)
            )
        } else {
            "Process counters unavailable".into()
        };
        let state = if syncing {
            "Checking journals".to_owned()
        } else {
            format!(
                "Next check in {} s if indexed",
                next.saturating_duration_since(Instant::now()).as_secs()
            )
        };
        format!(
            "This desktop session    {} min\n{totals}\n\nJournal checks    {}\nIndex commits    {}\nLast check    {}\n{state}\n\nWindows process I/O includes cached and non-disk transfers. These counters do not measure physical SSD writes or separate helper processes.",
            self.started.elapsed().as_secs() / 60,
            self.polls,
            self.commits,
            self.last
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quiet_by_default_and_backoff_resets() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("index.sqlite");
        let mut a = Activity::new(&db);
        assert!(a.quiet);
        for expected in [120, 180, 180] {
            assert_eq!(a.record(&Ok(0), 0).as_secs(), expected)
        }
        assert_eq!(a.record(&Ok(1), 1).as_secs(), 60);
        assert_eq!(a.record(&Err("gap".into()), 1).as_secs(), 300);
        save_lines(&db, "ssd", &["off".into()]).unwrap();
        assert_eq!(Activity::new(&db).interval().as_secs(), 5);
    }
    #[test]
    fn desktop_lock_releases() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("index.sqlite");
        let guard = desktop(&db).unwrap().unwrap();
        assert!(desktop(&db).unwrap().is_none());
        drop(guard);
        assert!(desktop(&db).unwrap().is_some());
    }
}
