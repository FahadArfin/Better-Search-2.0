use super::*;
use std::cell::{Cell, RefCell};
thread_local! {
 pub static FETCH_POSTED:Cell<bool>=const{Cell::new(false)};
 pub static HITS:RefCell<results::Results>=RefCell::new(results::Results::default());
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
 static FADE:Cell<Option<(usize,Instant)>>=const{Cell::new(None)};
 pub static SIDE:Cell<i32>=const{Cell::new(188)};
 pub static THEATER:Cell<bool>=const{Cell::new(false)};
 pub static VIDEO:Cell<bool>=const{Cell::new(false)};
 pub static IMAGE:RefCell<Option<Content>>=const{RefCell::new(None)};
 pub static DETAILS:RefCell<String>=const{RefCell::new(String::new())};
 pub static COMPACT:Cell<bool>=const{Cell::new(false)};
 pub static THEME:Cell<usize>=const{Cell::new(0)};
 pub static LIST:Cell<HWND>=const{Cell::new(nil())};
 pub static PREVIEW:Cell<bool>=const{Cell::new(false)};
 pub static DRIVE:Cell<usize>=const{Cell::new(60)};
 pub static HOT:Cell<bool>=const{Cell::new(false)};
}
pub unsafe fn start_tab_fade(h: HWND, from: usize) {
    let mut enabled = 0i32;
    SystemParametersInfoW(
        SPI_GETCLIENTAREAANIMATION,
        0,
        (&mut enabled as *mut i32).cast(),
        0,
    );
    FADE.set(None);
    if enabled != 0 && SetTimer(h, 5, 16, None) != 0 {
        FADE.set(Some((from, Instant::now())));
    }
}
pub unsafe fn tick_tab_fade(h: HWND, tabs: &[HWND]) {
    if FADE
        .get()
        .is_none_or(|(_, t)| t.elapsed().as_millis() >= 125)
    {
        FADE.set(None);
        KillTimer(h, 5);
    }
    for &tab in tabs {
        InvalidateRect(tab, nil(), 0);
    }
}
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let channel = |shift: u32| {
        let x = ((a >> shift) & 255) as f32;
        let y = ((b >> shift) & 255) as f32;
        ((x + (y - x) * t).round() as u32) << shift
    };
    channel(0) | channel(8) | channel(16)
}
pub fn left() -> i32 {
    SIDE.get()
}
pub fn field_left() -> i32 {
    56 + left() * 148 / 188
}

