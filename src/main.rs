#![windows_subsystem = "windows"]
#![allow(unsafe_op_in_unsafe_fn)]
use better_search::*;
mod actions;
mod shell;
use shell::FileAction;
mod dashboard;
mod icons;
mod monitor;
use dashboard::{STATE, TAB};
mod ui;
mod update;
use actions::{popup, selected};
use std::sync::atomic::AtomicUsize;
use std::{
    path::PathBuf,
    ptr::null_mut as nil,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use ui::{ACTIVE, HITS, NAV};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        Storage::FileSystem::*,
        System::LibraryLoader::*,
        UI::{Controls::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::w,
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
unsafe fn label(h: HWND, s: &str) {
    SetWindowTextW(h, wide(s).as_ptr());
}
unsafe fn input(h: HWND) -> String {
    let mut buf = vec![0; GetWindowTextLengthW(h) as usize + 1];
    let n = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
    String::from_utf16_lossy(&buf[..n as usize])
}
fn board_point(l: LPARAM) -> POINT {
    POINT {
        x: l as i16 as i32 - ui::left(),
        y: (l >> 16) as i16 as i32 + 48,
    }
}
unsafe fn process_capacity(h: HWND) -> usize {
    let mut r = RECT::default();
    GetClientRect(h, &mut r);
    dashboard::capacity(r.bottom)
}
unsafe fn refresh_processes(h: HWND) {
    let cap = process_capacity(h);
    let info = STATE.with_borrow_mut(|b| b.scroll_info(cap));
    SetScrollInfo(GetDlgItem(h, 56), SB_CTL, &info, 1);
    InvalidateRect(h, nil(), 0);
}
const ACTION: u32 = WM_APP + 1;
unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_MOUSEMOVE if TAB.get() != 50 => {
            let (changed, hand) = STATE.with_borrow_mut(|b| b.hover(board_point(l)));
            if hand {
                SetCursor(LoadCursorW(nil(), IDC_HAND));
            }
            if changed {
                InvalidateRect(h, nil(), 0);
            }
            0
        }
        WM_LBUTTONUP if TAB.get() != 50 => {
            PostMessageW(h, ACTION, 53, l);
            0
        }
        WM_CONTEXTMENU if GetDlgCtrlID(w as HWND) == 8 => {
            PostMessageW(h, ACTION, 42, l);
            0
        }
        WM_HOTKEY => {
            PostMessageW(h, ACTION, 19, 0);
            0
        }
        WM_CLOSE => {
            PostMessageW(h, ACTION, 99, 0);
            0
        }

        WM_PAINT => {
            ui::paint(h);
            0
        }
        WM_MEASUREITEM => {
            (*(l as *mut MEASUREITEMSTRUCT)).itemHeight = 34;
            1
        }
        WM_DRAWITEM => {
            ui::draw(&*(l as *const DRAWITEMSTRUCT));
            1
        }

        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let dc = w as HDC;
            let [base, panel, fg, muted, _, _, _, _] = ui::colors();
            let id = GetDlgCtrlID(l as HWND);
            let bg = if matches!(id, 1 | 8 | 11 | 18 | 31 | 32) {
                panel
            } else {
                base
            };
            SetTextColor(dc, ui::rgb(if id == 5 || id == 7 { muted } else { fg }));
            SetBkColor(dc, ui::rgb(bg));
            SetDCBrushColor(dc, ui::rgb(bg));
            GetStockObject(DC_BRUSH) as _
        }
        WM_VSCROLL if TAB.get() == 52 && l != 0 && GetDlgCtrlID(l as HWND) == 56 => {
            let mut info = SCROLLINFO {
                cbSize: size_of::<SCROLLINFO>() as u32,
                fMask: SIF_TRACKPOS,
                ..Default::default()
            };
            GetScrollInfo(l as HWND, SB_CTL, &mut info);
            let cap = process_capacity(h);
            STATE.with_borrow_mut(|b| b.scroll((w & 65535) as i32, info.nTrackPos as usize, cap));
            refresh_processes(h);
            0
        }
        WM_COMMAND => {
            let id = w & 65535;
            if id == 55 && w >> 16 == EN_CHANGE as usize {
                let value = input(l as HWND);
                STATE.with_borrow_mut(|b| b.filter(value));
                refresh_processes(h);
            } else if id == 8 && w >> 16 == LBN_SELCHANGE as usize {
                PostMessageW(h, ACTION, 40, 0);
            } else if id == 8 && w >> 16 == LBN_DBLCLK as usize {
                PostMessageW(h, ACTION, 43, 0);
            } else if l != 0
                && ((id == 1 && w >> 16 == EN_CHANGE as usize)
                    || (id != 1 && id != 8 && w >> 16 == 0))
            {
                PostMessageW(h, ACTION, id, 0);
            }
            0
        }
        WM_SIZE => {
            PostMessageW(h, ACTION, 10, 0);
            0
        }
        WM_GETMINMAXINFO => {
            (*(l as *mut MINMAXINFO)).ptMinTrackSize = if ui::COMPACT.get() {
                POINT { x: 760, y: 390 }
            } else {
                POINT { x: 1000, y: 730 }
            };
            0
        }
        _ => DefWindowProcW(h, msg, w, l),
    }
}
fn main() {
    unsafe {
        if let Err(e) = run() {
            MessageBoxW(
                nil(),
                wide(&e.to_string()).as_ptr(),
                w!("Better Search"),
                MB_ICONERROR,
            );
        }
    }
}

