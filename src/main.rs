#![windows_subsystem = "windows"]
#![allow(unsafe_op_in_unsafe_fn)]
use better_search::*;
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
        WM_COMMAND => {
            if l != 0 && ((w & 65535) != 1 || w >> 16 == EN_CHANGE as usize) {
                PostMessageW(h, ACTION, w & 65535, 0);
            }
            0
        }
        WM_NOTIFY if (*(l as *const NMHDR)).code == NM_DBLCLK => {
            PostMessageW(h, ACTION, 6, 0);
            0
        }
        WM_SIZE => {
            PostMessageW(h, ACTION, 10, 0);
            0
        }
        WM_GETMINMAXINFO => {
            (*(l as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: 660, y: 390 };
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
    Rows(usize, Result<Vec<String>, String>, Duration),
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
        990,
        650,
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
            WS_CHILD | WS_VISIBLE | style,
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
    let edit = child(
        1,
        w!("EDIT"),
        "",
        WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32,
    );
    SendMessageW(
        edit,
        EM_SETCUEBANNER,
        1,
        w!("Search file and folder names…") as _,
    );
    SendMessageW(edit, EM_SETMARGINS, 3, 0x80008);
    let drives: Vec<PathBuf> = (b'A'..=b'Z')
        .map(|d| format!("{}:\\", d as char))
        .filter(|d| GetDriveTypeW(wide(d).as_ptr()) == 3)
        .map(Into::into)
        .collect();
    let scan = child(2, w!("BUTTON"), "Index fixed drives", WS_TABSTOP);
    let prev = child(3, w!("BUTTON"), "Previous", WS_TABSTOP);
    let next = child(4, w!("BUTTON"), "Next", WS_TABSTOP);
    let info = child(5, w!("STATIC"), "", 0x4080);
    let reveal = child(6, w!("BUTTON"), "Show in Explorer", WS_TABSTOP);
    let status = child(7, w!("STATIC"), "", 0);
    let list = child(
        8,
        w!("SysListView32"),
        "",
        WS_TABSTOP | WS_BORDER | LVS_REPORT | LVS_SINGLESEL | LVS_SHOWSELALWAYS | LVS_NOSORTHEADER,
    );
    SendMessageW(
        list,
        LVM_SETEXTENDEDLISTVIEWSTYLE,
        0,
        (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER | LVS_EX_LABELTIP) as _,
    );
    for (i, title) in ["Name", "Folder"].iter().enumerate() {
        let mut name = wide(title);
        let col = LVCOLUMNW {
            mask: LVCF_TEXT | LVCF_WIDTH,
            cx: 300,
            pszText: name.as_mut_ptr(),
            ..Default::default()
        };
        SendMessageW(list, LVM_INSERTCOLUMNW, i, &col as *const _ as _);
    }
    let summary = |s: Stats| {
        format!(
            "{} indexed   ·   {} skipped   ·   {}",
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
    ShowWindow(h, SW_SHOW);
    SetFocus(edit);
    SetTimer(h, 1, 50, None);
    let (send, rx) = mpsc::channel();
    let (request, queries) = mpsc::channel::<(usize, String, usize)>();
    let out = send.clone();
    let path = db.clone();
    thread::spawn(move || {
        while let Ok(mut job) = queries.recv() {
            while let Ok(new) = queries.try_recv() {
                job = new;
            }
            let start = Instant::now();
            let result = search(&path, &job.1, job.2).map_err(|e| e.to_string());
            if out
                .send(Event::Rows(job.0, result, start.elapsed()))
                .is_err()
            {
                break;
            }
        }
    });
    let mut cancel = None::<Arc<AtomicBool>>;
    let mut closing = false;
    let mut generation = 0;
    let mut offset: usize = 0;
    let mut due = Some(Instant::now());
    let mut rows = Vec::<String>::new();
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
                        (edit, 18, 18, x - 216, 34),
                        (scan, x - 186, 18, 168, 34),
                        (info, 18, 64, x - 36, 24),
                        (list, 18, 94, x - 36, y - 156),
                        (status, 18, y - 43, x - 415, 25),
                        (reveal, x - 383, y - 49, 157, 34),
                        (prev, x - 214, y - 49, 96, 34),
                        (next, x - 110, y - 49, 92, 34),
                    ] {
                        MoveWindow(ctrl, a, b, width, height, 1);
                    }
                    SendMessageW(list, LVM_SETCOLUMNWIDTH, 0, (x / 3) as _);
                    SendMessageW(list, LVM_SETCOLUMNWIDTH, 1, (x - x / 3 - 60) as _);
                }
                1 | 3 | 4 => {
                    offset = match msg.wParam {
                        3 => offset.saturating_sub(PAGE),
                        4 => offset + PAGE,
                        _ => 0,
                    };
                    generation += 1;
                    due = Some(
                        Instant::now()
                            + Duration::from_millis(if msg.wParam == 1 { 120 } else { 0 }),
                    );
                    EnableWindow(prev, 0);
                    EnableWindow(next, 0);
                }
                2 => {
                    if let Some(flag) = &cancel {
                        flag.store(true, Ordering::Relaxed);
                        label(info, "Cancelling…");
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
                    let idx = SendMessageW(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as _);
                    if let Some(p) = rows.get(idx as usize) {
                        if !std::path::Path::new(p).exists()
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
            if due.is_some_and(|t| Instant::now() >= t) {
                due = None;
                if db.exists() {
                    label(status, "Searching…");
                    request.send((generation, input(edit), offset))?;
                } else {
                    label(status, "No index yet");
                    EnableWindow(prev, 0);
                    EnableWindow(next, 0);
                }
            }
            for event in rx.try_iter() {
                match event {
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
                        SendMessageW(list, WM_SETREDRAW, 0, 0);
                        SendMessageW(list, LVM_DELETEALLITEMS, 0, 0);
                        rows.clear();
                        match res {
                            Ok(found) => {
                                rows = found;
                                EnableWindow(prev, (offset > 0) as _);
                                EnableWindow(next, (rows.len() > PAGE) as _);
                                rows.truncate(PAGE);
                                for (i, p) in rows.iter().enumerate() {
                                    let (dir, name) = p.rsplit_once('\\').unwrap_or(("", p));
                                    for (j, val) in [name, dir].iter().enumerate() {
                                        let mut text = wide(val);
                                        let item = LVITEMW {
                                            mask: LVIF_TEXT,
                                            iItem: i as _,
                                            iSubItem: j as _,
                                            pszText: text.as_mut_ptr(),
                                            ..Default::default()
                                        };
                                        SendMessageW(
                                            list,
                                            if j == 0 {
                                                LVM_INSERTITEMW
                                            } else {
                                                LVM_SETITEMW
                                            },
                                            0,
                                            &item as *const _ as _,
                                        );
                                    }
                                }
                                label(
                                    status,
                                    &format!(
                                        "{}   ·   {:.1} ms",
                                        if rows.is_empty() {
                                            "No matches".into()
                                        } else {
                                            format!("{}–{}", offset + 1, offset + rows.len())
                                        },
                                        time.as_secs_f64() * 1000.
                                    ),
                                );
                            }
                            Err(e) => label(status, &e),
                        }
                        SendMessageW(list, WM_SETREDRAW, 1, 0);
                        InvalidateRect(list, nil(), 1);
                    }
                    _ => (),
                }
            }
            continue;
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