// Keep visibility and geometry in a single window-manager transaction.
#[derive(Default)]
pub struct Layout(Vec<(HWND, RECT, bool)>);
impl Layout {
    pub fn place(&mut self, ctl: HWND, x: i32, y: i32, w: i32, h: i32, visible: bool) {
        self.0.push((ctl, rect(x, y, w.max(1), h.max(1)), visible));
    }
    pub unsafe fn apply(self) {
        let mut batch = BeginDeferWindowPos(self.0.len() as i32);
        for &(ctl, r, visible) in &self.0 {
            if batch.is_null() {
                break;
            }
            let flags = SWP_NOACTIVATE
                | SWP_NOZORDER
                | SWP_NOREDRAW
                | SWP_NOCOPYBITS
                | if visible {
                    SWP_SHOWWINDOW
                } else {
                    SWP_HIDEWINDOW
                };
            batch = DeferWindowPos(
                batch,
                ctl,
                nil(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                flags,
            );
        }
        if batch.is_null() || EndDeferWindowPos(batch) == 0 {
            for (ctl, r, visible) in self.0 {
                SetWindowPos(
                    ctl,
                    nil(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOACTIVATE
                        | SWP_NOZORDER
                        | SWP_NOREDRAW
                        | if visible {
                            SWP_SHOWWINDOW
                        } else {
                            SWP_HIDEWINDOW
                        },
                );
            }
        }
    }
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
            0x151719, 0x1c1f22, 0xf0f2f4, 0xb0b8c0, 0x9ec9ed, 0x344554, 0x303438, 0x101417,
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
pub unsafe fn text(dc: HDC, r: RECT, t: &str, color: u32, sz: i32, bold: bool) {
    draw_face(dc, r, t, color, sz, bold, w!("Segoe UI Variable Text"));
}
pub unsafe fn icon(dc: HDC, r: RECT, t: &str, color: u32) {
    draw_face(dc, r, t, color, 17, false, w!("Segoe MDL2 Assets"));
}
unsafe fn draw_face(
    dc: HDC,
    mut r: RECT,
    t: &str,
    color: u32,
    sz: i32,
    bold: bool,
    face: *const u16,
) {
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
        DT_SINGLELINE
            | DT_VCENTER
            | DT_END_ELLIPSIS
            | DT_NOPREFIX
            | if t.contains('\\') {
                DT_PATH_ELLIPSIS
            } else {
                0
            },
    );
    SelectObject(dc, old);
    DeleteObject(f);
}

pub fn preview_width(x: i32) -> i32 {
    if PREVIEW.get() && VIDEO.get() && THEATER.get() {
        (x - left() - 330).clamp(285, 1400)
    } else if PREVIEW.get() {
        ((x - left()) * 39 / 100).clamp(285, 560)
    } else {
        0
    }
}
pub fn video_height(width: i32, height: i32) -> i32 {
    (height - 251).clamp(45, (width * 9 / 16).max(45))
}

fn columns(x: i32) -> (i32, i32, i32) {
    let size = x - 94;
    let date = if x >= 620 {
        size - 125
    } else if PREVIEW.get() && x >= 555 {
        size - 103
    } else {
        size
    };
    ((date * 46 / 100).max(140), date, size)
}
unsafe fn surface(dc: HDC, x: i32, y: i32) {
    let [base, panel, ink, muted, _, _, line, _] = colors();
    fill(dc, rect(0, 0, x, y), base, 0);
    let l = left();
    if l > 0 {
        fill(dc, rect(0, 0, l, y), panel, 0);
        fill(dc, rect(l - 1, 0, 1, y), line, 0);
        text(
            dc,
            rect(l - 174, 10, 137, 42),
            "Better Search 2.0",
            ink,
            15,
            true,
        );
        fill(dc, rect(l - 172, 56, 156, 1), line, 0);
        fill(dc, rect(l - 172, 200, 156, 1), line, 0);
        text(dc, rect(l - 166, 209, 162, 30), "DRIVES", muted, 14, true);
        if dashboard::TAB.get() == 52 {
            text(
                dc,
                rect(18, y - 45, 162, 30),
                "Esc    Back to search",
                muted,
                14,
                false,
            );
        }
    }
    if dashboard::TAB.get() != 50 {
        SetViewportOrgEx(dc, l, -48, nil());
        dashboard::paint(dc, x - l, y + 48);
        SetViewportOrgEx(dc, 0, 0, nil());
        return;
    }
    let pw = preview_width(x);
    let w = x - l - 32 - pw;
    fill(
        dc,
        rect(field_left(), 16, x - field_left() - 218, 44),
        if THEME.get() == 2 { line } else { 0x75828d },
        7,
    );
    fill(
        dc,
        rect(field_left() + 1, 17, x - field_left() - 220, 42),
        panel,
        6,
    );
    icon(dc, rect(field_left() + 15, 16, 24, 44), "\u{e721}", muted);
    fill(dc, rect(l + 16, 74, w, 34), panel, 0);
    let mut bounds = RECT::default();
    GetClientRect(LIST.get(), &mut bounds);
    let (col, date, sz) = columns(bounds.right.max(1));
    for (a, t) in [(12, "Name"), (col, "Folder"), (sz, "Size")] {
        text(dc, rect(l + 16 + a, 74, 90, 34), t, muted, 14, true);
    }
    if date != sz {
        text(
            dc,
            rect(l + 16 + date, 74, 105, 34),
            "Modified",
            muted,
            14,
            true,
        );
    }
    if pw > 0 {
        let left = x - pw - 5;
        fill(dc, rect(left, 74, pw - 11, y - 90), panel, 5);
        fill(dc, rect(left, 74, 1, y - 90), line, 0);
        DETAILS.with_borrow(|v| text(dc, rect(left + 17, 112, pw - 42, 25), v, muted, 14, false));
        fill(dc, rect(left + 16, 146, pw - 43, 1), line, 0);
        if VIDEO.get() {
            fill(
                dc,
                rect(x - pw + 10, 162, pw - 40, video_height(pw - 40, y)),
                0x080a0d,
                0,
            );
        }
        IMAGE.with_borrow(|image| {
            if let Some(Content::Picture {
                width,
                height,
                pixels,
                caption,
            }) = image
            {
                let available = if VIDEO.get() {
                    video_height(pw - 40, y)
                } else {
                    (y - 214).max(1)
                };
                let scale = ((pw - if VIDEO.get() { 40 } else { 44 }) as f64 / *width as f64)
                    .min(available as f64 / *height as f64)
                    .min(if VIDEO.get() { f64::INFINITY } else { 1. });
                let w = (*width as f64 * scale).round().max(1.) as i32;
                let ht = (*height as f64 * scale).round().max(1.) as i32;
                let bitmap = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: *width as i32,
                        biHeight: -(*height as i32),
                        biPlanes: 1,
                        biBitCount: 32,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                SetStretchBltMode(dc, HALFTONE);
                SetBrushOrgEx(dc, 0, 0, nil());
                StretchDIBits(
                    dc,
                    if VIDEO.get() {
                        x - pw + 10 + (pw - 40 - w) / 2
                    } else {
                        left + (pw - 11 - w) / 2
                    },
                    if VIDEO.get() {
                        162 + (available - ht) / 2
                    } else {
                        162
                    },
                    w,
                    ht,
                    0,
                    0,
                    *width as i32,
                    *height as i32,
                    pixels.as_ptr().cast(),
                    &bitmap,
                    DIB_RGB_COLORS,
                    SRCCOPY,
                );
                if VIDEO.get() {
                    return;
                }
                text(
                    dc,
                    rect(left + 17, 169 + ht, pw - 42, 24),
                    caption,
                    muted,
                    14,
                    false,
                );
            }
        });
    }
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
pub unsafe fn date(ts: i64) -> String {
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

// Keep native dragging, keyboard and accessibility behavior, including DPI-dependent thumb travel.
pub unsafe fn slider(d: &NMCUSTOMDRAW) -> LRESULT {
    if d.dwDrawStage != CDDS_PREPAINT {
        return 0;
    }
    let hwnd = d.hdr.hwndFrom;
    let [_, panel, fg, _, accent, _, line, _] = colors();
    let mut thumb = RECT::default();
    SendMessageW(hwnd, TBM_GETTHUMBRECT, 0, &mut thumb as *mut _ as isize);
    let center = (thumb.left + thumb.right) / 2;
    let mut bounds = RECT::default();
    GetClientRect(hwnd, &mut bounds);
    let mid = bounds.bottom / 2;
    fill(d.hdc, bounds, panel, 0);
    fill(d.hdc, rect(4, mid - 2, bounds.right - 8, 5), line, 5);
    if IsWindowEnabled(hwnd) != 0 {
        fill(d.hdc, rect(4, mid - 2, center - 3, 5), accent, 5);
        let radius = if GetFocus() == hwnd { 6 } else { 5 };
        fill(
            d.hdc,
            rect(
                center - radius,
                mid - radius,
                2 * radius + 1,
                2 * radius + 1,
            ),
            fg,
            2 * radius + 1,
        );
    }
    CDRF_SKIPDEFAULT as _
}

pub unsafe fn draw(d: &DRAWITEMSTRUCT) {
    let dc = d.hDC;
    let r = d.rcItem;
    let x = r.right;
    let y = r.top;
    let ht = r.bottom - y;
    let id = d.CtlID as usize;
    let pressed = d.itemState & ODS_SELECTED != 0;
    let [base, panel, fg, muted, accent, selected, line, _] = colors();
    if id == 8 {
        fill(dc, r, if pressed { selected } else { panel }, 0);
        HITS.with_borrow(|hits| {
            let index = d.itemID as usize;
            if index < hits.count
                && (hits.get(index).is_none()
                    || (index % PAGE >= PAGE - 16
                        && index + 16 < hits.count
                        && hits.get(index + 16).is_none()))
                && !FETCH_POSTED.replace(true)
            {
                PostMessageW(GetParent(d.hwndItem), WM_TIMER, 1, 0);
            }
            if let Some(hit) = hits.get(index) {
                let (dir, name) = hit.path.rsplit_once('\\').unwrap_or(("", &hit.path));
                let (col, modified, sz_col) = columns(x);
                icons::file(dc, 12, y + (ht - 20) / 2, name, hit.folder);
                text(dc, rect(41, y, col - 49, ht), name, fg, 15, pressed);
                text(
                    dc,
                    rect(col, y, modified - col - 10, ht),
                    dir,
                    muted,
                    14,
                    false,
                );
                let sz = if hit.folder {
                    "Folder".into()
                } else if hit.bytes < 0 {
                    "-".into()
                } else {
                    size(hit.bytes)
                };
                text(dc, rect(sz_col, y, 93, ht), &sz, muted, -13, false);
                let stamp = if hit.bytes < 0 {
                    "MFT".to_string()
                } else {
                    date(hit.modified)
                };
                if modified != sz_col {
                    text(dc, rect(modified, y, 116, ht), &stamp, muted, 14, false);
                }
                fill(dc, rect(0, y + ht - 1, x, 1), line, 0);
            }
        });
        return;
    }

    let side = matches!(id,50..=52|54|60..=86|2|13|9|19);
    let active = id == dashboard::TAB.get()
        || (id == DRIVE.get() && dashboard::TAB.get() != 52)
        || (id == 16 && PREVIEW.get());
    let hot = pressed || d.itemState & (ODS_HOTLIGHT | ODS_FOCUS) != 0;
    if matches!(id, 91 | 95 | 96) {
        let title = input(d.hwndItem);
        fill(dc, r, panel, 0);
        let primary = id == 91;
        if primary || hot {
            let color = if primary {
                if hot { mix(accent, fg, 0.27) } else { accent }
            } else {
                selected
            };
            let diameter = if primary { 36 } else { 32 };
            fill(
                dc,
                rect(
                    (x - diameter) / 2,
                    (ht - diameter) / 2,
                    diameter + 1,
                    diameter + 1,
                ),
                color,
                diameter,
            );
        }
        let glyph = match title.as_str() {
            "Play" => "\u{e768}",
            "Pause" => "\u{e769}",
            "Wait" => "\u{e712}",
            "Mute" => "\u{e767}",
            "Unmute" => "\u{e74f}",
            "Expand video" => "\u{e740}",
            _ => "\u{e73f}",
        };
        icon(
            dc,
            rect((x - 17) / 2 + i32::from(title == "Play"), 0, 22, ht),
            glyph,
            if primary { panel } else { fg },
        );
        return;
    }
    let bg = if side || id == 31 || id == 32 {
        panel
    } else {
        base
    };
    fill(dc, r, bg, 0);
    if let Some((from, start)) = FADE.get()
        && (id == from || id == dashboard::TAB.get())
    {
        let amount = (1. - (start.elapsed().as_secs_f32() / 0.125).min(1.)).powi(3);
        fill(
            dc,
            r,
            mix(bg, selected, if active { 1. - amount } else { amount }),
            6,
        );
    } else if matches!(id, 16 | 33) {
        fill(dc, r, if active || hot { accent } else { line }, 7);
        fill(
            dc,
            rect(1, 1, x - 2, ht - 2),
            if id == 16 || hot { selected } else { panel },
            6,
        );
    } else if active || hot {
        fill(dc, r, selected, 6);
    }
    let ink = if d.itemState & ODS_DISABLED != 0 {
        muted
    } else if active {
        accent
    } else {
        fg
    };
    if id == 19 {
        let c = if hot { accent } else { muted };
        fill(dc, rect(9, 12, 19, 16), c, 4);
        fill(
            dc,
            rect(11, 14, 15, 12),
            if hot { selected } else { panel },
            2,
        );
        fill(dc, rect(15, 13, 2, 14), c, 0);
        return;
    }
    let title = input(d.hwndItem);
    if side {
        let glyph = match id {
            54 => "\u{e118}",
            50 => "\u{e721}",
            51 => "\u{eda2}",
            52 => "\u{e9d9}",
            13 => "\u{e713}",
            2 => "\u{e72c}",
            _ => "\u{eda2}",
        };
        icon(
            dc,
            rect(12, 0, 23, ht),
            glyph,
            if active { accent } else { muted },
        );
        text(dc, rect(43, 0, x - 46, ht), &title, ink, 16, active);
    } else if id == 16 {
        text(
            dc,
            rect(if PREVIEW.get() { 30 } else { 20 }, 0, x - 20, ht),
            &title,
            ink,
            15,
            true,
        );
    } else {
        text(dc, rect(10, 0, x - 12, ht), &title, ink, 15, active);
    }
}
