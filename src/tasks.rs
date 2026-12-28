use super::*;
use anyhow::{Context, Result, ensure};
use std::collections::HashMap;
use windows_sys::Win32::System::{RemoteDesktop::ProcessIdToSessionId, Threading::*};

pub type Key = (u32, u64);
pub struct Target {
    pub name: String,
    pub primary: Key,
    pub members: Vec<Key>,
}

// Holding the state object owns precisely our suspension. Closing it releases
// that suspension even if the UI exits unexpectedly. Resolve the Windows 11
// native entry points at runtime so older systems keep the other actions.
type CreateState =
    unsafe extern "system" fn(*mut HANDLE, u32, *mut core::ffi::c_void, HANDLE, u32) -> i32;
type ChangeState =
    unsafe extern "system" fn(HANDLE, HANDLE, u32, *mut core::ffi::c_void, usize, u32) -> i32;
unsafe fn state_api() -> Option<(CreateState, ChangeState)> {
    let dll = GetModuleHandleW(w!("ntdll.dll"));
    if dll.is_null() {
        return None;
    }
    let create = GetProcAddress(dll, c"NtCreateProcessStateChange".as_ptr().cast())?;
    let change = GetProcAddress(dll, c"NtChangeProcessState".as_ptr().cast())?;
    Some((
        std::mem::transmute::<unsafe extern "system" fn() -> isize, CreateState>(create),
        std::mem::transmute::<unsafe extern "system" fn() -> isize, ChangeState>(change),
    ))
}
struct Owned(HANDLE);
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

unsafe fn open((pid, stamp): Key, rights: u32) -> Result<Owned> {
    ensure!(
        stamp != 0,
        "Windows did not provide a verified start time for PID {pid}."
    );
    let h = OpenProcess(
        PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | rights,
        0,
        pid,
    );
    if h.is_null() {
        return Err(std::io::Error::last_os_error())
            .with_context(|| format!("Cannot access PID {pid}"));
    }
    let process = Owned(h);
    let mut t = [FILETIME::default(); 4];
    ensure!(
        GetProcessTimes(h, &mut t[0], &mut t[1], &mut t[2], &mut t[3]) != 0
            && ((t[0].dwHighDateTime as u64) << 32 | t[0].dwLowDateTime as u64) == stamp
            && WaitForSingleObject(h, 0) == WAIT_TIMEOUT,
        "PID {pid} has exited or changed. Select it again."
    );
    Ok(process)
}

