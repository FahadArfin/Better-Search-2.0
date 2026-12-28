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
const NAVY: u32 = 0x142338;
const MUTED: u32 = 0x5d6f84;
const WHITE: u32 = 0xffffff;
const BLUE: u32 = 0x245bda;
const MINT: u32 = 0x5be4c2;
fn rgb(c: u32) -> u32 {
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
        w!("Segoe MDL2 Assets")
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
    fill(dc, r, WHITE, 0);
    fill(dc, rect(0, 0, 210, y), NAVY, 0);
    fill(dc, rect(19, 24, 35, 35), MINT, 13);
    text(dc, rect(27, 24, 26, 35), "", NAVY, -19, false);
    text(dc, rect(64, 22, 145, 38), "Better Search", WHITE, 20, true);
    text(dc, rect(26, 85, 155, 24), "LIBRARY", 0x91a7c2, 13, true);
    text(dc, rect(26, y - 120, 155, 23), "INDEX", 0x91a7c2, 13, true);
    fill(dc, rect(236, 22, x - 400, 54), 0xc9d6e7, 18);
    fill(dc, rect(237, 23, x - 402, 52), WHITE, 17);
    text(dc, rect(254, 22, 32, 54), "", BLUE, -20, false);
    fill(dc, rect(210, 125, x - 210, 34), 0xf2f6fb, 0);
    text(
        dc,
        rect(241, 125, 200, 34),
        "NAME  /  LOCATION",
        MUTED,
        12,
        true,
    );
    text(dc, rect(x - 263, 125, 86, 34), "SIZE", MUTED, 12, true);
    text(dc, rect(x - 157, 125, 135, 34), "MODIFIED", MUTED, 12, true);
    fill(dc, rect(210, y - 65, x - 210, 1), 0xdfe6ef, 0);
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
    if id == 8 {
        fill(dc, r, if pressed { 0xe8f1ff } else { WHITE }, 0);
        HITS.with_borrow(|hits| {
            if let Some(hit) = hits.get(d.itemID as usize) {
                let (dir, name) = hit.path.rsplit_once('\\').unwrap_or(("", &hit.path));
                let ext = name
                    .rsplit_once('.')
                    .map(|v| v.1.to_lowercase())
                    .unwrap_or_default();
                let (glyph, fg, bg) = if hit.folder {
                    ("", 0xac6b05, 0xfff3d7)
                } else {
                    match ext.as_str() {
                        "png" | "gif" | "jpg" | "webp" | "svg" | "jpeg" => {
                            ("", 0x8552cb, 0xf2eafa)
                        }
                        "mp3" | "wav" | "mp4" | "mkv" => ("", 0xc7516a, 0xffeaf0),
                        "rs" | "js" | "py" | "ts" | "cpp" | "html" => ("", 0x087a74, 0xdaf6f0),
                        _ => ("", BLUE, 0xeaf1ff),
                    }
                };
                fill(dc, rect(6, y + 12, 34, 34), bg, 12);
                text(dc, rect(14, y, 25, ht), glyph, fg, -18, false);
                text(dc, rect(54, y + 5, x - 330, 24), name, NAVY, 16, true);
                text(dc, rect(54, y + 28, x - 330, 23), dir, MUTED, 14, false);
                let sz = if hit.folder {
                    "Folder".into()
                } else {
                    size(hit.bytes)
                };
                text(dc, rect(x - 229, y, 100, ht), &sz, MUTED, 14, false);
                text(
                    dc,
                    rect(x - 123, y, 118, ht),
                    &date(hit.modified),
                    MUTED,
                    14,
                    false,
                );
                fill(dc, rect(5, y + ht - 1, x - 10, 1), 0xeaf0f6, 0);
            }
        });
        return;
    }
    let nav = (20..29).contains(&id);
    let active = nav && ACTIVE.get() == id;
    let side = nav || id == 2;
    fill(dc, r, if side { NAVY } else { WHITE }, 0);
    let hot = d.itemState & (ODS_HOTLIGHT | ODS_FOCUS) != 0;
    let bg = if pressed {
        0x3367bc
    } else if active {
        0x274465
    } else if id == 2 {
        MINT
    } else if nav {
        if hot { 0x213951 } else { NAVY }
    } else if id == 6 {
        BLUE
    } else if hot {
        0xe1eaf8
    } else {
        0xf0f4fa
    };
    let fg = if d.itemState & ODS_DISABLED != 0 {
        0xa3b0c2
    } else if pressed || id == 6 {
        WHITE
    } else if active {
        MINT
    } else if nav {
        0xd7e2f2
    } else {
        NAVY
    };
    fill(dc, r, bg, 14);
    if nav {
        let (title, _, icon) = NAV[id - 20];
        text(dc, rect(15, 0, 26, ht), icon, fg, -17, false);
        text(dc, rect(46, 0, x - 49, ht), title, fg, 16, active);
    } else {
        let title = input(d.hwndItem);
        let left = match id {
            2 => 21,
            6 => 17,
            3 | 4 => 15,
            _ => 16,
        };
        text(dc, rect(left, 0, x - left, ht), &title, fg, 15, true);
    }
}
