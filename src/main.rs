#![windows_subsystem = "windows"]
#![allow(unsafe_op_in_unsafe_fn)]
use better_search::*;
mod actions;
mod shell;
use shell::FileAction;
mod dashboard;
mod monitor;
use dashboard::{STATE, TAB};
mod ui;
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
const ACTION: u32 = WM_APP + 1;
unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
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
            let bg = if matches!(id, 1 | 8 | 11 | 18) {
                panel
            } else {
                base
            };
            SetTextColor(dc, ui::rgb(if id == 5 || id == 7 { muted } else { fg }));
            SetBkColor(dc, ui::rgb(bg));
            SetDCBrushColor(dc, ui::rgb(bg));
            GetStockObject(DC_BRUSH) as _
        }
        WM_COMMAND => {
            let id = w & 65535;
            if id == 8 && w >> 16 == LBN_SELCHANGE as usize {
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
                POINT { x: 760, y: 320 }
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
        hbrBackground: (COLOR_WINDOW + 1) as _,
        lpszClassName: w!("BetterSearchDesktop"),
        ..Default::default()
    };
    RegisterClassW(&class);
    let h = CreateWindowExW(
        0,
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
    let backdrop = 3i32;
    windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(
        h,
        38,
        (&backdrop as *const i32).cast(),
        4,
    );
    ui::HOT.set(RegisterHotKey(h, 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, VK_SPACE as u32) != 0);
    let font = CreateFontW(-16, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, w!("Segoe UI"));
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
    let scan = button(2, "Index drives");
    let prev = button(3, "Previous");
    let next = button(4, "Next");
    let reveal = button(6, "Reveal path");
    let help = button(9, "Syntax");
    let tools = button(13, "Tools / config");
    let saved = button(14, "Saved searches");
    let fav = button(15, "Favorites");
    let preview_btn = button(16, "Preview  F3");
    let dup = button(17, "Duplicates");
    let pane = child(
        18,
        w!("EDIT"),
        "",
        WS_VSCROLL | WS_HSCROLL | ES_READONLY as u32 | ES_MULTILINE as u32 | ES_AUTOHSCROLL as u32,
    );
    ShowWindow(pane, SW_HIDE);
    let mut inspecting = false;
    let mut original = RECT::default();
    let mut preview_seq = 0usize;
    let (preview_tx, preview_rx) = mpsc::channel::<(usize, String)>();
    let mut duplicate = None::<String>;
    let float = button(19, "Compact");
    let nav: Vec<_> = NAV
        .iter()
        .enumerate()
        .map(|(i, v)| button(20 + i, v.0))
        .collect();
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
    let sort = button(12, "Sort: default");
    let mut mode = 0;
    let sorts = [
        ("Sort: default", ""),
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
            scope(&db).unwrap_or_else(|_| {
                "Partial test index · choose Index drives to expand".into()
            })
        )
    };
    label(
        info,
        &stats(&db)
            .map(summary)
            .unwrap_or_else(|_| "Choose Index drives to create your local filename index.".into()),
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
    let mut generation = 0;
    let mut offset: usize = 0;
    let mut due = Some(Instant::now());
    let mut syncing = false;
    let mut poll = Instant::now();
    let mut pending = false;
    let mut last = Vec::new();
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, nil(), 0, 0) > 0 {
        if msg.message == ACTION {
            if (50..=52).contains(&msg.wParam) {
                let id = msg.wParam;
                if TAB.get() != id {
                    TAB.set(id);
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
                                thread::sleep(Duration::from_secs(2));
                            }
                        });
                    }
                    for tab in tabs {
                        InvalidateRect(tab, nil(), 0);
                    }
                    PostMessageW(h, ACTION, 10, 0);
                }
                continue;
            }
            if msg.wParam == 53 {
                let pt = POINT {
                    x: (msg.lParam & 65535) as i32,
                    y: ((msg.lParam >> 16) & 65535) as i32,
                };
                if let Some(path) = STATE.with_borrow_mut(|b| b.hit(&db, &send, pt))
                    && let Err(e) = actions::reveal(&path)
                {
                    MessageBoxW(h, wide(&e.to_string()).as_ptr(), w!("Better Search"), MB_OK);
                }
                InvalidateRect(h, nil(), 0);
                continue;
            }
            if msg.wParam == 19 && TAB.get() != 50 {
                PostMessageW(h, ACTION, 50, 0);
                PostMessageW(h, ACTION, 19, 0);
                continue;
            }

            match msg.wParam {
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

                    let l = ui::left();
                    let t = ui::head();
                    for (i, n) in tabs.iter().enumerate() {
                        MoveWindow(*n, 231 + i as i32 * 116, 10, 114, 38, 1);
                        ShowWindow(*n, if t > 0 { SW_SHOW } else { SW_HIDE });
                    }
                    let search = TAB.get() == 50;
                    for ctl in [
                        edit,
                        help,
                        float,
                        info,
                        sort,
                        list,
                        pane,
                        hint,
                        status,
                        reveal,
                        prev,
                        next,
                        tools,
                        saved,
                        fav,
                        scan,
                        preview_btn,
                        dup,
                    ]
                    .into_iter()
                    .chain(nav.iter().copied())
                    {
                        let visible = search
                            && (ctl != pane || inspecting)
                            && (ctl != hint || HITS.with_borrow(|hits| hits.is_empty()))
                            && (l > 0
                                || ![tools, saved, fav, scan, preview_btn, dup].contains(&ctl)
                                    && !nav.contains(&ctl));
                        ShowWindow(ctl, if visible { SW_SHOW } else { SW_HIDE });
                    }
                    if !search {
                        SetFocus(tabs[TAB.get() - 50]);
                        InvalidateRect(h, nil(), 0);
                        continue;
                    }
                    let ph = if inspecting { (y / 3).min(175) } else { 0 };
                    for (ctrl, a, b, width, height) in [
                        (edit, l + 54, t + 23, x - l - 360, 26),
                        (help, x - 281, t + 15, 111, 40),
                        (float, x - 160, t + 15, 145, 40),
                        (info, l + 19, t + 68, x - l - 189, 26),
                        (sort, x - 157, t + 62, 142, 32),
                        (list, l + 12, t + 133, x - l - 24, y - t - 190 - ph),
                        (pane, l + 12, y - 54 - ph, x - l - 24, ph),
                        (hint, l + 24, t + 141, x - l - 70, 29),
                        (status, l + 18, y - 37, x - l - 380, 25),
                        (reveal, x - 341, y - 45, 151, 36),
                        (prev, x - 182, y - 45, 92, 36),
                        (next, x - 82, y - 45, 69, 36),
                        (tools, 8, t + 432, 155, 35),
                        (saved, 8, t + 360, 155, 35),
                        (fav, 8, t + 396, 155, 35),
                        (scan, 8, y - 49, 155, 38),
                        (preview_btn, 8, t + 468, 155, 35),
                        (dup, 8, t + 504, 155, 35),
                    ] {
                        MoveWindow(ctrl, a, b, width, height, 1);
                    }
                    for (i, n) in nav.iter().enumerate() {
                        MoveWindow(*n, 8, t + 41 + i as i32 * 32, 155, 32, 1);
                    }
                    if tabs.contains(&GetFocus()) {
                        SetFocus(edit);
                    }
                    label(float, if l > 0 { "Compact" } else { "Expand" });
                    InvalidateRect(h, nil(), 1);
                }
                19 => {
                    actions::toggle_float(h, edit, &mut original);
                }
                13 => {
                    let items = [
                        "Frost theme",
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
                    ]
                    .map(String::from);
                    let cmd = popup(h, tools, &items);
                    match cmd {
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
                    let (key, anchor) = match msg.wParam {
                        14 => ("saved", saved),
                        15 => ("favorites", fav),
                        _ => ("exclude", tools),
                    };
                    let note = actions::library(h, anchor, &db, key, edit, list)
                        .unwrap_or_else(|e| e.to_string());
                    if !note.is_empty() {
                        label(status, &note);
                    }
                }
                16 | 40 => {
                    if msg.wParam == 16 {
                        inspecting = !inspecting;
                        ShowWindow(pane, if inspecting { SW_SHOW } else { SW_HIDE });
                        PostMessageW(h, ACTION, 10, 0);
                    }
                    preview_seq += 1;
                    if inspecting {
                        label(pane, "Select a local file to preview the first 8 KiB.");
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
                    for n in &nav {
                        InvalidateRect(*n, nil(), 1);
                    }
                    PostMessageW(h, ACTION, 1, 0);
                }
                9 => {
                    MessageBoxW(
                        h,
                        w!(
                            "Prefix ~ for one typo. Both scan methods use the same live database.\nCtrl+Alt+Space switches to compact mode. F3 previews.\nCtrl+D saves a search. Ctrl+B pins a result.\n\next:pdf,docx    •    type:folder    •    drive:E\npath:downloads    •    days:7    •    min:5mb    •    max:2gb\nsort:new    •    sort:name    •    sort:size\n\nExample    invoice ext:pdf days:90\n\nCtrl+F focuses search. Esc clears it. Enter opens. Ctrl+Enter reveals. Alt+Enter shows properties. Ctrl+Shift+C copies the file. Ctrl+C copies a selected path.\nSorting broad results can take longer."
                        ),
                        w!("Filter guide"),
                        MB_OK,
                    );
                }
                1 | 3 | 4 | 41 => {
                    if msg.wParam == 1 {
                        duplicate = None;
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
                            + Duration::from_millis(if msg.wParam == 1 { 45 } else { 0 }),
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
                    if MessageBoxW(h, wide(&question).as_ptr(), w!("Index drives"), MB_OKCANCEL)
                        != IDOK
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
        if msg.message == WM_TIMER {
            if !closing && !syncing && cancel.is_none() && db.exists() && Instant::now() >= poll {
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
                if db.exists() || input(edit).starts_with("mft:") {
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
                        } else if input(edit).starts_with("mft:") {
                            input(edit)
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
                    label(hint, "Start by selecting Index drives in the sidebar.");
                    if TAB.get() == 50 {
                        ShowWindow(hint, SW_SHOW);
                    }
                    EnableWindow(prev, 0);
                    EnableWindow(next, 0);
                }
            }
            for event in rx.try_iter() {
                match event {
                    Event::System(ticket, data)
                        if ticket == watch.load(Ordering::Relaxed) && TAB.get() == 52 =>
                    {
                        STATE.with_borrow_mut(|b| b.update(data));
                        InvalidateRect(h, nil(), 0);
                    }
                    Event::Storage(epoch, result) if TAB.get() == 51 => {
                        STATE.with_borrow_mut(|b| {
                            if epoch == b.epoch {
                                match result {
                                    Ok(folder) => {
                                        b.folder = folder;
                                        b.error.clear();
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
                                        STATE.with_borrow_mut(|b| b.load(db.clone(), send.clone()));
                                    }
                                    if n > 0
                                        && TAB.get() == 50
                                        && duplicate.is_none()
                                        && !input(edit).starts_with("mft:")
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
                        label(scan, "Index drives");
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
                            if duplicate.is_none()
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
                        let selected = SendMessageW(list, LB_GETCURSEL, 0, 0);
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
                                if n > 0 && GetFocus() == list {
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
        if msg.message == WM_KEYDOWN
            && TAB.get() != 50
            && (msg.wParam == VK_ESCAPE as usize
                || (msg.wParam == 70 && GetKeyState(VK_CONTROL as i32) < 0))
        {
            PostMessageW(h, ACTION, 50, 0);
            continue;
        }
        if msg.message == WM_KEYDOWN && TAB.get() == 50 {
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
                    PostMessageW(h, ACTION, 1, 0);
                    SetFocus(edit);
                    label(edit, "");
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