unsafe fn controllable(key: Key, rights: u32) -> Result<Owned> {
    let pid = key.0;
    let mut shell = 0;
    GetWindowThreadProcessId(GetShellWindow(), &mut shell);
    ensure!(
        pid > 4 && pid != std::process::id() && pid != shell,
        "Cannot control this system or application process."
    );
    let h = open(key, rights)?;
    let (mut own, mut session) = (0, 0);
    ensure!(
        ProcessIdToSessionId(std::process::id(), &mut own) != 0
            && ProcessIdToSessionId(pid, &mut session) != 0
            && session != 0
            && session == own,
        "PID {pid} is outside your desktop session."
    );
    let mut critical = 1;
    let mut level = 0u32;
    ensure!(
        IsProcessCritical(h.0, &mut critical) != 0
            && critical == 0
            && GetProcessInformation(
                h.0,
                ProcessProtectionLevelInfo,
                (&mut level as *mut u32).cast(),
                size_of::<u32>() as u32
            ) != 0
            && level == PROTECTION_LEVEL_NONE,
        "PID {pid} is critical, protected or cannot be verified."
    );
    Ok(h)
}
unsafe fn image_path(key: Key) -> Result<String> {
    let h = open(key, 0)?;
    let mut path = vec![0u16; 32768];
    let mut size = path.len() as u32;
    ensure!(
        QueryFullProcessImageNameW(h.0, 0, path.as_mut_ptr(), &mut size) != 0,
        "Windows did not return an executable path."
    );
    Ok(String::from_utf16(&path[..size as usize])?)
}
struct Pause {
    _state: Owned,
    process: Owned,
}
#[derive(Default)]
pub struct Pauses(HashMap<Key, Pause>);
impl Pauses {
    pub fn contains(&self, key: Key) -> bool {
        self.0.contains_key(&key)
    }
    pub fn cleanup(&mut self) {
        self.0
            .retain(|_, v| unsafe { WaitForSingleObject(v.process.0, 0) == WAIT_TIMEOUT });
    }
    pub fn release(&mut self, keys: &[Key]) {
        for key in keys {
            self.0.remove(key);
        }
    }
    unsafe fn pause(&mut self, keys: &[Key]) -> Result<()> {
        let (create, change) = state_api().context("Pausing requires Windows 11.")?;
        let mut added = Vec::new();
        // A failure drops all pending state handles, undoing this operation.
        for &key in keys {
            if self.contains(key) {
                continue;
            }
            let process = controllable(key, PROCESS_SET_INFORMATION | PROCESS_SUSPEND_RESUME)?;
            let mut state = nil();
            let rc = create(&mut state, 1, nil(), process.0, 0);
            ensure!(
                rc >= 0 && !state.is_null(),
                "Could not create pause for PID {} ({rc:#x}).",
                key.0
            );
            let state = Owned(state);
            let rc = change(state.0, process.0, 0, nil(), 0, 0);
            ensure!(rc >= 0, "Could not pause PID {} ({rc:#x}).", key.0);
            added.push((
                key,
                Pause {
                    _state: state,
                    process,
                },
            ));
        }
        self.0.extend(added);
        Ok(())
    }
}
unsafe fn end(keys: &[Key]) -> Result<()> {
    // Validate every member before ending any. Never resolve a PID again once
    // the handles have been checked against the displayed sample.
    let handles = keys
        .iter()
        .map(|&key| controllable(key, PROCESS_TERMINATE))
        .collect::<Result<Vec<_>>>()?;
    let mut failed = Vec::new();
    for (key, handle) in keys.iter().zip(handles) {
        if TerminateProcess(handle.0, 1) == 0 && WaitForSingleObject(handle.0, 0) != WAIT_OBJECT_0 {
            failed.push(key.0);
        }
    }
    ensure!(
        failed.is_empty(),
        "Windows could not end these PIDs: {failed:?}"
    );
    Ok(())
}
pub unsafe fn menu(h: HWND, point: POINT, target: Target) -> Result<()> {
    let keys = &target.members;
    let group = keys.len() > 1;
    let paused = STATE.with_borrow(|b| keys.iter().any(|&k| b.pauses.contains(k)));
    let allowed = keys.iter().all(|&k| controllable(k, 0).is_ok());
    let path = image_path(target.primary).ok();
    let what = if group {
        format!("{} ({} processes)", target.name, keys.len())
    } else {
        format!("{} (PID {})", target.name, target.primary.0)
    };
    use context_menu::{Item, Symbol};
    let pause = match (paused, group) {
        (true, true) => "Resume paused processes",
        (true, false) => "Resume",
        (false, true) => "Pause app",
        (false, false) => "Pause",
    };
    let choice = context_menu::show(
        h,
        point,
        vec![
            Item::new(0, Symbol::Process, &what.replace('&', "&&"), false),
            Item::divider(),
            Item::new(
                1,
                if paused { Symbol::Play } else { Symbol::Pause },
                pause,
                paused || (allowed && state_api().is_some()),
            ),
            Item::new(
                2,
                Symbol::Stop,
                if group {
                    "End app\u{2026}"
                } else {
                    "End task\u{2026}"
                },
                allowed,
            ),
            Item::divider(),
            Item::new(3, Symbol::Folder, "Open file location", path.is_some()),
            Item::new(4, Symbol::Link, "Copy file path", path.is_some()),
            Item::new(
                5,
                Symbol::Id,
                if group {
                    "Copy process IDs"
                } else {
                    "Copy process ID"
                },
                true,
            ),
            Item::new(6, Symbol::Info, "Properties", path.is_some()),
        ],
    )?;
    match choice {
        1 if paused => STATE.with_borrow_mut(|b| b.pauses.release(keys)),
        1 if allowed => STATE.with_borrow_mut(|b| b.pauses.pause(keys))?,
        2 if allowed => {
            let warning = format!(
                "End {what}?\n\nUnsaved work may be lost.{}",
                if group {
                    " This ends every process listed in this group."
                } else {
                    ""
                }
            );
            if MessageBoxW(
                h,
                wide(&warning).as_ptr(),
                w!("End task"),
                MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
            ) == IDYES
            {
                end(keys)?;
                STATE.with_borrow_mut(|b| b.pauses.release(keys));
            }
        }
        5 => {
            let ids = keys
                .iter()
                .map(|k| k.0.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            shell::clipboard(h, &ids, false)?;
        }
        3 | 4 | 6 => {
            let action = match choice {
                3 => FileAction::Reveal,
                4 => FileAction::Path,
                _ => FileAction::Properties,
            };
            shell::perform(h, &path.context("Executable path unavailable.")?, action)?;
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command, Stdio};

    #[test]
    fn heartbeat() {
        let Some(path) = std::env::var_os("BS_TEST_HEARTBEAT") else {
            return;
        };
        use std::io::Write;
        let mut file = std::fs::File::create(path).unwrap();
        for _ in 0..500 {
            file.write_all(&[1]).unwrap();
            thread::sleep(Duration::from_millis(20));
        }
    }
    struct Worker(Child, PathBuf);
    impl Drop for Worker {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    impl Worker {
        fn start(path: PathBuf) -> Self {
            let process = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "tasks::tests::heartbeat"])
                .env("BS_TEST_HEARTBEAT", &path)
                .creation_flags(CREATE_NO_WINDOW)
                .stdout(Stdio::null())
                .spawn()
                .unwrap();
            let worker = Self(process, path);
            worker.wait_tick();
            worker
        }
        fn ticks(&self) -> usize {
            std::fs::read(&self.1).unwrap_or_default().len()
        }
        fn wait_tick(&self) {
            let v = self.ticks();
            for _ in 0..100 {
                thread::sleep(Duration::from_millis(20));
                if self.ticks() > v {
                    return;
                }
            }
            panic!("worker is not advancing");
        }
        fn key(&self) -> Key {
            use std::os::windows::io::AsRawHandle;
            let mut t = [FILETIME::default(); 4];
            unsafe {
                assert_ne!(
                    GetProcessTimes(
                        self.0.as_raw_handle(),
                        &mut t[0],
                        &mut t[1],
                        &mut t[2],
                        &mut t[3]
                    ),
                    0
                )
            }
            (
                self.0.id(),
                ((t[0].dwHighDateTime as u64) << 32) | t[0].dwLowDateTime as u64,
            )
        }
    }
    #[test]
    fn excludes_self_and_unknown_start_times() {
        unsafe {
            assert!(controllable((std::process::id(), 42), 0).is_err());
            assert!(open((std::process::id(), 0), 0).is_err());
        }
    }
    #[test]
    fn control_disposable_workers() -> Result<()> {
        unsafe {
            let mut session = 0;
            if ProcessIdToSessionId(std::process::id(), &mut session) == 0 || session == 0 {
                return Ok(());
            }
            let temp = tempfile::tempdir()?;
            let mut a = Worker::start(temp.path().join("a"));
            let mut b = Worker::start(temp.path().join("b"));
            let keys = [a.key(), b.key()];
            let stale = [a.key(), (b.key().0, b.key().1 + 1)];
            assert!(end(&stale).is_err());
            a.wait_tick();
            if state_api().is_some() {
                let mut held = Pauses::default();
                assert!(held.pause(&stale).is_err());
                a.wait_tick();
                held.pause(&keys)?;
                thread::sleep(Duration::from_millis(80));
                let before = (a.ticks(), b.ticks());
                thread::sleep(Duration::from_millis(150));
                assert_eq!(before, (a.ticks(), b.ticks()));
                held.release(&keys[..1]);
                a.wait_tick();
                assert_eq!(before.1, b.ticks());
                drop(held);
                b.wait_tick();
            }
            end(&keys)?;
            assert_eq!(a.0.wait()?.code(), Some(1));
            assert_eq!(b.0.wait()?.code(), Some(1));
        }
        Ok(())
    }
}
