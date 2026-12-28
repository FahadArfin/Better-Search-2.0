use super::*;
use std::collections::HashMap;
use windows_sys::Win32::{System::Threading::*, UI::Shell::ExtractIconExW};

type Key = (u32, u64);
struct Icon(usize);
impl Drop for Icon {
    fn drop(&mut self) {
        unsafe {
            DestroyIcon(self.0 as HICON);
        }
    }
}

// Only the icon is transferred to the drawing thread. Never keep an open process handle.
unsafe fn extract((pid, birth): Key) -> Option<Icon> {
    if birth == 0 {
        return None;
    }
    let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if handle.is_null() {
        return None;
    }
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
    let valid = GetProcessTimes(handle, &mut start, &mut end, &mut kernel, &mut user) != 0
        && ((start.dwHighDateTime as u64) << 32 | start.dwLowDateTime as u64) == birth
        && QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut len) != 0;
    CloseHandle(handle);
    if !valid
        || len < 4
        || path[1] != 58
        || path[2] != 92
        || GetDriveTypeW([path[0], 58, 92, 0].as_ptr()) != 3
    {
        return None;
    }
    let mut small = nil();
    ExtractIconExW(path.as_ptr(), 0, nil(), &mut small, 1);
    if small.is_null() {
        None
    } else {
        Some(Icon(small as usize))
    }
}

struct Worker {
    send: mpsc::SyncSender<Key>,
    results: mpsc::Receiver<(Key, Option<Icon>)>,
}
impl Worker {
    fn start() -> Self {
        let (send, rx) = mpsc::sync_channel(48);
        let (tx, results) = mpsc::channel();
        thread::spawn(move || {
            while let Ok(key) = rx.recv() {
                if tx.send((key, unsafe { extract(key) })).is_err() {
                    break;
                }
            }
        });
        Self { send, results }
    }
}
#[derive(Default)]
pub struct Icons {
    worker: Option<Worker>,
    entries: HashMap<Key, Option<Icon>>,
}
impl Icons {
    pub fn collect(&mut self) -> bool {
        let mut changed = false;
        if let Some(worker) = &self.worker {
            for (key, value) in worker.results.try_iter() {
                if let Some(slot) = self.entries.get_mut(&key) {
                    changed |= value.is_some();
                    *slot = value;
                }
            }
        }
        changed
    }
    pub fn retain(&mut self, visible: &[monitor::Process]) {
        self.entries
            .retain(|key, _| visible.iter().any(|p| (p.pid, p.created) == *key));
    }
    pub unsafe fn draw(&mut self, dc: HDC, x: i32, y: i32, p: &monitor::Process) {
        let key = (p.pid, p.created);
        if let Some(icon) = self.entries.get(&key) {
            if let Some(icon) = icon
                && DrawIconEx(dc, x, y, icon.0 as HICON, 16, 16, 0, nil(), DI_NORMAL) != 0
            {
                return;
            }
        } else if self.entries.len() < 64
            && self
                .worker
                .get_or_insert_with(Worker::start)
                .send
                .try_send(key)
                .is_ok()
        {
            self.entries.insert(key, None);
        }
        ui::icon(dc, ui::rect(x, y - 2, 22, 21), "\u{e71d}", ui::colors()[3]);
    }
}

#[test]
fn icon_rejects_stale_process() {
    assert!(unsafe { extract((std::process::id(), 1)) }.is_none());
}
