use super::*;
use std::cell::{Cell, RefCell};
thread_local! {
 pub static ACTIVE:Cell<usize>=const{Cell::new(20)};
 pub static HITS:RefCell<Vec<Hit>>=const{RefCell::new(Vec::new())};
}
pub const NAV: [(&str, &str, &str); 9] = [
    ("Everything", "", ""),
    ("Files", "type:file", ""),
    ("Folders", "type:folder", ""),
    ("Documents", "type:document", ""),
    ("Images", "type:image", ""),
    ("Video", "type:video", ""),
    ("Audio", "type:audio", ""),
    ("Code", "type:code", ""),
    ("Archives", "type:archive", ""),
];

thread_local! {
 pub static COMPACT:Cell<bool>=const{Cell::new(false)};
 pub static THEME:Cell<usize>=const{Cell::new(0)};
 pub static HOT:Cell<bool>=const{Cell::new(false)};
}
pub fn left() -> i32 {
    if COMPACT.get() { 0 } else { 172 }
}
pub fn colors() -> [u32; 8] {
    match THEME.get() {
        1 => [
            0xfafafa, 0xe8ecf0, 0x18212c, 0x526273, 0x1451b5, 0xcfe0fc, 0xd5dce3, 0xffffff,
        ],
        2 => [
            0x07150f, 0x0e2118, 0xbddfcf, 0x81ac98, 0x78ecad, 0x173c2a, 0x233d32, 0x07150f,
        ],
        _ => [
            0x121416, 0x1b1e22, 0xe0e3e7, 0x9ca6b1, 0xf3b84d, 0x393021, 0x2c3035, 0x090a0c,
        ],
    }
}
pub fn rgb(c: u32) -> u32 {
    c.swap_bytes() >> 8
}
fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}
unsafe fn fill(dc: HDC, r: RECT, color: u32, radius: i32) {
    let b = CreateSolidBrush(rgb(color));
    if radius == 0 {
        FillRect(dc, &r, b);
    } else {
        let old = SelectObject(dc, b);
        let pen = SelectObject(dc, GetStockObject(NULL_PEN));
        RoundRect(dc, r.left, r.top, r.right, r.bottom, radius, radius);
        SelectObject(dc, old);
        SelectObject(dc, pen);
    }
    DeleteObject(b);
}
unsafe fn text(dc: HDC, mut r: RECT, t: &str, color: u32, sz: i32, bold: bool) {
    let face = if sz < 0 {
        w!("Consolas")
    } else {
        w!("Segoe UI")
    };
    let f = CreateFontW(
        -sz.abs(),
        0,
        0,
        0,
        if bold { 600 } else { 400 },
        0,
        0,
        0,
        1,
        0,
        0,
        5,
        0,
        face,
    );
    let old = SelectObject(dc, f);
    SetBkMode(dc, TRANSPARENT as _);
    SetTextColor(dc, rgb(color));
    DrawTextW(
        dc,
        wide(t).as_ptr(),
        -1,
        &mut r,
        DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
    );
    SelectObject(dc, old);
    DeleteObject(f);
}

pub unsafe fn paint(h: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(h, &mut ps);
    let mut r = RECT::default();
    GetClientRect(h, &mut r);
    let x = r.right;
    let y = r.bottom;
    let [base, panel, fg, muted, accent, _, line, _] = colors();
    let l = left();
    fill(dc, r, base, 0);
    if l > 0 {
        fill(dc, rect(0, 0, l, y), panel, 0);
        fill(dc, rect(0, 0, 4, 50), accent, 0);
        text(dc, rect(15, 0, 155, 50), "BETTER SEARCH", fg, -18, true);
        text(
            dc,
            rect(16, 53, 149, 26),
            "01  /  FILE TYPE",
            muted,
            -13,
            true,
        );
        text(
            dc,
            rect(16, 375, 149, 26),
            "02  /  WORKSPACE",
            muted,
            -13,
            true,
        );
        text(
            dc,
            rect(16, y - 84, 150, 25),
            if HOT.get() {
                "CTRL+ALT+SPACE"
            } else {
                "HOTKEY BUSY"
            },
            muted,
            -13,
            false,
        );
        fill(dc, rect(l - 1, 0, 1, y), line, 0);
    }
    fill(dc, rect(l + 12, 10, x - l - 269, 36), panel, 0);
    fill(dc, rect(l + 12, 44, x - l - 269, 2), accent, 0);
    text(dc, rect(l + 22, 10, 26, 34), ">", accent, -20, true);
    fill(dc, rect(l, 83, x - l, 27), panel, 0);
    let col = (x - l - 255) * 42 / 100;
    for (a, t) in [
        (l + 20, "NAME"),
        (l + col + 12, "DIRECTORY"),
        (x - 243, "SIZE"),
        (x - 144, "MODIFIED"),
    ] {
        text(dc, rect(a, 83, 118, 27), t, muted, -13, true);
    }
    fill(dc, rect(l, y - 46, x - l, 1), line, 0);
    EndPaint(h, &ps);
}
fn size(n: i64) -> String {
    for (unit, b) in [("GB", 1 << 30), ("MB", 1 << 20), ("KB", 1024)] {
        if n >= b {
            return format!("{:.1} {unit}", n as f64 / b as f64);
        }
    }
    format!("{n} B")
}
unsafe fn date(ts: i64) -> String {
    use windows_sys::Win32::System::Time::FileTimeToSystemTime;
    let ticks = (ts + 11644473600) as u64 * 10000000;
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut local = FILETIME::default();
    let mut t = SYSTEMTIME::default();
    FileTimeToLocalFileTime(&ft, &mut local);
    FileTimeToSystemTime(&local, &mut t);
    format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay)
}

