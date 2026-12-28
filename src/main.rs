#![windows_subsystem = "windows"]
#![allow(unsafe_op_in_unsafe_fn)]
use better_search::*;
mod actions;
mod activity;
mod shell;
use shell::FileAction;
mod context_menu;
mod dashboard;
mod icons;
mod monitor;
mod overlay;
mod results;
mod tasks;
mod video;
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
use ui::{HITS, NAV};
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
    if GetDlgCtrlID(h) == 7 {
        ShowWindow(
            h,
            if s.is_empty() || TAB.get() != 50 {
                SW_HIDE
            } else {
                SW_SHOWNA
            },
        );
        if !s.is_empty() {
            SetTimer(GetParent(h), 6, 3500, None);
        }
    }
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
        WM_LBUTTONDBLCLK if ui::VIDEO.get() => {
            let mut bounds = RECT::default();
            GetClientRect(h, &mut bounds);
            let pw = ui::preview_width(bounds.right);
            let area = ui::rect(
                bounds.right - pw + 10,
                162,
                pw - 40,
                ui::video_height(pw - 40, bounds.bottom),
            );
            if PtInRect(
                &area,
                POINT {
                    x: l as i16 as i32,
                    y: (l >> 16) as i16 as i32,
                },
            ) != 0
            {
                PostMessageW(h, ACTION, 97, 0);
            }
            0
        }
        WM_CONTEXTMENU if TAB.get() == 52 && w as HWND == h && l != -1 => {
            let point = POINT {
                x: l as i16 as i32,
                y: (l >> 16) as i16 as i32,
            };
            let mut pt = point;
            ScreenToClient(h, &mut pt);
            pt.x -= ui::left();
            pt.y += 48;
            if let Some(target) = STATE.with_borrow(|b| b.task(pt)) {
                if let Err(e) = tasks::menu(h, point, target) {
                    MessageBoxW(
                        h,
                        wide(&format!("{e:#}")).as_ptr(),
                        w!("Process action"),
                        MB_OK | MB_ICONWARNING,
                    );
                }
                InvalidateRect(h, nil(), 0);
            }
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
        WM_MENUCHAR => {
            context_menu::mnemonic(w as u16).unwrap_or_else(|| DefWindowProcW(h, msg, w, l))
        }
        WM_MEASUREITEM if (*(l as *const MEASUREITEMSTRUCT)).CtlType == ODT_MENU => {
            context_menu::measure(&mut *(l as *mut MEASUREITEMSTRUCT));
            1
        }
        WM_DRAWITEM if (*(l as *const DRAWITEMSTRUCT)).CtlType == ODT_MENU => {
            context_menu::draw(&*(l as *const DRAWITEMSTRUCT));
            1
        }
        WM_MEASUREITEM => {
            (*(l as *mut MEASUREITEMSTRUCT)).itemHeight = 34;
            1
        }
        WM_DRAWITEM => {
            ui::draw(&*(l as *const DRAWITEMSTRUCT));
            1
        }

        WM_NOTIFY
            if matches!(w, 93 | 94) && l != 0 && (*(l as *const NMHDR)).code == NM_CUSTOMDRAW =>
        {
            ui::slider(&*(l as *const NMCUSTOMDRAW))
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let dc = w as HDC;
            let [base, panel, fg, muted, _, _, _, _] = ui::colors();
            let id = GetDlgCtrlID(l as HWND);
            let bg = if matches!(id, 1 | 8 | 11 | 18 | 31 | 32 | 92) {
                panel
            } else {
                base
            };
            SetTextColor(dc, ui::rgb(if id == 5 || id == 7 { muted } else { fg }));
            SetBkColor(dc, ui::rgb(bg));
            SetDCBrushColor(dc, ui::rgb(bg));
            GetStockObject(DC_BRUSH) as _
        }
        WM_VSCROLL if TAB.get() == 51 && l != 0 && GetDlgCtrlID(l as HWND) == 57 => {
            let mut info = SCROLLINFO {
                cbSize: size_of::<SCROLLINFO>() as u32,
                fMask: SIF_TRACKPOS,
                ..Default::default()
            };
            GetScrollInfo(l as HWND, SB_CTL, &mut info);
            PostMessageW(h, ACTION, 57 + ((w & 65535) << 8), info.nTrackPos as isize);
            0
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
        WM_HSCROLL if l != 0 && matches!(GetDlgCtrlID(l as HWND), 93 | 94) => {
            let id = GetDlgCtrlID(l as HWND);
            if id == 94 || w & 65535 != TB_THUMBTRACK as usize {
                PostMessageW(
                    h,
                    ACTION,
                    id as usize,
                    SendMessageW(l as HWND, WM_USER, 0, 0),
                );
            }
            0
        }
        WM_COMMAND => {
            let id = w & 65535;
            if id == 90 && w >> 16 == STN_DBLCLK as usize {
                PostMessageW(h, ACTION, 97, 0);
            } else if id == 55 && w >> 16 == EN_CHANGE as usize {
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
            (*(l as *mut MINMAXINFO)).ptMinTrackSize = if ui::COMPACT.get() || ui::left() < 188 {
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
    Reorder(usize, Result<std::collections::HashMap<i64, usize>, String>),
    Tree(usize, Result<Vec<storage::Rows>, String>),
    Storage(usize, Result<storage::Folder, String>),
    System(usize, monitor::Sample),
    Progress(Stats),
    Done(Result<Stats, String>),
    RebuildPrompt(LiveIndex, Vec<PathBuf>, &'static str),
    Deferred(LiveIndex),
    Synced(LiveIndex, Result<usize, String>),
    Preview(usize, Content),
    Playback(usize, Result<video::State, String>),
    Rows(usize, Result<Vec<Hit>, String>, usize),
}
unsafe fn fixed_drives() -> Vec<PathBuf> {
    (b'A'..=b'Z')
        .map(|d| format!("{}:\\", d as char))
        .filter(|d| GetDriveTypeW(wide(d).as_ptr()) == 3)
        .map(Into::into)
        .collect()
}
fn scoped(text: &str, drive: &str) -> String {
    let text = text.trim();
    if text.is_empty()
        || drive.is_empty()
        || text.split_whitespace().any(|t| {
            t.split_once(':')
                .is_some_and(|(k, _)| k.eq_ignore_ascii_case("drive"))
        })
    {
        text.to_owned()
    } else {
        format!("{text} {drive}")
    }
}
#[test]
fn empty_scope_has_no_results() {
    assert_eq!(scoped("   ", "drive:C"), "");
    assert_eq!(scoped("hello", "drive:C"), "hello drive:C");
    assert_eq!(scoped("Drive:E hello", "drive:C"), "Drive:E hello");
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
    let Some(_desktop) = activity::desktop(&db)? else {
        let existing = FindWindowW(w!("BetterSearchDesktop"), nil());
        if !existing.is_null() {
            if IsIconic(existing) != 0 {
                ShowWindow(existing, SW_RESTORE);
            }
            SetForegroundWindow(existing);
        }
        return Ok(());
    };
    let mut activity = activity::Activity::new(&db);
    let mut live = LiveIndex::default();
    let mut manual = false;
    let mut queued_refresh = None;
    STATE.with_borrow_mut(|b| {
        b.logical = lines(&db, "storageSize")
            .first()
            .is_some_and(|v| v == "logical")
    });
    ui::THEME.set(
        lines(&db, "theme")
            .first()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
    );
    let instance = GetModuleHandleW(nil());
    InitCommonControls();
    let class = WNDCLASSW {
        style: CS_DBLCLKS,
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
    let tree_bar = child(57, w!("SCROLLBAR"), "", SBS_VERT as u32);
    ShowWindow(tree_bar, SW_HIDE);
    let scrollbar = child(56, w!("SCROLLBAR"), "", SBS_VERT as u32);
    let edit = child(1, w!("EDIT"), "", WS_TABSTOP | ES_AUTOHSCROLL as u32);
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
    let tools = button(13, "Settings");
    let preview_btn = button(16, "Preview");
    let pane = child(
        18,
        w!("EDIT"),
        "",
        WS_VSCROLL | ES_READONLY as u32 | ES_MULTILINE as u32,
    );
    ShowWindow(pane, SW_HIDE);
    let mut inspecting = false;
    InitCommonControlsEx(&INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_BAR_CLASSES,
    });
    let screen = child(
        90,
        w!("STATIC"),
        "",
        0x104, /* SS_BLACKRECT | SS_NOTIFY */
    );
    let play = button(91, "Play");
    let clock = child(92, w!("STATIC"), "", 0x280);
    let seek = child(93, TRACKBAR_CLASSW, "", TBS_NOTICKS | WS_TABSTOP);
    let volume = child(94, TRACKBAR_CLASSW, "", TBS_NOTICKS | WS_TABSTOP);
    let sound = button(95, "Mute");
    let theater = button(96, "Expand video");
    let mut audible = 60;
    let mut player: Option<video::Session> = None;
    let controls = [screen, play, clock, seek, volume, sound, theater];
    for ctl in controls {
        ShowWindow(ctl, SW_HIDE);
    }
    let mut overlay = overlay::Overlay::new(h, screen, &controls[1..])?;
    SendMessageW(seek, TBM_SETRANGEMAX, 1, 1000);
    SendMessageW(volume, TBM_SETRANGEMAX, 1, 100);
    SendMessageW(volume, TBM_SETPOS, 1, 60);
    let pane_title = child(31, w!("STATIC"), "", 0x80 | 0x4000 | 0x200);
    let title_font = CreateFontW(
        -17,
        0,
        0,
        0,
        600,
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
    SendMessageW(pane_title, WM_SETFONT, title_font as _, 1);
    let clear = button(32, "×");
    let filter = button(33, "Filters  ▾");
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
    let mut compact = actions::Compact::default();
    let mut preview_seq = 0usize;
    let (preview_tx, preview_rx) = mpsc::channel::<(usize, String)>();
    let mut duplicate = None::<String>;
    let float = button(19, "Compact");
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
        for ctl in [pane, list, scrollbar, tree_bar] {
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
    SendMessageW(list, LB_SETITEMHEIGHT, 0, 34);
    ShowWindow(hint, SW_HIDE);
    ShowWindow(status, SW_HIDE);
    ShowWindow(h, SW_SHOW);
    SetFocus(edit);
    SetTimer(h, 1, 250, None);
    let (send, rx) = mpsc::channel();
    let preview_result = send.clone();
    let preview_window = h as usize;
    thread::spawn(move || {
        use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
        let initialized = RoInitialize(RO_INIT_MULTITHREADED).is_ok();
        while let Ok(mut work) = preview_rx.recv() {
            thread::sleep(Duration::from_millis(65));
            while let Ok(new) = preview_rx.try_recv() {
                work = new;
            }
            let data = preview(std::path::Path::new(&work.1))
                .unwrap_or_else(|e| Content::Text(format!("Preview unavailable\r\n\r\n{e}")));
            if preview_result.send(Event::Preview(work.0, data)).is_err() {
                break;
            }
            PostMessageW(preview_window as HWND, WM_TIMER, 1, 0);
        }
        if initialized {
            RoUninitialize();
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
            if out.send(Event::Rows(job.0, result, job.2)).is_err() {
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
    let mut due = None::<Instant>;
    let mut current_query = String::new();
    let mut blocked = None;
    let mut syncing = false;
    // Let initial searches read before a large journal replay takes the write lock.
    let mut poll = Instant::now() + Duration::from_secs(2);
    let mut probe = Instant::now() + Duration::from_secs(60);
    let mut check_pressure = false;
    let mut pending = false;
    let mut drive_changed = false;
    let mut drive_scope = String::new();

    ui::LIST.set(list);
    let refresh_tree = || {
        use dashboard::tree::{BAR_TOP, capacity};
        let mut r = RECT::default();
        GetClientRect(h, &mut r);
        let cap = capacity(r.bottom);
        let info = if TAB.get() == 51 {
            STATE.with_borrow_mut(|b| b.tree_update(h, cap, &db, &send))
        } else {
            None
        };
        if let Some(info) = info {
            SetScrollInfo(tree_bar, SB_CTL, &info, 1);
            SetWindowPos(
                tree_bar,
                HWND_TOP,
                r.right - 45,
                BAR_TOP,
                14,
                cap as i32 * 26,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        } else {
            ShowWindow(tree_bar, SW_HIDE);
        }
        InvalidateRect(h, nil(), 0);
    };
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, nil(), 0, 0) > 0 {
        if overlay.handle(&msg, player.is_some()) {
            continue;
        }
        if msg.message == WM_KEYDOWN && ui::VIDEO.get() {
            let full = overlay.fullscreen();
            if msg.wParam == VK_ESCAPE as usize && full {
                overlay.toggle();
                continue;
            }
            if msg.wParam == VK_SPACE as usize
                && (full || msg.hwnd == list || controls.contains(&msg.hwnd))
                && GetKeyState(VK_CONTROL as i32) >= 0
                && GetKeyState(VK_MENU as i32) >= 0
            {
                if msg.lParam & (1 << 30) == 0 {
                    PostMessageW(h, ACTION, 91, 0);
                }
                continue;
            }
            if full
                && !matches!(
                    msg.wParam as u16,
                    VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END
                )
            {
                continue;
            }
        }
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
                    if id != 50 {
                        overlay.reset();
                        player = None;
                        ui::VIDEO.set(false);
                        ui::IMAGE.set(None);
                        preview_seq += 1;
                    } else if inspecting {
                        PostMessageW(h, ACTION, 40, 0);
                    }
                    if id == 50 {
                        let q = scoped(&input(edit), &drive_scope).to_ascii_lowercase();
                        let drive = q
                            .split_whitespace()
                            .find_map(|t| t.strip_prefix("drive:"))
                            .or_else(|| drive_scope.strip_prefix("drive:"));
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
                                if IsIconic(target as HWND) != 0 {
                                    thread::sleep(Duration::from_secs(2));
                                    continue;
                                }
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
            if msg.wParam & 255 == 57 && TAB.get() == 51 {
                let mut rect = RECT::default();
                GetClientRect(h, &mut rect);
                STATE.with_borrow_mut(|b| {
                    b.tree_scroll(
                        (msg.wParam >> 8) as i32,
                        msg.lParam as usize,
                        dashboard::tree::capacity(rect.bottom),
                    )
                });
                refresh_tree();
                continue;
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
                    refresh_tree();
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
                        label(status, "Stopping indexer…");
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
                        layout.place(*tab, l - 178, 64 + i as i32 * 43, 167, 41, expanded);
                    }
                    for (i, n) in roots.iter().enumerate() {
                        layout.place(*n, l - 178, 243 + i as i32 * 36, 167, 35, expanded);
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
                    layout.place(updater, l - 178, y - 73, 166, 32, expanded);
                    layout.place(
                        float,
                        10 + l * 135 / 188,
                        10 + (188 - l) * 8 / 188,
                        37,
                        41,
                        true,
                    );
                    let pw = ui::preview_width(x);
                    let video = search && inspecting && ui::VIDEO.get();
                    let vx = x - pw + 10;
                    let vw = pw - 40;
                    let vh = ui::video_height(vw, y);
                    let full = overlay.fullscreen();
                    let mut area = ui::rect(vx, 162, vw, vh);
                    if full {
                        GetClientRect(GetParent(screen), &mut area);
                    } else {
                        layout.place(screen, vx, 162, vw, vh, video && player.is_some());
                    }
                    let width = x - l - 32 - pw;
                    let field = ui::field_left();
                    for (ctrl, a, b, w, ht) in [
                        (edit, field + 36, 27, x - field - 302, 25),
                        (clear, x - 258, 22, 35, 32),
                        (filter, x - 209, 18, 91, 40),
                        (preview_btn, x - 110, 18, 94, 40),
                        (list, l + 16, 108, width, y - 124),
                        (hint, l + 28, 114, width - 35, 48),
                        (pane_title, x - pw + 12, 88, pw - 44, 24),
                        (pane, x - pw + 12, 162, pw - 42, y - 192),
                        (status, x - 406, y - 32, 390, 29),
                        (scan, l - 178, y - 106, 166, 32),
                        (tools, l - 178, y - 40, 166, 32),
                    ] {
                        let visible = search
                            && (![pane, pane_title].contains(&ctrl) || inspecting)
                            && (ctrl != pane || (!video && ui::IMAGE.with_borrow(Option::is_none)))
                            && (ctrl != hint
                                || (!input(hint).is_empty()
                                    && HITS.with_borrow(|hits| hits.count == 0)))
                            && (ctrl != status || !input(status).is_empty())
                            && (expanded || ![tools, scan].contains(&ctrl));
                        layout.place(
                            ctrl,
                            a,
                            b,
                            w,
                            ht,
                            visible || (ctrl == tools && expanded && TAB.get() == 51),
                        );
                    }
                    let title = if expanded { "Compact" } else { "Expand" };
                    if input(float) != title {
                        label(float, title)
                    }
                    layout.apply();
                    if TAB.get() == 51 {
                        refresh_tree();
                    } else {
                        ShowWindow(tree_bar, SW_HIDE);
                    }
                    if full {
                        SetWindowPos(
                            screen,
                            HWND_TOP,
                            0,
                            0,
                            area.right,
                            area.bottom,
                            SWP_NOACTIVATE | SWP_SHOWWINDOW,
                        );
                    }

                    if let Some(session) = &player {
                        session.send(video::Command::Resize);
                    }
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
                    overlay.place(area, video);
                }
                91 | 97 if ui::VIDEO.get() && inspecting && TAB.get() == 50 => {
                    if msg.wParam == 97 && player.is_some() {
                        compact.frame(h, true);
                        overlay.toggle();
                        continue;
                    }
                    if let Some(session) = &player {
                        overlay.reveal();
                        session.send(video::Command::Toggle);
                    } else if let Some(path) = selected(list) {
                        overlay.reveal();
                        SetFocus(list);
                        label(play, "Wait");
                        EnableWindow(play, 0);
                        let level = SendMessageW(volume, WM_USER, 0, 0) as u32;
                        player = Some(video::Session::start(
                            path,
                            preview_seq,
                            screen,
                            h,
                            send.clone(),
                            level,
                        ));
                        ui::IMAGE.set(None);
                        if msg.wParam == 97 {
                            compact.frame(h, true);
                            overlay.toggle();
                        } else {
                            PostMessageW(h, ACTION, 10, 0);
                        }
                    }
                }
                96 if overlay.fullscreen() => overlay.toggle(),
                96 if ui::VIDEO.get() => {
                    let large = !ui::THEATER.get();
                    ui::THEATER.set(large);
                    label(
                        theater,
                        if large {
                            "Shrink video"
                        } else {
                            "Expand video"
                        },
                    );
                    PostMessageW(h, ACTION, 10, 0);
                }
                95 => {
                    let level = SendMessageW(volume, WM_USER, 0, 0);
                    let next = if level == 0 {
                        audible
                    } else {
                        audible = level;
                        0
                    };
                    SendMessageW(volume, TBM_SETPOS, 1, next);
                    PostMessageW(h, ACTION, 94, next);
                }
                93 | 94 => {
                    if msg.wParam == 94 {
                        label(sound, if msg.lParam == 0 { "Unmute" } else { "Mute" });
                    }
                    if let Some(session) = &player {
                        session.send(if msg.wParam == 93 {
                            video::Command::Seek(msg.lParam as u32)
                        } else {
                            video::Command::Volume(msg.lParam as u32)
                        });
                    }
                }
                19 => {
                    if overlay.fullscreen() {
                        overlay.toggle();
                    }
                    compact.toggle(h, edit);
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
                    let cmd = actions::settings(
                        h,
                        tools,
                        if TAB.get() == 51 { &[] } else { &items },
                        STATE.with_borrow(|b| b.logical),
                        activity.quiet,
                    );
                    match cmd {
                        24 => {
                            let quiet = !activity.quiet;
                            match save_lines(
                                &db,
                                "ssd",
                                &[if quiet { "on".into() } else { "off".into() }],
                            ) {
                                Ok(()) => {
                                    activity.quiet = quiet;
                                    poll = Instant::now() + activity.interval();
                                    label(
                                        status,
                                        if quiet {
                                            "SSD-friendly mode on"
                                        } else {
                                            "SSD-friendly mode off"
                                        },
                                    );
                                }
                                Err(e) => {
                                    MessageBoxW(
                                        h,
                                        wide(&e.to_string()).as_ptr(),
                                        w!("SSD-friendly mode"),
                                        MB_ICONERROR,
                                    );
                                }
                            }
                        }
                        25 => {
                            MessageBoxW(
                                h,
                                wide(&activity.describe(poll, syncing)).as_ptr(),
                                w!("Read / write activity"),
                                MB_OK,
                            );
                        }
                        26 => {
                            PostMessageW(h, ACTION, 2, 1);
                        }
                        22 | 23 => {
                            if let Err(e) =
                                STATE.with_borrow_mut(|b| b.set_size_mode(cmd == 23, &db, &send))
                            {
                                MessageBoxW(
                                    h,
                                    wide(&e.to_string()).as_ptr(),
                                    w!("Storage settings"),
                                    MB_ICONERROR,
                                );
                            }
                            InvalidateRect(h, nil(), 0);
                        }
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
                    let note = actions::library(h, tools, &db, key, edit, list, &mut drive_scope)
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
                        label(preview_btn, if inspecting { "Hide" } else { "Preview" });
                        if !inspecting {
                            label(pane, "");
                            label(pane_title, "");
                            if GetFocus() == pane {
                                SetFocus(list);
                            }
                        }
                        PostMessageW(h, ACTION, 10, 0);
                    }
                    overlay.reset();
                    player = None;
                    if ui::VIDEO.replace(false) {
                        PostMessageW(h, ACTION, 10, 0);
                        for ctl in controls {
                            ShowWindow(ctl, SW_HIDE);
                        }
                    }
                    preview_seq += 1;
                    ui::IMAGE.set(None);
                    ui::DETAILS.set(String::new());
                    InvalidateRect(h, nil(), 0);
                    if inspecting {
                        label(pane_title, "");
                        label(pane, "Select a file to preview.");
                        if TAB.get() == 50 {
                            ShowWindow(pane, SW_SHOWNA);
                        }
                        let idx = SendMessageW(list, LB_GETCURSEL, 0, 0);
                        HITS.with_borrow(|v| {
                            if let Some(hit) = v.get(idx as usize) {
                                label(pane_title, hit.path.rsplit('\\').next().unwrap_or(""));
                                ui::DETAILS.set(format!(
                                    "Modified {}    ·    {}",
                                    ui::date(hit.modified),
                                    if hit.folder {
                                        "Folder".into()
                                    } else {
                                        ui::size(hit.bytes)
                                    }
                                ));
                                if hit.folder {
                                    label(pane, "Folder");
                                } else {
                                    label(pane, "Loading…");
                                    let _ = preview_tx.send((preview_seq, hit.path.clone()));
                                }
                            }
                        });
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
                32 => {
                    label(edit, "");
                    SetFocus(edit);
                }
                33 => {
                    let menu = ["Type…", "Size…", "Modified…", "Sort…"].map(String::from);
                    let (key, opts) = match popup(h, filter, &menu) {
                        1 => ("type", NAV.iter().map(|v| (v.0, v.1)).collect::<Vec<_>>()),
                        2 => (
                            "size",
                            vec![
                                ("Any size", ""),
                                ("At least 1 MiB", "min:1mb"),
                                ("At least 100 MiB", "min:100mb"),
                                ("At least 1 GiB", "min:1gb"),
                                ("Under 1 MiB", "max:1mb"),
                            ],
                        ),
                        3 => (
                            "days",
                            vec![
                                ("Any date", ""),
                                ("Today", "days:1"),
                                ("Last week", "days:7"),
                                ("Last month", "days:30"),
                                ("Last year", "days:365"),
                            ],
                        ),
                        4 => (
                            "sort",
                            vec![
                                ("Default", ""),
                                ("Newest first", "sort:new"),
                                ("Largest first", "sort:size"),
                                ("Name A–Z", "sort:name"),
                            ],
                        ),
                        _ => continue,
                    };
                    let labels = opts.iter().map(|v| v.0.to_string()).collect::<Vec<_>>();
                    let i = popup(h, filter, &labels);
                    if i > 0 {
                        apply_filter(edit, key, opts[i - 1].1);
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
                    drive_scope = value;
                    if input(edit)
                        .to_ascii_lowercase()
                        .split_whitespace()
                        .any(|v| v.starts_with("drive:"))
                    {
                        apply_filter(edit, "drive", "");
                    } else {
                        SetFocus(edit);
                        PostMessageW(h, ACTION, 1, 0);
                    }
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
                1 | 41 => {
                    if msg.wParam == 1 {
                        duplicate = None;
                        let q = scoped(&input(edit), &drive_scope).to_ascii_lowercase();
                        let drive = q
                            .split_whitespace()
                            .find_map(|t| t.strip_prefix("drive:"))
                            .or_else(|| drive_scope.strip_prefix("drive:"));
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
                    generation += 1;
                    latest.store(generation, Ordering::Relaxed);
                    let query = if let Some(path) = &duplicate {
                        format!("{}{}", char::from(1), path)
                    } else {
                        scoped(&input(edit), &drive_scope)
                    };
                    let immediate = std::mem::take(&mut drive_changed);
                    current_query = query.trim().to_owned();
                    blocked = None;
                    due = None;
                    KillTimer(h, 2);
                    pending = false;
                    HITS.set(results::Results::default());
                    SendMessageW(list, LB_SETCOUNT, 0, 0);
                    SendMessageW(list, LB_SETCURSEL, usize::MAX, 0);
                    ShowWindow(hint, SW_HIDE);
                    label(hint, "");
                    label(status, "");
                    overlay.reset();
                    player = None;
                    if ui::VIDEO.replace(false) {
                        PostMessageW(h, ACTION, 10, 0);
                        for ctl in controls {
                            ShowWindow(ctl, SW_HIDE);
                        }
                    }
                    preview_seq += 1;
                    ui::IMAGE.set(None);
                    ui::DETAILS.set(String::new());
                    InvalidateRect(h, nil(), 0);
                    label(pane_title, "");
                    label(pane, "");
                    if !current_query.is_empty() {
                        pending = true;
                        due = Some(
                            Instant::now()
                                + Duration::from_millis(if msg.wParam == 1 && !immediate {
                                    45
                                } else {
                                    0
                                }),
                        );
                        SetTimer(h, 2, 50, None);
                    }
                }
                2 => {
                    if let Some(flag) = &cancel {
                        flag.store(true, Ordering::Relaxed);
                        label(status, "Cancelling…");
                        continue;
                    }
                    if syncing {
                        queued_refresh = Some(msg.lParam);
                        label(status, "Refresh queued");
                        continue;
                    }
                    syncing = true;
                    manual = true;
                    label(status, "Checking index coverage...");
                    let path = db.clone();
                    let out = send.clone();
                    let mut worker = std::mem::take(&mut live);
                    let force = msg.lParam == 1;
                    thread::spawn(move || {
                        let roots = fixed_drives();
                        let decision = if force {
                            Ok(Some("Full rebuild requested."))
                        } else {
                            worker.rebuild_reason(&path, &roots)
                        };
                        let event = match decision {
                            Ok(Some(reason)) => Event::RebuildPrompt(worker, roots, reason),
                            Ok(None) => {
                                let result = worker.sync(&path).map_err(|e| e.to_string());
                                Event::Synced(worker, result)
                            }
                            Err(e) => {
                                worker.changed = 0;
                                Event::Synced(worker, Err(e.to_string()))
                            }
                        };
                        let _ = out.send(event);
                    });
                }
                6 | 42..=47 => {
                    if input(edit).trim().is_empty()
                        || (duplicate.is_none()
                            && scoped(&input(edit), &drive_scope) != current_query)
                    {
                        continue;
                    }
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
                                HITS.set(results::Results::default());
                                SendMessageW(list, LB_SETCOUNT, 0, 0);
                                current_query.clear();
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
        if msg.message == WM_TIMER && msg.wParam == 7 {
            compact.frame(h, false);
            continue;
        }
        if msg.message == WM_TIMER && msg.wParam == 6 {
            KillTimer(h, 6);
            label(status, "");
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
            // A header-only check avoids opening SQLite during long quiet intervals.
            let probe_only = Instant::now() < poll;
            if !closing
                && ready.is_none()
                && !syncing
                && cancel.is_none()
                && (!probe_only || (check_pressure && Instant::now() >= probe))
                && db.exists()
                && (TAB.get() != 51 || !STATE.with_borrow(|b| b.loading))
            {
                syncing = true;
                let out = send.clone();
                let path = db.clone();
                let mut worker = std::mem::take(&mut live);
                thread::spawn(move || {
                    if probe_only && !worker.journal_pressure() {
                        let _ = out.send(Event::Deferred(worker));
                        return;
                    }
                    let result = worker.sync(&path).map_err(|e| e.to_string());
                    let _ = out.send(Event::Synced(worker, result));
                });
            }

            if due.is_some_and(|t| Instant::now() >= t) {
                due = None;
                KillTimer(h, 2);
                if db.exists() {
                    if duplicate.is_some() {
                        label(status, "Comparing contents…");
                    }
                    request.send((generation, current_query.clone(), 0))?;
                } else {
                    label(status, "No index yet");
                    label(hint, "Start by selecting Refresh in the sidebar.");
                    if TAB.get() == 50 {
                        ShowWindow(hint, SW_SHOW);
                    }
                    pending = false;
                }
            }
            ui::FETCH_POSTED.set(false);
            if TAB.get() == 50 && icons::collect_files() {
                InvalidateRect(list, nil(), 0);
            }
            if TAB.get() == 50 && !pending && !current_query.is_empty() {
                let top = SendMessageW(list, LB_GETTOPINDEX, 0, 0).max(0) as usize;
                let mut bounds = RECT::default();
                GetClientRect(list, &mut bounds);
                let needed = HITS
                    .with_borrow(|v| v.needed(top, (bounds.bottom.max(1) as usize).div_ceil(34)));
                if let Some(base) = needed
                    && blocked != Some(base)
                {
                    pending = true;
                    request.send((generation, current_query.clone(), base))?;
                }
                if needed != blocked {
                    blocked = None;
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
                    Event::Reorder(epoch, result) if TAB.get() == 51 => {
                        STATE.with_borrow_mut(|b| b.reorder(epoch, result));
                        refresh_tree();
                    }
                    Event::Tree(epoch, result) if TAB.get() == 51 => {
                        STATE.with_borrow_mut(|b| b.tree_finish(epoch, result));
                        refresh_tree();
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
                        refresh_tree();
                    }

                    Event::Playback(seq, state) if seq == preview_seq && player.is_some() => {
                        match state {
                            Ok(state) => {
                                let title = if state.playing { "Pause" } else { "Play" };
                                if input(play) != title {
                                    label(play, title);
                                }
                                EnableWindow(play, 1);
                                EnableWindow(seek, 1);
                                if GetCapture() != seek {
                                    SendMessageW(seek, TBM_SETPOS, 1, state.position as isize);
                                }
                                let mut bounds = RECT::default();
                                GetClientRect(clock, &mut bounds);
                                let time = if bounds.right < 130 && state.time.len() > 11 {
                                    state
                                        .time
                                        .split_once(" / ")
                                        .map_or(state.time.as_str(), |t| t.0)
                                } else {
                                    &state.time
                                };
                                if input(clock) != time {
                                    label(clock, time);
                                }
                            }
                            Err(err) => {
                                overlay.reset();
                                player = None;
                                ui::VIDEO.set(false);
                                label(pane, &err);
                                PostMessageW(h, ACTION, 10, 0);
                            }
                        }
                    }
                    Event::Preview(seq, data)
                        if seq == preview_seq && inspecting && TAB.get() == 50 =>
                    {
                        match data {
                            Content::Video(poster) => {
                                ui::THEATER.set(false);
                                label(theater, "Expand video");
                                ui::VIDEO.set(true);
                                ui::IMAGE.set(poster.map(|p| *p));
                                label(play, "Play");
                                EnableWindow(play, 1);
                                EnableWindow(seek, 0);
                                SendMessageW(seek, TBM_SETPOS, 1, 0);
                                label(clock, "0:00");
                                PostMessageW(h, ACTION, 10, 0);
                            }
                            Content::Text(text) => {
                                label(pane, &text);
                                SendMessageW(pane, EM_SETSEL, 0, 0);
                                SendMessageW(pane, EM_SCROLLCARET, 0, 0);
                            }
                            picture => {
                                ui::IMAGE.set(Some(picture));
                                ShowWindow(pane, SW_HIDE);
                            }
                        }
                        InvalidateRect(h, nil(), 0);
                    }
                    Event::RebuildPrompt(worker, roots, reason) => {
                        live = worker;
                        syncing = false;
                        manual = false;
                        queued_refresh = None;
                        if closing {
                            PostQuitMessage(0);
                            continue;
                        }
                        if ready.is_some() {
                            continue;
                        }
                        label(status, "");
                        let question = format!(
                            "{reason}\n\nReplace the index with file and folder names on {}?\n\nThe scan may take minutes or hours. Your current index stays searchable during the scan.",
                            roots
                                .iter()
                                .map(|p| p.display().to_string())
                                .collect::<Vec<_>>()
                                .join(", ")
                        );
                        if MessageBoxW(h, wide(&question).as_ptr(), w!("Refresh"), MB_OKCANCEL)
                            != IDOK
                        {
                            continue;
                        }
                        let flag = Arc::new(AtomicBool::new(false));
                        cancel = Some(flag.clone());
                        label(scan, "Cancel scan");
                        label(status, "Starting scan…");
                        let tx = send.clone();
                        let path = db.clone();
                        thread::spawn(move || {
                            let res = build(&path, &roots, |s| {
                                tx.send(Event::Progress(s)).is_ok() && !flag.load(Ordering::Relaxed)
                            });
                            let _ = tx.send(Event::Done(res.map_err(|e| e.to_string())));
                        });
                    }
                    Event::Deferred(worker) => {
                        live = worker;
                        syncing = false;
                        probe = Instant::now() + Duration::from_secs(60);
                        if closing {
                            PostQuitMessage(0);
                        } else if let Some(action) = queued_refresh.take() {
                            PostMessageW(h, ACTION, 2, action);
                        }
                    }
                    Event::Synced(worker, result) => {
                        live = worker;
                        syncing = false;
                        if closing {
                            PostQuitMessage(0);
                            continue;
                        }
                        poll = Instant::now() + activity.record(&result, &live);
                        probe = Instant::now() + Duration::from_secs(60);
                        check_pressure = result.is_ok() && poll > probe;
                        if let Some(action) = queued_refresh.take() {
                            PostMessageW(h, ACTION, 2, action);
                        }
                        if std::mem::take(&mut manual)
                            && let Ok(n) = &result
                        {
                            let message = if !input(edit).trim().is_empty() {
                                format!(
                                    "Index refreshed ({n} changed folders). Repeat search for latest results."
                                )
                            } else {
                                format!("Index refreshed: {n} changed folders")
                            };
                            label(status, &message);
                        }
                        if cancel.is_none() {
                            if let Err(e) = result {
                                label(status, &format!("Journal update issue: {e}"));
                            }
                            let n = live.changed;
                            if n > 0 && TAB.get() == 51 {
                                STATE.with_borrow_mut(|b| {
                                    if !b.loading && !b.browsing_tree() {
                                        b.load(db.clone(), send.clone())
                                    }
                                });
                            }
                            if n > 0
                                && TAB.get() == 50
                                && duplicate.is_none()
                                && !pending
                                && !input(edit).trim().is_empty()
                                && SendMessageW(list, LB_GETTOPINDEX, 0, 0) == 0
                                && SendMessageW(list, LB_GETCURSEL, 0, 0) < 0
                                && !input(edit).contains("sort:")
                            {
                                generation += 1;
                                latest.store(generation, Ordering::Relaxed);
                                current_query = scoped(&input(edit), &drive_scope);
                                pending = true;
                                request.send((generation, current_query.clone(), 0))?;
                            }
                        }
                    }
                    Event::Progress(s) => label(
                        status,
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
                                poll = Instant::now();
                                label(
                                    status,
                                    &format!("{} indexed · {} skipped", s.entries, s.skipped),
                                );
                                PostMessageW(h, ACTION, 1, 0);
                            }
                            Err(e) => label(status, &e),
                        }
                    }
                    Event::Rows(id, res, base) if id == generation => {
                        pending = false;
                        match res {
                            Ok(rows) => {
                                let top = SendMessageW(list, LB_GETTOPINDEX, 0, 0).max(0) as usize;
                                let selected = SendMessageW(list, LB_GETCURSEL, 0, 0);
                                let old = SendMessageW(list, LB_GETCOUNT, 0, 0) as usize;
                                // Don't replace the target of a selection made while a
                                // live refresh was running. A cache miss still needs loading.
                                if base == 0
                                    && old > 0
                                    && (selected >= 0 || top != 0)
                                    && HITS.with_borrow(|v| v.get(0).is_some())
                                {
                                    continue;
                                }
                                let n = HITS.with_borrow_mut(|v| {
                                    if base == 0 && old > 0 && v.get(0).is_some() {
                                        v.invalidate_tail();
                                    }
                                    v.insert(base, rows, top);
                                    v.count
                                });
                                if n != old {
                                    SendMessageW(list, LB_SETCOUNT, n, 0);
                                    let sel = if old == 0
                                        && n > 0
                                        && (inspecting || GetFocus() == list)
                                    {
                                        0
                                    } else {
                                        selected
                                    };
                                    if sel >= 0 && (sel as usize) < n {
                                        SendMessageW(list, LB_SETCURSEL, sel as usize, 0);
                                    }
                                    if n > 0 {
                                        SendMessageW(list, LB_SETTOPINDEX, top.min(n - 1), 0);
                                    }
                                }
                                if n == 0 {
                                    label(
                                        hint,
                                        "No matches. Try a shorter name or clear a filter.",
                                    );
                                } else {
                                    label(hint, "");
                                }
                                ShowWindow(
                                    hint,
                                    if n == 0 && TAB.get() == 50 {
                                        SW_SHOWNA
                                    } else {
                                        SW_HIDE
                                    },
                                );
                                if duplicate.is_some() {
                                    label(status, "Identical files");
                                }
                                if inspecting
                                    && (old == 0
                                        || (selected >= 0
                                            && (selected as usize) / PAGE == base / PAGE))
                                {
                                    PostMessageW(h, ACTION, 40, 0);
                                }
                            }
                            Err(e) => {
                                blocked = Some(base);
                                if HITS.with_borrow(|v| v.count == 0) {
                                    label(hint, &e);
                                    if TAB.get() == 50 {
                                        ShowWindow(hint, SW_SHOWNA);
                                    }
                                } else {
                                    label(status, &e);
                                }
                            }
                        }
                        InvalidateRect(list, nil(), 0);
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
        if TAB.get() == 51 && matches!(msg.message, WM_MOUSEWHEEL | WM_KEYDOWN) {
            let mut r = RECT::default();
            GetClientRect(h, &mut r);
            let cap = dashboard::tree::capacity(r.bottom);
            if msg.message == WM_MOUSEWHEEL {
                STATE.with_borrow_mut(|b| b.tree_wheel((msg.wParam >> 16) as i16 as i32, cap));
                refresh_tree();
                continue;
            }
            let cmd = match msg.wParam as u16 {
                VK_UP => Some(SB_LINEUP),
                VK_DOWN => Some(SB_LINEDOWN),
                VK_PRIOR => Some(SB_PAGEUP),
                VK_NEXT => Some(SB_PAGEDOWN),
                VK_HOME => Some(SB_TOP),
                VK_END => Some(SB_BOTTOM),
                _ => None,
            };
            if let Some(cmd) = cmd {
                STATE.with_borrow_mut(|b| b.tree_scroll(cmd, 0, cap));
                refresh_tree();
                continue;
            }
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
                        ("saved", scoped(&input(edit), &drive_scope))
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
                    SetFocus(edit);
                    label(edit, "");
                    continue;
                }
                VK_RETURN
                    if msg.hwnd == edit
                        && !pending
                        && due.is_none()
                        && HITS.with_borrow(|v| v.get(0).is_some()) =>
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
        if overlay.fullscreen() || IsDialogMessageW(h, &msg) == 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    STATE.with_borrow_mut(|b| b.pauses = tasks::Pauses::default());
    drop(player);
    watch.fetch_add(1, Ordering::Relaxed);
    UnregisterHotKey(h, 1);
    DestroyWindow(h);
    DeleteObject(title_font);
    DeleteObject(font);
    Ok(())
}