enum Event {
    Downloading,
    Update(anyhow::Result<Option<update::Package>>),
    Storage(usize, Result<storage::Folder, String>),
    System(usize, monitor::Sample),
    Progress(Stats),
    Done(Result<Stats, String>),
    Synced(Result<usize, String>),
    Preview(usize, String),
    Rows(usize, Result<Vec<Hit>, String>, Duration),
}
unsafe fn fixed_drives() -> Vec<PathBuf> {
    (b'A'..=b'Z')
        .map(|d| format!("{}:\\", d as char))
        .filter(|d| GetDriveTypeW(wide(d).as_ptr()) == 3)
        .map(Into::into)
        .collect()
}
unsafe fn apply_filter(edit: HWND, key: &str, token: &str) {
    let q = input(edit);
    let mut terms: Vec<_> = q
        .split_whitespace()
        .filter(|t| {
            !t.split_once(':').is_some_and(|(k, _)| {
                k.eq_ignore_ascii_case(key)
                    || (key == "size"
                        && (k.eq_ignore_ascii_case("min") || k.eq_ignore_ascii_case("max")))
            })
        })
        .collect();
    if !token.is_empty() {
        terms.push(token)
    }
    label(edit, &terms.join(" "));
    SetFocus(edit);
    SendMessageW(edit, EM_SETSEL, usize::MAX, -1);
}
unsafe fn run() -> anyhow::Result<()> {
    let _apartment = shell::Apartment::init()?;
    let db = database()?;
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--mft")) {
        let total = build_mft(&db, &fixed_drives())?;
        MessageBoxW(
            nil(),
            wide(&format!("Live index rebuilt from NTFS. {total} records.")).as_ptr(),
            w!("Better Search"),
            MB_OK,
        );
        return Ok(());
    }
    ui::THEME.set(
        lines(&db, "theme")
            .first()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
    );
    let instance = GetModuleHandleW(nil());
    InitCommonControls();
    let class = WNDCLASSW {
        lpfnWndProc: Some(proc),
        hInstance: instance,
        hCursor: LoadCursorW(nil(), IDC_ARROW),
        hIcon: LoadIconW(instance, 101usize as _),
        hbrBackground: (COLOR_WINDOW + 1) as _,
        lpszClassName: w!("BetterSearchDesktop"),
        ..Default::default()
    };
    RegisterClassW(&class);
    let h = CreateWindowExW(
        WS_EX_COMPOSITED,
        class.lpszClassName,
        w!("Better Search"),
        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        1220,
        830,
        nil(),
        nil(),
        instance,
        nil(),
    );
    anyhow::ensure!(!h.is_null(), "Could not create window");
    ui::HOT.set(RegisterHotKey(h, 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, VK_SPACE as u32) != 0);
    let font = CreateFontW(
        -16,
        0,
        0,
        0,
        400,
        0,
        0,
        0,
        1,
        0,
        0,
        5,
        0,
        w!("Segoe UI Variable Text"),
    );
    let child = |id: usize, kind, title: &str, style: u32| {
        let item = CreateWindowExW(
            0,
            kind,
            wide(title).as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | style,
            0,
            0,
            1,
            1,
            h,
            id as _,
            instance,
            nil(),
        );
        SendMessageW(item, WM_SETFONT, font as _, 1);
        item
    };
    let process_search = child(
        55,
        w!("EDIT"),
        "",
        WS_TABSTOP | ES_AUTOHSCROLL as u32 | WS_BORDER,
    );
    SendMessageW(
        process_search,
        EM_SETCUEBANNER,
        1,
        w!("Search processes or PID") as _,
    );
    SendMessageW(process_search, EM_SETMARGINS, 3, 0x80008);
    let scrollbar = child(56, w!("SCROLLBAR"), "", SBS_VERT as u32);
    let edit = child(1, w!("EDIT"), "", WS_TABSTOP | ES_AUTOHSCROLL as u32);
    SendMessageW(
        edit,
        EM_SETCUEBANNER,
        1,
        w!("Search files and folders   ·   Try ext:pdf or ~report") as _,
    );
    SendMessageW(edit, EM_SETMARGINS, 3, 0x80008);
    let drives = fixed_drives();
    let button = |id, t: &str| child(id, w!("BUTTON"), t, WS_TABSTOP | BS_OWNERDRAW as u32);
    let tabs = [
        button(50, "Search"),
        button(51, "Storage"),
        button(52, "System"),
    ];
    let watch = Arc::new(AtomicUsize::new(0));
    let updater = button(54, concat!("Update  ·  ", env!("CARGO_PKG_VERSION")));
    let scan = button(2, "Refresh");
    let prev = button(3, "Previous");
    let next = button(4, "Next");
    let reveal = button(6, "Show in folder");
    let tools = button(13, "Settings");
    let preview_btn = button(16, "Preview  F3");
    let pane = child(
        18,
        w!("EDIT"),
        "",
        WS_VSCROLL | ES_READONLY as u32 | ES_MULTILINE as u32,
    );
    ShowWindow(pane, SW_HIDE);
    let mut inspecting = false;
    let pane_title = child(31, w!("STATIC"), "", 0x80);
    let clear = button(32, "×");
    let filters = [
        button(33, "Type   ▾"),
        button(34, "Size   ▾"),
        button(35, "Modified   ▾"),
    ];
    let roots: Vec<_> = (0..=drives.len().min(4))
        .map(|i| {
            let name = if i == 0 {
                "All drives".into()
            } else if i == 4 && drives.len() > 4 {
                "More drives…".into()
            } else {
                let drive = drives[i - 1].display().to_string();
                let mut buf = [0u16; 128];
                GetVolumeInformationW(
                    wide(&drive).as_ptr(),
                    buf.as_mut_ptr(),
                    128,
                    nil(),
                    nil(),
                    nil(),
                    nil(),
                    0,
                );
                let name =
                    String::from_utf16_lossy(&buf[..buf.iter().position(|v| *v == 0).unwrap_or(0)]);
                format!(
                    "{}  {}",
                    &drive[..2],
                    if name.is_empty() { "Local disk" } else { &name }
                )
            };
            button(60 + i, &name)
        })
        .collect();
    let mut original = RECT::default();
    let mut preview_seq = 0usize;
    let (preview_tx, preview_rx) = mpsc::channel::<(usize, String)>();
    let mut duplicate = None::<String>;
    let float = button(19, "Compact");
    let info = child(5, w!("STATIC"), "", 0x4080);
    let status = child(7, w!("STATIC"), "", 0x4080);
    let list = child(
        8,
        w!("LISTBOX"),
        "",
        WS_TABSTOP
            | WS_VSCROLL
            | LBS_NOTIFY as u32
            | LBS_OWNERDRAWFIXED as u32
            | LBS_NOINTEGRALHEIGHT as u32
            | LBS_NODATA as u32,
    );
    let style_controls = || {
        let dark = i32::from(ui::THEME.get() != 2);
        windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(
            h,
            20,
            (&dark as *const i32).cast(),
            4,
        );
        for ctl in [pane, list, scrollbar] {
            SetWindowTheme(
                ctl,
                if dark != 0 {
                    w!("DarkMode_Explorer")
                } else {
                    w!("Explorer")
                },
                nil(),
            );
        }
    };
    style_controls();
    let hint = child(11, w!("STATIC"), "", 0x4080);
    SetWindowPos(
        hint,
        HWND_TOP,
        0,
        0,
        0,
        0,
        SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE,
    );
    let sort = button(12, "Sort   ▾");
    let mut mode = 0;
    let sorts = [
        ("Sort   ▾", ""),
        ("Newest first", "sort:new"),
        ("Largest first", "sort:size"),
        ("Name A–Z", "sort:name"),
    ];
    SendMessageW(list, LB_SETITEMHEIGHT, 0, 34);
    let summary = |s: Stats| {
        format!(
            "{} indexed    /    {} skipped    /    {}",
            s.entries,
            s.skipped,
            scope(&db)
                .unwrap_or_else(|_| { "Partial test index · choose Refresh to expand".into() })
        )
    };
    label(
        info,
        &stats(&db)
            .map(summary)
            .unwrap_or_else(|_| "Choose Refresh to create your local filename index.".into()),
    );
    ShowWindow(hint, SW_HIDE);
    ShowWindow(h, SW_SHOW);
    SetFocus(edit);
    SetTimer(h, 1, 250, None);
    let (send, rx) = mpsc::channel();
    let preview_result = send.clone();
    thread::spawn(move || {
        while let Ok(mut work) = preview_rx.recv() {
            while let Ok(new) = preview_rx.try_recv() {
                work = new;
            }
            let data = preview(std::path::Path::new(&work.1)).unwrap_or_else(|e| e.to_string());
            if preview_result.send(Event::Preview(work.0, data)).is_err() {
                break;
            }
        }
    });

    let (request, queries) = mpsc::channel::<(usize, String, usize)>();
    let out = send.clone();
    let latest = Arc::new(AtomicUsize::new(0));
    let current = latest.clone();
    let path = db.clone();
    let target = h as usize;
    thread::spawn(move || {
        while let Ok(mut job) = queries.recv() {
            while let Ok(new) = queries.try_recv() {
                job = new;
            }
            let start = Instant::now();
            let result = if let Some(p) = job.1.strip_prefix(char::from(1)) {
                duplicates(
                    &path,
                    std::path::Path::new(p),
                    job.2,
                    Some((current.clone(), job.0)),
                )
            } else {
                query(&path, &job.1, job.2, Some((current.clone(), job.0)))
            }
            .map_err(|e| e.to_string());
            if out
                .send(Event::Rows(job.0, result, start.elapsed()))
                .is_err()
            {
                break;
            }
            PostMessageW(target as HWND, WM_TIMER, 1, 0);
        }
    });
    let mut cancel = None::<Arc<AtomicBool>>;
    let mut closing = false;
    let mut updating = false;
    let mut ready = None::<update::Package>;
    let mut generation = 0;
    let mut offset: usize = 0;
    let mut due = Some(Instant::now());
    let mut syncing = false;
    // Let initial searches read before a large journal replay takes the write lock.
    let mut poll = Instant::now() + Duration::from_secs(2);
    let mut pending = false;
    let mut drive_changed = false;
    let mut last = Vec::new();
    ui::LIST.set(list);
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, nil(), 0, 0) > 0 {
        if ready.is_some() && !syncing && !closing && cancel.is_none() {
            let package = ready.take().unwrap();
            if ui::HOT.get() {
                UnregisterHotKey(h, 1);
            }
            match package.restart() {
                Ok(()) => break,
                Err(err) => {
                    ui::HOT.set(
                        RegisterHotKey(h, 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, VK_SPACE as u32)
                            != 0,
                    );
                    updating = false;
                    EnableWindow(updater, 1);
                    label(updater, "Retry update");
                    MessageBoxW(
                        h,
                        wide(&format!("{err:#}")).as_ptr(),
                        w!("Update could not start"),
                        MB_ICONERROR,
                    );
                }
            }
        }
        if msg.message == ACTION {
            if (50..=52).contains(&msg.wParam) {
                let id = msg.wParam;
                if TAB.get() != id {
                    ui::start_tab_fade(h, TAB.get());
                    TAB.set(id);
                    if id == 50 {
                        let q = input(edit).to_ascii_lowercase();
                        let drive = q.split_whitespace().find_map(|t| t.strip_prefix("drive:"));
                        ui::DRIVE.set(
                            60 + drives
                                .iter()
                                .position(|p| {
                                    drive.is_some_and(|d| {
                                        d.eq_ignore_ascii_case(&p.display().to_string()[..1])
                                    })
                                })
                                .map_or(0, |i| (i + 1).min(4)),
                        );
                    }
                    let ticket = watch.fetch_add(1, Ordering::Relaxed) + 1;
                    STATE.with_borrow_mut(|b| {
                        b.reset();
                        if id == 51 {
                            b.load(db.clone(), send.clone());
                        } else {
                            b.epoch += 1;
                        }
                    });
                    if id == 52 {
                        let tx = send.clone();
                        let token = watch.clone();
                        thread::spawn(move || {
                            let mut monitor = monitor::Monitor::new();
                            while token.load(Ordering::Relaxed) == ticket {
                                if tx.send(Event::System(ticket, monitor.sample())).is_err() {
                                    return;
                                }
                                PostMessageW(target as HWND, WM_TIMER, 1, 0);
                                thread::sleep(Duration::from_secs(2));
                            }
                        });
                    }
                    // Finish layout before a paint can see a new tab with the previous controls.
                    msg.wParam = 10;
                } else {
                    continue;
                }
            }
            if msg.wParam == 53 {
                let pt = board_point(msg.lParam);
                if TAB.get() == 51 && poll < Instant::now() + Duration::from_millis(900) {
                    poll = Instant::now() + Duration::from_millis(900);
                }
                if let Some(path) = STATE.with_borrow_mut(|b| b.hit(&db, &send, pt))
                    && let Err(e) = actions::reveal(&path)
                {
                    MessageBoxW(h, wide(&e.to_string()).as_ptr(), w!("Better Search"), MB_OK);
                }
                if TAB.get() == 51 && STATE.with_borrow(|b| b.transitioning()) {
                    let mut enabled = 0i32;
                    SystemParametersInfoW(
                        SPI_GETCLIENTAREAANIMATION,
                        0,
                        (&mut enabled as *mut i32).cast(),
                        0,
                    );
                    if enabled == 0 || SetTimer(h, 3, 16, None) == 0 {
                        STATE.with_borrow_mut(|b| b.stop_transition());
                    }
                }
                if TAB.get() == 52 {
                    refresh_processes(h);
                } else {
                    InvalidateRect(h, nil(), 0);
                }
                continue;
            }
            if msg.wParam == 19 && TAB.get() != 50 {
                PostMessageW(h, ACTION, 50, 0);
                PostMessageW(h, ACTION, 19, 0);
                continue;
            }

            match msg.wParam {
                54 if !updating && !closing => {
                    if cancel.is_some() {
                        MessageBoxW(
                            h,
                            w!("Finish indexing before updating."),
                            w!("Better Search"),
                            MB_OK,
                        );
                        continue;
                    }
                    updating = true;
                    EnableWindow(updater, 0);
                    label(updater, "Checking…");
                    let out = send.clone();
                    thread::spawn(move || {
                        let result = update::fetch(update::CURRENT, || {
                            let _ = out.send(Event::Downloading);
                        });
                        let _ = out.send(Event::Update(result));
                    });
                }
                99 => {
                    if syncing {
                        closing = true;
                        ShowWindow(h, SW_HIDE);
                        latest.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                    if let Some(flag) = &cancel {
                        flag.store(true, Ordering::Relaxed);
                        closing = true;
                        label(info, "Stopping indexer…");
                    } else {
                        break;
                    }
                }
                10 => {
                    let mut r = RECT::default();
                    GetClientRect(h, &mut r);
                    let (x, y) = (r.right, r.bottom);
                    if x <= 0 || y <= 0 {
                        continue;
                    }

                    let l = ui::left();
                    let search = TAB.get() == 50;
                    let expanded = l > 0;
                    let mut layout = ui::Layout::default();
                    for (i, tab) in tabs.iter().enumerate() {
                        layout.place(
                            *tab,
                            10,
                            12 + i as i32 * 43,
                            if i == 0 { 127 } else { 167 },
                            41,
                            expanded,
                        );
                    }
                    for (i, n) in roots.iter().enumerate() {
                        layout.place(*n, 10, 191 + i as i32 * 36, 167, 35, expanded);
                    }
                    layout.place(process_search, x - 349, 257, 303, 28, TAB.get() == 52);
                    layout.place(
                        scrollbar,
                        x - 49,
                        330,
                        14,
                        dashboard::capacity(y) as i32 * 32,
                        TAB.get() == 52,
                    );
                    layout.place(
                        updater,
                        10,
                        y - if TAB.get() == 51 { 46 } else { 73 },
                        166,
                        32,
                        expanded,
                    );
                    layout.place(float, if expanded { 140 } else { 12 }, 16, 37, 41, true);
                    let pw = ui::preview_width(x);
                    let width = x - l - 32 - pw;
                    let field = ui::field_left();
                    for (ctrl, a, b, w, ht) in [
                        (edit, field + 36, 27, x - field - 100, 25),
                        (clear, x - 56, 22, 35, 32),
                        (filters[0], l + 16, 68, 155, 34),
                        (filters[1], l + 174, 68, 110, 34),
                        (filters[2], l + 287, 68, 135, 34),
                        (sort, l + 425, 68, 145, 34),
                        (preview_btn, x - 154, 68, 138, 34),
                        (list, l + 16, 144, width, y - 221),
                        (hint, l + 28, 150, width - 35, 48),
                        (pane_title, x - pw + 10, 147, pw - 40, 47),
                        (pane, x - pw + 10, 200, pw - 36, y - 287),
                        (info, l + 16, y - 26, x - l - 432, 24),
                        (status, l + 16, y - 64, x - l - 365, 25),
                        (reveal, x - 330, y - 72, 136, 34),
                        (prev, x - 189, y - 72, 98, 34),
                        (next, x - 86, y - 72, 70, 34),
                        (scan, 10, y - 106, 166, 32),
                        (tools, 10, y - 40, 166, 32),
                    ] {
                        let visible = search
                            && (![pane, pane_title].contains(&ctrl) || inspecting)
                            && (ctrl != hint || HITS.with_borrow(|hits| hits.is_empty()))
                            && (expanded || ![tools, scan].contains(&ctrl));
                        layout.place(ctrl, a, b, w, ht, visible);
                    }
                    let title = if expanded { "Compact" } else { "Expand" };
                    if input(float) != title {
                        label(float, title)
                    }
                    layout.apply();
                    if TAB.get() == 52 {
                        refresh_processes(h);
                    }
                    if !search && GetFocus() != process_search {
                        SetFocus(tabs[TAB.get() - 50]);
                    } else if tabs.contains(&GetFocus()) {
                        SetFocus(edit);
                    }
                    RedrawWindow(
                        h,
                        nil(),
                        nil(),
                        RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW | RDW_NOERASE,
                    );
                }
                19 => {
                    actions::toggle_float(h, edit, &mut original);
                }
                13 => {
                    let items = [
                        "Graphite theme",
                        "Midnight theme",
                        "Sea glass theme",
                        "",
                        "Cache  1 MiB",
                        "Cache  2 MiB",
                        "Cache  4 MiB",
                        "Cache  8 MiB",
                        "",
                        "Excluded folders",
                        "Open storage explorer",
                        "Fuzzy search",
                        "Toggle rebuild compression",
                        "Rebuild live index from NTFS (UAC)",
                        "",
                        "Shortcuts",
                        "",
                        "Saved searches",
                        "Favorites",
                        "Duplicates",
                    ]
                    .map(String::from);
                    let cmd = popup(h, tools, &items);
                    match cmd {
                        18..=20 => {
                            PostMessageW(h, ACTION, [14, 15, 17][cmd - 18], 0);
                        }
                        16 => {
                            PostMessageW(h, ACTION, 9, 0);
                        }
                        14 => {
                            if MessageBoxW(
                                h,
                                w!(
                                    "Replace the live index with an elevated NTFS scan? This may include protected names. Windows will ask for elevation."
                                ),
                                w!("NTFS index"),
                                MB_OKCANCEL,
                            ) == IDOK
                            {
                                let exe = std::env::current_exe()?;
                                let r = windows_sys::Win32::UI::Shell::ShellExecuteW(
                                    h,
                                    w!("runas"),
                                    wide(&exe.to_string_lossy()).as_ptr(),
                                    w!("--mft"),
                                    std::ptr::null(),
                                    SW_SHOWNORMAL,
                                );
                                label(
                                    status,
                                    if (r as usize) > 32 {
                                        "MFT job launched"
                                    } else {
                                        "Elevation unavailable"
                                    },
                                );
                            }
                        }
                        1..=3 => {
                            ui::THEME.set(cmd - 1);
                            style_controls();
                            let _ = save_lines(&db, "theme", &[(cmd - 1).to_string()]);
                            RedrawWindow(
                                h,
                                nil(),
                                nil(),
                                RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_ERASE,
                            );
                        }
                        5..=8 => {
                            let n = 1 << (cmd - 5);
                            if save_lines(&db, "cache", &[n.to_string()]).is_ok() {
                                label(status, &format!("Read cache: {n} MiB"));
                            }
                        }
                        10 => {
                            PostMessageW(h, ACTION, 30, 0);
                        }
                        11 => {
                            PostMessageW(h, ACTION, 51, 0);
                        }
                        12 => {
                            label(edit, "~");
                            SetFocus(edit);
                            SendMessageW(edit, EM_SETSEL, 1, 1);
                        }
                        13 => {
                            let v = if lines(&db, "compression")
                                .first()
                                .is_some_and(|v| v == "off")
                            {
                                "on"
                            } else {
                                "off"
                            };
                            if save_lines(&db, "compression", &[v.into()]).is_ok() {
                                label(status, &format!("Next build compression: {v}"));
                            }
                        }
                        _ => (),
                    }
                }
                14 | 15 | 30 => {
                    let key = match msg.wParam {
                        14 => "saved",
                        15 => "favorites",
                        _ => "exclude",
                    };
                    let note = actions::library(h, tools, &db, key, edit, list)
                        .unwrap_or_else(|e| e.to_string());
                    if !note.is_empty() {
                        label(status, &note);
                    }
                }
                16 | 40 => {
                    if msg.wParam == 16 {
                        inspecting = !inspecting;
                        ui::PREVIEW.set(inspecting);
                        if inspecting && selected(list).is_none() {
                            SendMessageW(list, LB_SETCURSEL, 0, 0);
                        }
                        label(
                            preview_btn,
                            if inspecting {
                                "Hide   F3"
                            } else {
                                "Preview   F3"
                            },
                        );
                        if !inspecting {
                            label(pane, "");
                            label(pane_title, "");
                            if GetFocus() == pane {
                                SetFocus(list);
                            }
                        }
                        PostMessageW(h, ACTION, 10, 0);
                    }
                    preview_seq += 1;
                    if inspecting {
                        label(pane_title, "");
                        label(pane, "Select a file to preview up to 8 KiB.");
                        let idx = SendMessageW(list, LB_GETCURSEL, 0, 0);
                        HITS.with_borrow(|v| {
                            if let Some(hit) = v.get(idx as usize) {
                                label(
                                    pane_title,
                                    &format!(
                                        "{}\r\n{}",
                                        hit.path.rsplit('\\').next().unwrap_or(""),
                                        if hit.folder {
                                            "Folder".into()
                                        } else {
                                            ui::size(hit.bytes)
                                        }
                                    ),
                                );
                            }
                        });
                        if let Some(p) = selected(list) {
                            let _ = preview_tx.send((preview_seq, p));
                        }
                    }
                }
                17 => {
                    if let Some(p) = selected(list) {
                        if MessageBoxW(
                            h,
                            w!(
                                "Compare the selected file with same-size local files across the index? This reads file contents. Nothing is deleted."
                            ),
                            w!("Find identical files"),
                            MB_OKCANCEL,
                        ) == IDOK
                        {
                            duplicate = Some(p);
                            PostMessageW(h, ACTION, 41, 0);
                        }
                    } else {
                        label(status, "Select a file first");
                    }
                }
                12 => {
                    mode = (mode + 1) % sorts.len();
                    label(sort, sorts[mode].0);
                    InvalidateRect(sort, nil(), 1);
                    PostMessageW(h, ACTION, 1, 0);
                }
                20..=28 => {
                    ACTIVE.set(msg.wParam);
                    label(
                        filters[0],
                        &format!(
                            "{}   ▾",
                            if msg.wParam == 20 {
                                "Type"
                            } else {
                                NAV[msg.wParam - 20].0
                            }
                        ),
                    );
                    PostMessageW(h, ACTION, 1, 0);
                }
                32 => {
                    label(edit, "");
                    PostMessageW(h, ACTION, 20, 0);
                    SetFocus(edit);
                }
                33 => {
                    let opts = NAV.map(|n| n.0.to_owned());
                    let i = popup(h, filters[0], &opts);
                    if i > 0 {
                        PostMessageW(h, ACTION, 19 + i, 0);
                    }
                }
                34 | 35 => {
                    let (opts, key) = if msg.wParam == 34 {
                        (
                            ["Any size", "min:1mb", "min:100mb", "min:1gb", "max:1mb"],
                            "size",
                        )
                    } else {
                        (
                            ["Any date", "days:1", "days:7", "days:30", "days:365"],
                            "days",
                        )
                    };
                    let i = popup(h, filters[msg.wParam - 33], &opts.map(String::from));
                    if i > 0 {
                        apply_filter(edit, key, if i == 1 { "" } else { opts[i - 1] });
                    }
                }
                60..=64 => {
                    let mut i = msg.wParam - 60;
                    if i == 4 && drives.len() > 4 {
                        let choices: Vec<_> = drives[3..]
                            .iter()
                            .map(|p| p.display().to_string())
                            .collect();
                        let cmd = popup(h, roots[4], &choices);
                        if cmd == 0 {
                            continue;
                        }
                        i = cmd + 3;
                    }
                    if TAB.get() == 51 {
                        STATE.with_borrow_mut(|b| {
                            b.drive(
                                i.checked_sub(1)
                                    .and_then(|v| drives.get(v))
                                    .map(|p| p.as_path()),
                                db.clone(),
                                send.clone(),
                            )
                        });
                        continue;
                    }
                    if TAB.get() != 50 {
                        PostMessageW(h, ACTION, 50, 0);
                    }
                    let value = if i == 0 {
                        String::new()
                    } else {
                        format!("drive:{}", &drives[i - 1].display().to_string()[..1])
                    };
                    // A drive change starts a new scope, even after scrolling or previewing a row.
                    drive_changed = true;
                    apply_filter(edit, "drive", &value);
                    PostMessageW(h, WM_TIMER, 1, 0);
                }
                9 => {
                    MessageBoxW(
                        h,
                        w!(
                            "Prefix ~ for one typo. Both scan methods use the same live database.\nCtrl+Alt+Space or the top-left arrow icon switches compact mode. F3 previews.\nCtrl+D saves a search. Ctrl+B pins a result.\n\next:pdf,docx    •    type:folder    •    drive:E\npath:downloads    •    days:7    •    min:5mb    •    max:2gb\nsort:new    •    sort:name    •    sort:size\n\nExample    invoice ext:pdf days:90\n\nCtrl+F focuses search. Esc clears it. Enter opens. Ctrl+Enter reveals. Alt+Enter shows properties. Ctrl+Shift+C copies the file. Ctrl+C copies a selected path.\nSorting broad results can take longer."
                        ),
                        w!("Shortcuts"),
                        MB_OK,
                    );
                }
                1 | 3 | 4 | 41 => {
                    if msg.wParam == 1 {
                        duplicate = None;
                        let q = input(edit).to_ascii_lowercase();
                        let drive = q.split_whitespace().find_map(|t| t.strip_prefix("drive:"));
                        let choice = drives
                            .iter()
                            .position(|p| {
                                drive.is_some_and(|d| {
                                    d.trim_end_matches([':', '\\'])
                                        .eq_ignore_ascii_case(&p.display().to_string()[..1])
                                })
                            })
                            .map_or(0, |i| (i + 1).min(4));
                        ui::DRIVE.set(60 + choice);
                        for ctl in &roots {
                            InvalidateRect(*ctl, nil(), 0);
                        }
                    }
                    offset = match msg.wParam {
                        3 => offset.saturating_sub(PAGE),
                        4 => offset + PAGE,
                        _ => 0,
                    };
                    generation += 1;
                    latest.store(generation, Ordering::Relaxed);
                    pending = true;
                    due = Some(
                        Instant::now()
                            + Duration::from_millis(if msg.wParam == 1 && !drive_changed {
                                45
                            } else {
                                0
                            }),
                    );
                    SetTimer(h, 2, 50, None);
                    EnableWindow(prev, 0);
                    EnableWindow(next, 0);
                }
                2 => {
                    if let Some(flag) = &cancel {
                        flag.store(true, Ordering::Relaxed);
                        label(info, "Cancelling…");
                        continue;
                    }
                    if syncing {
                        label(info, "Finishing journal updates. Retry in a moment.");
                        continue;
                    }
                    let roots = drives.clone();
                    let question = format!(
                        "Replace the index with file and folder names on {}?\n\nThe scan may take minutes or hours. Your current index stays searchable during the scan.",
                        roots
                            .iter()
                            .map(|p| p.display().to_string())
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                    if MessageBoxW(h, wide(&question).as_ptr(), w!("Refresh"), MB_OKCANCEL) != IDOK
                    {
                        continue;
                    }
                    let flag = Arc::new(AtomicBool::new(false));
                    cancel = Some(flag.clone());
                    label(scan, "Cancel scan");
                    label(info, "Starting scan…");
                    let tx = send.clone();
                    let path = db.clone();
                    thread::spawn(move || {
                        let res = build(&path, &roots, |s| {
                            tx.send(Event::Progress(s)).is_ok() && !flag.load(Ordering::Relaxed)
                        });
                        let _ = tx.send(Event::Done(res.map_err(|e| e.to_string())));
                    });
                }
                6 | 42..=47 => {
                    let action = match msg.wParam {
                        6 => FileAction::Reveal,
                        42 => {
                            let Some(a) = shell::menu(h, list, msg.lParam) else {
                                continue;
                            };
                            a
                        }
                        43 => FileAction::Open,
                        44 => FileAction::Path,
                        45 => FileAction::Copy,
                        46 => FileAction::Delete,
                        _ => FileAction::Properties,
                    };
                    if let Some(p) = selected(list) {
                        match shell::perform(h, &p, action) {
                            Ok("Deleted") => {
                                latest.fetch_add(1, Ordering::Relaxed);
                                generation += 1;
                                pending = false;
                                due = None;
                                let idx = SendMessageW(list, LB_GETCURSEL, 0, 0) as usize;
                                let n = HITS.with_borrow_mut(|v| {
                                    v.remove(idx);
                                    v.len()
                                });
                                SendMessageW(list, LB_SETCOUNT, n, 0);
                                SendMessageW(list, LB_SETCURSEL, usize::MAX, 0);
                                PostMessageW(h, ACTION, 40, 0);
                                label(status, "Deleted · refreshing");
                                poll = Instant::now();
                            }
                            Ok("") => (),
                            Ok(note) => label(status, note),
                            Err(e) => {
                                MessageBoxW(
                                    h,
                                    wide(&e.to_string()).as_ptr(),
                                    w!("File action"),
                                    MB_ICONERROR,
                                );
                            }
                        }
                    } else {
                        label(status, "Select an item first")
                    }
                }
                _ => (),
            }
            continue;
        }
        if msg.message == WM_TIMER && msg.wParam == 5 {
            ui::tick_tab_fade(h, &tabs);
            continue;
        }
        if msg.message == WM_TIMER && msg.wParam == 4 {
            KillTimer(h, 4);
            if !updating {
                label(updater, concat!("Update  ·  ", env!("CARGO_PKG_VERSION")));
            }
            continue;
        }
        if msg.message == WM_TIMER && msg.wParam == 3 {
            let running = STATE.with_borrow_mut(|b| {
                if b.motion.is_some_and(|t| t.elapsed().as_millis() >= 190) {
                    b.motion = None;
                }
                b.tick_transition() || b.motion.is_some()
            });
            if !running {
                KillTimer(h, 3);
            }
            if TAB.get() == 51 {
                InvalidateRect(h, nil(), 0);
            }
            continue;
        }
        if msg.message == WM_TIMER {
            STATE.with_borrow_mut(|b| b.expire_hidden());
            if TAB.get() == 52 && STATE.with_borrow_mut(|b| b.icons.collect()) {
                InvalidateRect(h, nil(), 0);
            }
            if !closing
                && ready.is_none()
                && !syncing
                && cancel.is_none()
                && db.exists()
                && Instant::now() >= poll
                && (TAB.get() != 51 || !STATE.with_borrow(|b| b.loading))
            {
                syncing = true;
                let out = send.clone();
                let path = db.clone();
                thread::spawn(move || {
                    let _ = out.send(Event::Synced(sync(&path).map_err(|e| e.to_string())));
                });
            }

            if due.is_some_and(|t| Instant::now() >= t) {
                due = None;
                KillTimer(h, 2);
                if db.exists() {
                    label(
                        status,
                        if duplicate.is_some() {
                            "Comparing contents..."
                        } else {
                            "Searching..."
                        },
                    );
                    request.send((
                        generation,
                        if let Some(p) = &duplicate {
                            format!("{}{}", char::from(1), p)
                        } else {
                            format!(
                                "{} {} {}",
                                input(edit),
                                NAV[ACTIVE.get() - 20].1,
                                sorts[mode].1
                            )
                        },
                        offset,
                    ))?;
                } else {
                    label(status, "No index yet");
                    label(hint, "Start by selecting Refresh in the sidebar.");
                    if TAB.get() == 50 {
                        ShowWindow(hint, SW_SHOW);
                    }
                    EnableWindow(prev, 0);
                    EnableWindow(next, 0);
                }
            }
            for event in rx.try_iter() {
                match event {
                    Event::Downloading if !closing => label(updater, "Downloading…"),
                    Event::Update(result) if !closing => match result {
                        Ok(Some(package)) => {
                            label(
                                updater,
                                if syncing || cancel.is_some() {
                                    "Waiting…"
                                } else {
                                    "Restarting…"
                                },
                            );
                            ready = Some(package);
                            PostMessageW(h, WM_TIMER, 1, 0);
                        }
                        other => {
                            updating = false;
                            EnableWindow(updater, 1);
                            if let Err(err) = other {
                                label(updater, "Retry update");
                                MessageBoxW(
                                    h,
                                    wide(&format!(
                                        "Update failed. Your app has not changed.\n\n{err:#}"
                                    ))
                                    .as_ptr(),
                                    w!("Better Search"),
                                    MB_ICONERROR,
                                );
                            } else {
                                label(updater, "Up to date");
                                SetTimer(h, 4, 3500, None);
                            }
                        }
                    },
                    Event::System(ticket, data)
                        if ticket == watch.load(Ordering::Relaxed) && TAB.get() == 52 =>
                    {
                        STATE.with_borrow_mut(|b| b.update(data));
                        refresh_processes(h);
                    }
                    Event::Storage(epoch, result) if TAB.get() == 51 => {
                        STATE.with_borrow_mut(|b| {
                            if epoch == b.epoch {
                                b.loading = false;
                                match result {
                                    Ok(folder) => {
                                        ui::DRIVE.set(60);
                                        if let Some(i) = drives.iter().position(|p| {
                                            std::path::Path::new(&folder.path).starts_with(p)
                                        }) {
                                            ui::DRIVE.set(60 + (i + 1).min(4));
                                        }
                                        for n in &roots {
                                            InvalidateRect(*n, nil(), 0);
                                        }
                                        b.hover(POINT { x: -1, y: -1 });
                                        if b.folder.path != folder.path {
                                            let mut enabled = 1i32;
                                            SystemParametersInfoW(
                                                SPI_GETCLIENTAREAANIMATION,
                                                0,
                                                (&mut enabled as *mut i32).cast(),
                                                0,
                                            );
                                            if enabled != 0 {
                                                b.motion = Some(Instant::now());
                                                SetTimer(h, 3, 20, None);
                                            }
                                        }
                                        b.finish(folder);
                                    }
                                    Err(e) => b.error = e,
                                }
                            }
                        });
                        InvalidateRect(h, nil(), 0);
                    }

                    Event::Preview(seq, data) if seq == preview_seq => label(pane, &data),
                    Event::Synced(result) => {
                        syncing = false;
                        if closing {
                            PostQuitMessage(0);
                            continue;
                        }
                        poll = Instant::now() + Duration::from_secs(5);
                        if cancel.is_none() {
                            match result {
                                Ok(n) => {
                                    if let Ok(s) = stats(&db) {
                                        label(info, &format!("Live   •   {}", summary(s)));
                                    }
                                    if n > 0 && TAB.get() == 51 {
                                        STATE.with_borrow_mut(|b| {
                                            if !b.loading {
                                                b.load(db.clone(), send.clone())
                                            }
                                        });
                                    }
                                    if n > 0
                                        && TAB.get() == 50
                                        && duplicate.is_none()
                                        && !pending
                                        && offset == 0
                                        && mode == 0
                                        && SendMessageW(list, LB_GETTOPINDEX, 0, 0) == 0
                                        && SendMessageW(list, LB_GETCURSEL, 0, 0) < 0
                                        && !input(edit).contains("sort:")
                                    {
                                        PostMessageW(h, ACTION, 1, 0);
                                    }
                                }
                                Err(e) => label(info, &format!("Updates paused   •   {e}")),
                            }
                        }
                    }
                    Event::Progress(s) => label(
                        info,
                        &format!(
                            "Scanning   ·   {} entries   ·   {} skipped",
                            s.entries, s.skipped
                        ),
                    ),
                    Event::Done(res) => {
                        cancel = None;
                        label(scan, "Refresh");
                        if closing {
                            PostQuitMessage(0);
                        }
                        match res {
                            Ok(s) => {
                                label(info, &summary(s));
                                PostMessageW(h, ACTION, 1, 0);
                            }
                            Err(e) => label(info, &e),
                        }
                    }
                    Event::Rows(id, res, time) if id == generation => {
                        pending = false;
                        let reset_scroll = std::mem::take(&mut drive_changed);
                        if let Ok(found) = &res {
                            let same = HITS.with_borrow(|v| {
                                found.len().min(PAGE) == v.len()
                                    && found.iter().zip(v).all(|(a, b)| {
                                        a.path == b.path
                                            && a.bytes == b.bytes
                                            && a.modified == b.modified
                                            && a.folder == b.folder
                                    })
                            });
                            if !reset_scroll
                                && duplicate.is_none()
                                && same
                                && !found.is_empty()
                                && last == [offset, ACTIVE.get(), mode]
                            {
                                label(
                                    status,
                                    &format!(
                                        "{}–{}    •    {:.1} ms",
                                        offset + 1,
                                        offset + found.len().min(PAGE),
                                        time.as_secs_f64() * 1000.
                                    ),
                                );
                                EnableWindow(prev, (offset > 0) as _);
                                EnableWindow(next, (found.len() > PAGE) as _);
                                continue;
                            }
                            last = vec![offset, ACTIVE.get(), mode];
                        }
                        SendMessageW(list, WM_SETREDRAW, 0, 0);
                        let selected = if reset_scroll {
                            0
                        } else {
                            SendMessageW(list, LB_GETCURSEL, 0, 0)
                        };
                        SendMessageW(list, LB_SETCOUNT, 0, 0);
                        HITS.with_borrow_mut(|v| v.clear());
                        match res {
                            Ok(mut found) => {
                                EnableWindow(prev, (offset > 0) as _);
                                EnableWindow(next, (found.len() > PAGE) as _);
                                found.truncate(PAGE);
                                let n = found.len();
                                HITS.set(found);
                                SendMessageW(list, LB_SETCOUNT, n, 0);
                                if n > 0 && reset_scroll {
                                    SendMessageW(list, LB_SETTOPINDEX, 0, 0);
                                }
                                if n > 0 && (GetFocus() == list || inspecting) {
                                    SendMessageW(
                                        list,
                                        LB_SETCURSEL,
                                        selected.max(0).min(n as isize - 1) as _,
                                        0,
                                    );
                                }
                                label(hint, "No matches. Try a shorter name or clear a filter.");
                                ShowWindow(
                                    hint,
                                    if n == 0 && TAB.get() == 50 {
                                        SW_SHOW
                                    } else {
                                        SW_HIDE
                                    },
                                );
                                label(
                                    status,
                                    &format!(
                                        "{}    •    {:.1} ms",
                                        if n == 0 {
                                            "No matches".into()
                                        } else {
                                            format!("{}–{}", offset + 1, offset + n)
                                        },
                                        time.as_secs_f64() * 1000.
                                    ),
                                );
                            }
                            Err(e) => {
                                label(hint, &e);
                                if TAB.get() == 50 {
                                    ShowWindow(hint, SW_SHOW);
                                }
                                label(status, "Check filters");
                            }
                        }
                        SendMessageW(list, WM_SETREDRAW, 1, 0);
                        if TAB.get() != 50 {
                            ShowWindow(list, SW_HIDE);
                        }
                        InvalidateRect(list, nil(), 1);
                        InvalidateRect(h, nil(), 0);
                        if inspecting {
                            PostMessageW(h, ACTION, 40, 0);
                        }
                        if duplicate.is_some() {
                            label(
                                status,
                                &format!(
                                    "Identical files: {} on page",
                                    HITS.with_borrow(|v| v.len())
                                ),
                            );
                        }
                    }
                    _ => (),
                }
            }
            continue;
        }
        if msg.message == WM_SYSKEYDOWN && msg.hwnd == list && msg.wParam == VK_RETURN as usize {
            PostMessageW(h, ACTION, 47, 0);
            continue;
        }
        if TAB.get() == 52 {
            if msg.message == WM_MOUSEWHEEL {
                let cap = process_capacity(h);
                STATE.with_borrow_mut(|b| b.wheel((msg.wParam >> 16) as i16 as i32, cap));
                refresh_processes(h);
                continue;
            }
            if msg.message == WM_KEYDOWN {
                if msg.wParam == b'F' as usize && GetKeyState(VK_CONTROL as i32) < 0 {
                    SetFocus(process_search);
                    SendMessageW(process_search, EM_SETSEL, 0, -1);
                    continue;
                }
                let cmd = match msg.wParam as u16 {
                    VK_PRIOR => Some(SB_PAGEUP),
                    VK_NEXT => Some(SB_PAGEDOWN),
                    VK_HOME if msg.hwnd != process_search => Some(SB_TOP),
                    VK_END if msg.hwnd != process_search => Some(SB_BOTTOM),
                    _ => None,
                };
                if let Some(cmd) = cmd {
                    let cap = process_capacity(h);
                    STATE.with_borrow_mut(|b| b.scroll(cmd, 0, cap));
                    refresh_processes(h);
                    continue;
                }
            }
        }
        if msg.message == WM_KEYDOWN && TAB.get() == 51 && msg.wParam == VK_BACK as usize {
            STATE.with_borrow_mut(|b| b.back(&db, &send));
            continue;
        }
        if msg.message == WM_KEYDOWN
            && TAB.get() != 50
            && (msg.wParam == VK_ESCAPE as usize
                || (msg.wParam == 70 && GetKeyState(VK_CONTROL as i32) < 0))
        {
            PostMessageW(h, ACTION, 50, 0);
            continue;
        }
        if msg.message == WM_KEYDOWN && TAB.get() == 50 {
            if msg.hwnd == list
                && msg.wParam == VK_UP as usize
                && SendMessageW(list, LB_GETCURSEL, 0, 0) == 0
            {
                SetFocus(edit);
                continue;
            }
            match msg.wParam as u16 {
                70 if GetKeyState(VK_CONTROL as i32) < 0 => {
                    SetFocus(edit);
                    SendMessageW(edit, EM_SETSEL, 0, -1);
                    continue;
                }
                VK_F3 => {
                    PostMessageW(h, ACTION, 16, 0);
                    continue;
                }
                66 | 68 if GetKeyState(VK_CONTROL as i32) < 0 => {
                    let (key, val) = if msg.wParam == 66 {
                        ("favorites", selected(list).unwrap_or_default())
                    } else {
                        (
                            "saved",
                            format!("{} {}", input(edit), NAV[ACTIVE.get() - 20].1)
                                .trim()
                                .into(),
                        )
                    };
                    label(
                        status,
                        match toggle(&db, key, &val) {
                            Ok(true) => "Saved",
                            Ok(false) => "Removed",
                            Err(_) => "Select a result or enter a search",
                        },
                    );
                    continue;
                }
                VK_ESCAPE => {
                    if ui::COMPACT.get() {
                        PostMessageW(h, ACTION, 19, 0);
                        continue;
                    }
                    PostMessageW(h, ACTION, 20, 0);
                    SetFocus(edit);
                    label(edit, "");
                    continue;
                }
                VK_RETURN
                    if msg.hwnd == edit
                        && !pending
                        && due.is_none()
                        && !HITS.with_borrow(|v| v.is_empty()) =>
                {
                    SetFocus(list);
                    SendMessageW(list, LB_SETCURSEL, 0, 0);
                    PostMessageW(h, ACTION, 40, 0);
                    continue;
                }
                VK_DOWN if msg.hwnd == edit => {
                    SetFocus(list);
                    SendMessageW(list, LB_SETCURSEL, 0, 0);
                    PostMessageW(h, ACTION, 40, 0);
                    continue;
                }
                67 if msg.hwnd == list && GetKeyState(VK_CONTROL as i32) < 0 => {
                    PostMessageW(
                        h,
                        ACTION,
                        if GetKeyState(VK_SHIFT as i32) < 0 {
                            45
                        } else {
                            44
                        },
                        0,
                    );
                    continue;
                }
                VK_DELETE if msg.hwnd == list => {
                    PostMessageW(h, ACTION, 46, 0);
                    continue;
                }
                VK_RETURN if msg.hwnd == list => {
                    PostMessageW(
                        h,
                        ACTION,
                        if GetKeyState(VK_CONTROL as i32) < 0 {
                            6
                        } else {
                            43
                        },
                        0,
                    );
                    continue;
                }
                _ => (),
            }
        }
        if TAB.get() == 50 {
            // Wheel input belongs to the pane under the pointer. Do not move
            // keyboard focus or capture the mouse just to scroll a list.
            if msg.message == WM_MOUSEWHEEL {
                let pt = POINT {
                    x: msg.lParam as i16 as i32,
                    y: (msg.lParam >> 16) as i16 as i32,
                };
                let hovered = WindowFromPoint(pt);
                if hovered == list || hovered == pane {
                    SendMessageW(hovered, WM_MOUSEWHEEL, msg.wParam, msg.lParam);
                    continue;
                }
            }
            // A new press outside the list must not be swallowed by leftover
            // list capture. Keep drag moves and button-up on their original target.
            if msg.message == WM_LBUTTONDOWN && msg.hwnd == list && GetCapture() == list {
                let mut point = msg.pt;
                ScreenToClient(h, &mut point);
                let ctl = ChildWindowFromPointEx(h, point, CWP_SKIPDISABLED | CWP_SKIPINVISIBLE);
                if !ctl.is_null() && ctl != h && ctl != list {
                    SendMessageW(list, WM_CANCELMODE, 0, 0);
                    if GetCapture() == list {
                        ReleaseCapture();
                    }
                    MapWindowPoints(h, ctl, &mut point, 1);
                    msg.hwnd = ctl;
                    msg.lParam = ((point.y as isize) << 16) | point.x as u16 as isize;
                }
            }
        }
        if IsDialogMessageW(h, &msg) == 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    watch.fetch_add(1, Ordering::Relaxed);
    UnregisterHotKey(h, 1);
    DestroyWindow(h);
    DeleteObject(font);
    Ok(())
}
