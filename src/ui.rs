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
            0x141f32, 0x1e3048, 0xf4f7ff, 0xb7c9e1, 0x94caff, 0x2c4766, 0x394c64, 0x152238,
        ],
        2 => [
            0xeaf4f2, 0xfafffe, 0x102e31, 0x435f61, 0x09685e, 0xcdeae4, 0xc3dcd9, 0xffffff,
        ],
        _ => [
            0xedf3fc, 0xffffff, 0x142644, 0x465e7a, 0x275cc2, 0xd8e7ff, 0xcbdaf0, 0xffffff,
        ],
    }
}
pub fn rgb(c: u32) -> u32 {
    c.swap_bytes() >> 8
}
pub fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}
pub unsafe fn fill(dc: HDC, r: RECT, color: u32, radius: i32) {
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
pub unsafe fn text(dc: HDC, mut r: RECT, t: &str, color: u32, sz: i32, bold: bool) {
    let face = w!("Segoe UI");
    let f = CreateFontW(
        -sz.abs().max(14),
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

pub fn head() -> i32 {
    if COMPACT.get() { 0 } else { 58 }
}
unsafe fn surface(dc: HDC, x: i32, y: i32) {
    let [base, panel, ink, muted, accent, selected, line, _] = colors();
    fill(dc, rect(0, 0, x, y), base, 0);
    if !COMPACT.get() {
        let (a, b) = match THEME.get() {
            1 => (0x223d58, 0x29294a),
            2 => (0xc4ece3, 0xe4f2f3),
            _ => (0xd2ebfc, 0xe7e3fc),
        };
        for i in 0..x {
            let mut c = 0u32;
            for shift in [0, 8, 16] {
                c |= (((((a >> shift) & 255) * (x - i) + ((b >> shift) & 255) * i) / x) as u32)
                    << shift;
            }
            SetDCBrushColor(dc, rgb(c));
            FillRect(dc, &rect(i, 0, 1, 58), GetStockObject(DC_BRUSH));
        }
        fill(dc, rect(20, 13, 32, 32), accent, 13);
        let pen = CreatePen(PS_SOLID, 2, rgb(colors()[7]));
        let old = SelectObject(dc, pen);
        let br = SelectObject(dc, GetStockObject(NULL_BRUSH));
        Ellipse(dc, 27, 20, 42, 35);
        MoveToEx(dc, 39, 32, nil());
        LineTo(dc, 46, 39);
        SelectObject(dc, old);
        SelectObject(dc, br);
        DeleteObject(pen);
        text(dc, rect(62, 0, 166, 57), "Better Search", ink, 21, true);
        text(
            dc,
            rect(x - 180, 0, 166, 57),
            if HOT.get() {
                "Ctrl + Alt + Space"
            } else {
                "Hotkey unavailable"
            },
            muted,
            15,
            false,
        );
    }
    if dashboard::TAB.get() != 50 {
        dashboard::paint(dc, x, y);
        return;
    }
    let l = left();
    let t = head();
    if l > 0 {
        fill(dc, rect(0, t, l, y - t), panel, 0);
        text(dc, rect(21, t + 10, 140, 30), "File type", muted, 15, true);
        text(dc, rect(21, t + 331, 143, 28), "Workspace", muted, 15, true);
        fill(dc, rect(l - 1, t, 1, y - t), line, 0);
    }
    fill(dc, rect(l + 16, t + 13, x - l - 309, 44), line, 19);
    fill(dc, rect(l + 17, t + 14, x - l - 311, 42), panel, 18);
    let pen = CreatePen(PS_SOLID, 2, rgb(accent));
    let old = SelectObject(dc, pen);
    let br = SelectObject(dc, GetStockObject(NULL_BRUSH));
    Ellipse(dc, l + 31, t + 26, l + 46, t + 41);
    MoveToEx(dc, l + 43, t + 38, nil());
    LineTo(dc, l + 50, t + 45);
    SelectObject(dc, old);
    SelectObject(dc, br);
    DeleteObject(pen);
    fill(dc, rect(l + 12, t + 101, x - l - 24, 32), selected, 12);
    let col = (x - l - 263) * 42 / 100;
    for (a, v) in [
        (l + 26, "Name"),
        (l + col + 20, "Folder"),
        (x - 248, "Size"),
        (x - 150, "Modified"),
    ] {
        text(dc, rect(a, t + 101, 120, 32), v, ink, 14, true);
    }
    fill(dc, rect(l, y - 54, x - l, 1), line, 0);
}
pub unsafe fn paint(h: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(h, &mut ps);
    let mut r = RECT::default();
    GetClientRect(h, &mut r);
    if r.right > 0 && r.bottom > 0 {
        let mem = CreateCompatibleDC(dc);
        let bmp = CreateCompatibleBitmap(dc, r.right, r.bottom);
        if !mem.is_null() && !bmp.is_null() {
            let old = SelectObject(mem, bmp);
            surface(mem, r.right, r.bottom);
            BitBlt(dc, 0, 0, r.right, r.bottom, mem, 0, 0, SRCCOPY);
            SelectObject(mem, old);
        } else {
            surface(dc, r.right, r.bottom);
        }
        DeleteObject(bmp);
        DeleteDC(mem);
    }
    EndPaint(h, &ps);
}
pub fn size(n: i64) -> String {
    for (unit, b) in [
        ("TiB", 1 << 40),
        ("GiB", 1 << 30),
        ("MiB", 1 << 20),
        ("KiB", 1024),
    ] {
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
        fill(dc, r, if pressed { selected } else { panel }, 0);
        HITS.with_borrow(|hits| {
            if let Some(hit) = hits.get(d.itemID as usize) {
                let (dir, name) = hit.path.rsplit_once('\\').unwrap_or(("", &hit.path));
                let col = (x - 230) * 42 / 100;
                if pressed {
                    fill(dc, rect(0, y, 3, ht), accent, 0);
                }
                let title = if hit.folder {
                    name.to_string()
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
                    "Folder".into()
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
    let tab = (50..=52).contains(&id);
    let active = (nav && ACTIVE.get() == id) || (tab && dashboard::TAB.get() == id);
    let focus = d.itemState & (ODS_HOTLIGHT | ODS_FOCUS) != 0;
    let side = nav || matches!(id, 2 | 13..=17);
    let bg = if pressed || id == 6 || active && tab {
        accent
    } else if active || focus {
        selected
    } else {
        panel
    };
    let ink = if d.itemState & ODS_DISABLED != 0 {
        muted
    } else if pressed || id == 6 || active && tab {
        inverse
    } else if active || id == 2 {
        accent
    } else {
        fg
    };
    fill(dc, r, if side { panel } else { base }, 0);
    if tab {
        fill(dc, r, bg, 0);
    } else {
        fill(dc, r, bg, 14);
    }
    let title = input(d.hwndItem);
    if nav {
        let pen = CreateSolidBrush(rgb(if active { accent } else { muted }));
        let mark = rect(12, ht / 2 - 3, 6, 6);
        FillRect(dc, &mark, pen);
        DeleteObject(pen);
        text(dc, rect(29, 0, x - 30, ht), &title, ink, 15, active);
    } else {
        let width = if side {
            11
        } else {
            ((x - title.chars().count() as i32 * 7) / 2).max(6)
        };
        text(
            dc,
            rect(width, 0, x - width - 2, ht),
            &title,
            ink,
            15,
            tab || id == 6 || id == 2,
        );
    }
}
