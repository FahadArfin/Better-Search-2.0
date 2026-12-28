#![windows_subsystem = "windows"]
#![allow(unsafe_op_in_unsafe_fn)]
use better_search::*;
mod ui;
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
        WM_CLOSE => {
            PostMessageW(h, ACTION, 99, 0);
            0
        }

        WM_PAINT => {
            ui::paint(h);
            0
        }
        WM_MEASUREITEM => {
            (*(l as *mut MEASUREITEMSTRUCT)).itemHeight = 58;
            1
        }
        WM_DRAWITEM => {
            ui::draw(&*(l as *const DRAWITEMSTRUCT));
            1
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
            let dc = w as HDC;
            SetTextColor(
                dc,
                if msg == WM_CTLCOLOREDIT {
                    0x382314
                } else {
                    0x846f5d
                },
            );
            SetBkColor(dc, 0xffffff);
            GetStockObject(WHITE_BRUSH) as _
        }
        WM_COMMAND => {
            let id = w & 65535;
            if id == 8 && w >> 16 == LBN_DBLCLK as usize {
                PostMessageW(h, ACTION, 6, 0);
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
            (*(l as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: 950, y: 690 };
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
    Progress(Stats),
    Done(Result<Stats, String>),
    Synced(Result<usize, String>),
    Rows(usize, Result<Vec<Hit>, String>, Duration),
}
unsafe fn run() -> anyhow::Result<()> {
    let db = database()?;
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
        1120,
        760,
        nil(),
        nil(),
        instance,
        nil(),
    );
    anyhow::ensure!(!h.is_null(), "Could not create window");
    let font = CreateFontW(-17, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, w!("Segoe UI"));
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
        w!("Search names or try  ext:pdf  min:1mb…") as _,
    );
    SendMessageW(edit, EM_SETMARGINS, 3, 0x80008);
    let drives: Vec<PathBuf> = (b'A'..=b'Z')
        .map(|d| format!("{}:\\", d as char))
        .filter(|d| GetDriveTypeW(wide(d).as_ptr()) == 3)
        .map(Into::into)
        .collect();

    let button = |id, t: &str| child(id, w!("BUTTON"), t, WS_TABSTOP | BS_OWNERDRAW as u32);
    let scan = button(2, "Index fixed drives");
    let prev = button(3, "Previous");
    let next = button(4, "Next");
    let reveal = button(6, "Show in Explorer");
    let help = button(9, "Filter guide");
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
    SendMessageW(list, LB_SETITEMHEIGHT, 0, 58);
    let summary = |s: Stats| {
        format!(
            "{} indexed    /    {} skipped    /    {}",
            s.entries,
            s.skipped,
            scope(&db).unwrap_or_else(|_| {
                "Partial test index · choose Index fixed drives to expand".into()
            })
        )
    };
    label(
        info,
        &stats(&db).map(summary).unwrap_or_else(|_| {
            "Choose Index fixed drives to create your local filename index.".into()
        }),
    );
    ShowWindow(hint, SW_HIDE);
    ShowWindow(h, SW_SHOW);
    SetFocus(edit);
    SetTimer(h, 1, 250, None);
    let (send, rx) = mpsc::channel();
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
            let result = query(&path, &job.1, job.2, Some((current.clone(), job.0)))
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
            match msg.wParam {
                99 => {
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
                    for (ctrl, a, b, width, height) in [
                        (edit, 282, 37, x - 470, 28),
                        (help, x - 149, 29, 123, 40),
                        (info, 238, 88, x - 400, 26),
                        (sort, x - 149, 84, 123, 34),
                        (list, 232, 159, x - 250, y - 226),
                        (hint, 252, 198, x - 290, 34),
                        (status, 236, y - 44, x - 635, 28),
                        (reveal, x - 389, y - 51, 162, 38),
                        (prev, x - 216, y - 51, 101, 38),
                        (next, x - 105, y - 51, 80, 38),
                        (scan, 14, y - 86, 182, 44),
                    ] {
                        MoveWindow(ctrl, a, b, width, height, 1);
                    }
                    for (i, n) in nav.iter().enumerate() {
                        MoveWindow(*n, 14, 118 + i as i32 * 44, 182, 40, 1);
                    }
                    InvalidateRect(h, nil(), 1);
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
                            "Combine a name with filters separated by spaces.\n\next:pdf,docx    •    type:folder    •    drive:E\npath:downloads    •    days:7    •    min:5mb    •    max:2gb\nsort:new    •    sort:name    •    sort:size\n\nExample    invoice ext:pdf days:90\n\nCtrl+F focuses search. Esc clears it. Enter shows the item. Ctrl+C copies a selected path.\nSorting broad results can take longer."
                        ),
                        w!("Filter guide"),
                        MB_OK,
                    );
                }
                1 | 3 | 4 => {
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
                    if MessageBoxW(
                        h,
                        wide(&question).as_ptr(),
                        w!("Index fixed drives"),
                        MB_OKCANCEL,
                    ) != IDOK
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
                6 => {
                    let idx = SendMessageW(list, LB_GETCURSEL, 0, 0);
                    if let Some(p) =
                        HITS.with_borrow(|v| v.get(idx as usize).map(|a| a.path.clone()))
                    {
                        if !std::path::Path::new(&p).exists()
                            || std::process::Command::new(
                                std::env::var_os("WINDIR")
                                    .map(PathBuf::from)
                                    .unwrap_or_default()
                                    .join("explorer.exe"),
                            )
                            .arg(format!("/select,{p}"))
                            .spawn()
                            .is_err()
                        {
                            label(status, "Unavailable. Refresh the index.");
                        }
                    } else {
                        label(status, "Select a result first.");
                    }
                }
                _ => (),
            }
            continue;
        }
        if msg.message == WM_TIMER {
            if !syncing && cancel.is_none() && db.exists() && Instant::now() >= poll {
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
                    label(status, "Searching…");
                    request.send((
                        generation,
                        format!(
                            "{} {} {}",
                            input(edit),
                            NAV[ACTIVE.get() - 20].1,
                            sorts[mode].1
                        ),
                        offset,
                    ))?;
                } else {
                    label(status, "No index yet");
                    label(
                        hint,
                        "Start by selecting Index fixed drives in the sidebar.",
                    );
                    ShowWindow(hint, SW_SHOW);
                    EnableWindow(prev, 0);
                    EnableWindow(next, 0);
                }
            }
            for event in rx.try_iter() {
                match event {
                    Event::Synced(result) => {
                        syncing = false;
                        poll = Instant::now() + Duration::from_secs(5);
                        if cancel.is_none() {
                            match result {
                                Ok(n) => {
                                    if let Ok(s) = stats(&db) {
                                        label(info, &format!("Live   •   {}", summary(s)));
                                    }
                                    if n > 0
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
                        label(scan, "Index fixed drives");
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
                            if same && !found.is_empty() && last == [offset, ACTIVE.get(), mode] {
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
                                ShowWindow(hint, if n == 0 { SW_SHOW } else { SW_HIDE });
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
                                ShowWindow(hint, SW_SHOW);
                                label(status, "Check filters");
                            }
                        }
                        SendMessageW(list, WM_SETREDRAW, 1, 0);
                        InvalidateRect(list, nil(), 1);
                    }
                    _ => (),
                }
            }
            continue;
        }
        if msg.message == WM_KEYDOWN {
            match msg.wParam as u16 {
                70 if GetKeyState(VK_CONTROL as i32) < 0 => {
                    SetFocus(edit);
                    SendMessageW(edit, EM_SETSEL, 0, -1);
                    continue;
                }
                VK_ESCAPE => {
                    SetFocus(edit);
                    label(edit, "");
                    continue;
                }
                VK_DOWN if msg.hwnd == edit => {
                    SetFocus(list);
                    SendMessageW(list, LB_SETCURSEL, 0, 0);
                    continue;
                }
                67 if msg.hwnd == list && GetKeyState(VK_CONTROL as i32) < 0 => {
                    let idx = SendMessageW(list, LB_GETCURSEL, 0, 0);
                    if let Some(p) =
                        HITS.with_borrow(|v| v.get(idx as usize).map(|a| a.path.clone()))
                    {
                        let helper = CreateWindowExW(
                            0,
                            w!("EDIT"),
                            wide(&p).as_ptr(),
                            WS_CHILD | ES_AUTOHSCROLL as u32,
                            0,
                            0,
                            1,
                            1,
                            h,
                            nil(),
                            instance,
                            nil(),
                        );
                        if !helper.is_null() {
                            SendMessageW(helper, EM_SETSEL, 0, -1);
                            SendMessageW(helper, WM_COPY, 0, 0);
                            DestroyWindow(helper);
                            label(status, "Path copied");
                        }
                    }
                    continue;
                }
                VK_RETURN if msg.hwnd == list => {
                    PostMessageW(h, ACTION, 6, 0);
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
    DestroyWindow(h);
    DeleteObject(font);
    Ok(())
}
