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

// Allow headroom under 500 decimal MB/day for startup and forced catch-up.
// Never spend idle time as credit for an unlimited burst.
const DAILY_BYTES: u64 = 420_000_000;
fn pace(bytes: u64) -> Duration {
    Duration::from_secs(bytes.saturating_mul(86400).div_ceil(DAILY_BYTES).min(3600))
}

fn written() -> Option<u64> {
    let mut io = IO_COUNTERS::default();
    (unsafe { GetProcessIoCounters(GetCurrentProcess(), &mut io) } != 0)
        .then_some(io.WriteTransferCount)
}

pub struct Activity {
    previous: Option<u64>,
    delay: Duration,
    busy: String,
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
            previous: written(),
            delay: Duration::ZERO,
            busy: String::new(),
            idle: 0,
            polls: 0,
            commits: 0,
            last: "Waiting for first check".into(),
        }
    }
    pub fn interval(&self) -> Duration {
        let (base, limit) = if self.quiet { (60, 900) } else { (5, 60) };
        let normal = Duration::from_secs((base << self.idle.min(4)).min(limit));
        if self.quiet {
            normal.max(self.delay)
        } else {
            normal
        }
    }
    pub fn record(&mut self, result: &Result<usize, String>, live: &LiveIndex) -> Duration {
        self.busy = live.busy_folders();
        self.record_sample(result, live.commits, written())
    }
    fn record_sample(
        &mut self,
        result: &Result<usize, String>,
        commits: u64,
        current: Option<u64>,
    ) -> Duration {
        self.delay = current
            .zip(self.previous)
            .map_or(Duration::ZERO, |(end, start)| {
                pace(end.saturating_sub(start))
            });
        self.previous = current;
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
        let folders = if self.busy.is_empty() {
            String::new()
        } else {
            format!(
                "\n\nFrequently changed folders (approx. batches)\n{}",
                self.busy
            )
        };
        format!(
            "This desktop session    {} min\n{totals}\n\nJournal checks    {}\nIndex commits    {}\nLast check    {}\n{state}{folders}\n\nWindows process I/O includes cached and non-disk transfers. These counters do not measure physical SSD writes or separate helper processes.",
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
        for expected in [120, 240, 480, 900, 900] {
            assert_eq!(a.record_sample(&Ok(0), 0, Some(0)).as_secs(), expected)
        }
        assert_eq!(a.record_sample(&Ok(1), 1, Some(0)).as_secs(), 60);
        assert_eq!(
            a.record_sample(&Err("gap".into()), 1, Some(0)).as_secs(),
            300
        );
        save_lines(&db, "ssd", &["off".into()]).unwrap();
        assert_eq!(Activity::new(&db).interval().as_secs(), 5);
    }
    #[test]
    fn budget_charges_only_new_writes_and_respects_fast_mode() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = Activity::new(&dir.path().join("db"));
        a.previous = Some(100);
        assert_eq!(a.record_sample(&Ok(1), 1, Some(4_200_100)).as_secs(), 864);
        assert_eq!(a.record_sample(&Ok(1), 2, Some(4_200_100)).as_secs(), 60);
        assert_eq!(a.record_sample(&Ok(1), 3, Some(u64::MAX)).as_secs(), 3600);
        a.quiet = false;
        assert_eq!(a.interval().as_secs(), 5);
        assert_eq!(pace(0), Duration::ZERO);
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