pub unsafe fn draw(d: &DRAWITEMSTRUCT) {
    let dc = d.hDC;
    let r = d.rcItem;
    let x = r.right;
    let y = r.top;
    let ht = r.bottom - y;
    let id = d.CtlID as usize;
    let pressed = d.itemState & ODS_SELECTED != 0;
    let [base, panel, fg, muted, accent, selected, line, inverse] = colors();
    if id == 8 {
        fill(dc, r, if pressed { selected } else { base }, 0);
        HITS.with_borrow(|hits| {
            if let Some(hit) = hits.get(d.itemID as usize) {
                let (dir, name) = hit.path.rsplit_once('\\').unwrap_or(("", &hit.path));
                let col = (x - 230) * 42 / 100;
                if pressed {
                    fill(dc, rect(0, y, 3, ht), accent, 0);
                }
                let title = if hit.folder {
                    format!("{name}\\")
                } else {
                    name.to_owned()
                };
                text(
                    dc,
                    rect(12, y, col - 16, ht),
                    &title,
                    if hit.folder { accent } else { fg },
                    15,
                    hit.folder,
                );
                text(
                    dc,
                    rect(col + 4, y, x - col - 233, ht),
                    dir,
                    muted,
                    -13,
                    false,
                );
                let sz = if hit.folder {
                    "<DIR>".into()
                } else if hit.bytes < 0 {
                    "-".into()
                } else {
                    size(hit.bytes)
                };
                text(dc, rect(x - 218, y, 93, ht), &sz, muted, -13, false);
                let stamp = if hit.bytes < 0 {
                    "MFT".to_string()
                } else {
                    date(hit.modified)
                };
                text(dc, rect(x - 119, y, 117, ht), &stamp, muted, -13, false);
                fill(dc, rect(0, y + ht - 1, x, 1), line, 0);
            }
        });
        return;
    }
    let nav = (20..29).contains(&id);
    let active = nav && ACTIVE.get() == id;
    let focus = d.itemState & (ODS_HOTLIGHT | ODS_FOCUS) != 0;
    let bg = if pressed || id == 6 {
        accent
    } else if active || focus {
        selected
    } else {
        panel
    };
    let ink = if d.itemState & ODS_DISABLED != 0 {
        line
    } else if pressed || id == 6 {
        inverse
    } else if active {
        accent
    } else {
        fg
    };
    fill(dc, r, bg, 0);
    if active {
        fill(dc, rect(0, 0, 3, ht), accent, 0);
    }
    if nav {
        text(
            dc,
            rect(15, 0, 29, ht),
            &format!("{:02}", id - 20),
            if active { accent } else { muted },
            -12,
            false,
        );
        text(dc, rect(46, 0, x - 46, ht), NAV[id - 20].0, ink, 15, active);
    } else {
        let title = input(d.hwndItem);
        text(
            dc,
            rect(11, 0, x - 13, ht),
            &title,
            ink,
            -14,
            id == 6 || id == 2,
        );
    }
    if focus {
        fill(dc, rect(0, ht - 1, x, 1), accent, 0);
    }
}
