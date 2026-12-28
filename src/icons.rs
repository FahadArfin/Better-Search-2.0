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
    pub fn retain<'a>(&mut self, visible: impl Iterator<Item = &'a monitor::Process> + Clone) {
        self.entries
            .retain(|key, _| visible.clone().any(|p| (p.pid, p.created) == *key));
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

type FileResult = (String, Option<Icon>);
struct FileWorker {
    tx: mpsc::SyncSender<String>,
    rx: mpsc::Receiver<FileResult>,
}
unsafe fn lookup(ext: &str) -> Option<(i32, Icon)> {
    use windows_sys::Win32::UI::Shell::{
        SHFILEINFOW, SHGFI_ICON, SHGFI_SMALLICON, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW,
    };
    let mut info = SHFILEINFOW::default();
    let folder = ext == "/";
    let path = if folder {
        "folder".into()
    } else {
        format!("file{ext}")
    };
    SHGetFileInfoW(
        wide(&path).as_ptr(),
        if folder {
            FILE_ATTRIBUTE_DIRECTORY
        } else {
            FILE_ATTRIBUTE_NORMAL
        },
        &mut info,
        size_of::<SHFILEINFOW>() as _,
        SHGFI_ICON | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES,
    );
    (!info.hIcon.is_null()).then(|| (info.iIcon, Icon(info.hIcon as usize)))
}
impl FileWorker {
    fn start() -> Self {
        let (tx, requests) = mpsc::sync_channel::<String>(32);
        let (done, rx) = mpsc::sync_channel(32);
        thread::spawn(move || {
            let Ok(_apt) = (unsafe { shell::Apartment::init() }) else {
                return;
            };
            let generic = unsafe { lookup(".bs_unknown_type") }.map(|v| v.0);
            while let Ok(ext) = requests.recv() {
                let icon = unsafe { lookup(&ext) }
                    .filter(|(id, _)| ext.is_empty() || Some(*id) != generic)
                    .map(|v| v.1);
                if done.send((ext, icon)).is_err() {
                    break;
                }
            }
        });
        Self { tx, rx }
    }
}
#[derive(Default)]
struct Files {
    worker: Option<FileWorker>,
    cache: std::collections::VecDeque<FileResult>,
    pending: std::collections::HashSet<String>,
}
thread_local! {static FILES:std::cell::RefCell<Files>=Default::default();}
pub fn collect_files() -> bool {
    FILES.with_borrow_mut(|files| {
        let Some(worker) = &files.worker else {
            return false;
        };
        let mut changed = false;
        while let Ok(pair) = worker.rx.try_recv() {
            files.pending.remove(&pair.0);
            if files.cache.len() == 128 {
                files.cache.pop_front();
            }
            files.cache.push_back(pair);
            changed = true;
        }
        changed
    })
}
fn suffix(name: &str) -> String {
    name.rsplit_once('.')
        .filter(|(_, v)| {
            !v.is_empty() && v.len() <= 16 && v.bytes().all(|c| c.is_ascii_alphanumeric())
        })
        .map(|(_, v)| format!(".{}", v.to_ascii_lowercase()))
        .unwrap_or_default()
}
pub unsafe fn file(dc: HDC, x: i32, y: i32, name: &str, folder: bool) {
    let ext = if folder { "/".into() } else { suffix(name) };
    // Several formats can be registered to the same handler. Keep those
    // recognizable even when the shell supplies identical application icons.
    let badge = match ext.as_str() {
        ".doc" | ".docx" | ".rtf" => Some(("DOC", 0x265fbd)),
        ".xls" | ".xlsx" | ".xlsm" => Some(("XLS", 0x157248)),
        ".ppt" | ".pptx" => Some(("PPT", 0xb64428)),
        ".csv" => Some(("CSV", 0x167475)),
        ".config" | ".cfg" => Some(("CFG", 0x486581)),
        ".md" => Some(("MD", 0x486581)),
        ".rs" => Some(("RS", 0x9e4728)),
        ".js" => Some(("JS", 0x896010)),
        ".ts" => Some(("TS", 0x2865a1)),
        ".py" => Some(("PY", 0x345f8d)),
        _ => None,
    };
    if let Some((tag, tint)) = badge {
        tile(dc, x, y, tag, tint);
        return;
    }
    let drawn = FILES.with_borrow_mut(|files| {
        if let Some((_, icon)) = files.cache.iter().find(|(key, _)| key == &ext) {
            return icon.as_ref().is_some_and(|icon| {
                DrawIconEx(
                    dc,
                    x + 2,
                    y + 2,
                    icon.0 as HICON,
                    16,
                    16,
                    0,
                    nil(),
                    DI_NORMAL,
                ) != 0
            });
        }
        if !files.pending.contains(&ext)
            && files
                .worker
                .get_or_insert_with(FileWorker::start)
                .tx
                .try_send(ext.clone())
                .is_ok()
        {
            files.pending.insert(ext.clone());
        }
        false
    });
    if drawn {
        return;
    }
    if folder || ext.is_empty() {
        ui::icon(
            dc,
            ui::rect(x + 1, y, 22, 20),
            if folder { "\u{e8b7}" } else { "\u{e8a5}" },
            if folder { 0xe2b24b } else { ui::colors()[3] },
        );
    } else {
        let idx = ext
            .bytes()
            .fold(0usize, |v, b| v.wrapping_mul(31).wrapping_add(b as usize))
            % 6;
        let tint = [0x316eaa, 0x247462, 0x6c53a5, 0xa74e48, 0x346c83, 0x855589][idx];
        tile(
            dc,
            x,
            y,
            &ext[1..ext.len().min(4)].to_ascii_uppercase(),
            tint,
        );
    }
}
unsafe fn tile(dc: HDC, x: i32, y: i32, tag: &str, tint: u32) {
    ui::fill(dc, ui::rect(x - 1, y, 24, 20), tint, 5);
    let font = CreateFontW(-11, 0, 0, 0, 700, 0, 0, 0, 1, 0, 0, 5, 0, w!("Consolas"));
    let old = SelectObject(dc, font);
    SetBkMode(dc, TRANSPARENT as _);
    SetTextColor(dc, 0xffffff);
    let mut area = ui::rect(x - 1, y, 24, 20);
    DrawTextW(
        dc,
        wide(tag).as_ptr(),
        -1,
        &mut area,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    SelectObject(dc, old);
    DeleteObject(font);
}
#[test]
fn file_types_use_only_short_extensions() {
    assert_eq!(suffix("photo.JPG"), ".jpg");
    assert_eq!(suffix("data.tar.gz"), ".gz");
    assert_eq!(suffix("a.txt:stream"), "");
    assert_eq!(suffix("$Boot"), "");
}
