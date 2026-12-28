use super::*;
use std::cell::RefCell;
use ui::{colors, fill, icon, mix, rect, rgb, text};

// Keep a real Win32 popup for keyboard navigation, accessibility, dismissal
// and monitor placement. Only the two context menus opt into this renderer.
#[derive(Clone, Copy, PartialEq)]
pub enum Symbol {
    Open,
    Apps,
    Folder,
    Copy,
    Link,
    Delete,
    Info,
    Process,
    Pause,
    Play,
    Stop,
    Id,
    Divider,
}
impl Symbol {
    fn glyph(self) -> &'static str {
        match self {
            Self::Open => "\u{e8a7}",
            Self::Apps => "\u{e74c}",
            Self::Folder => "\u{e8b7}",
            Self::Copy => "\u{e8c8}",
            Self::Link => "\u{e71b}",
            Self::Delete => "\u{e74d}",
            Self::Info => "\u{e946}",
            Self::Process => "\u{e9d9}",
            Self::Pause => "\u{e769}",
            Self::Play => "\u{e768}",
            Self::Stop => "\u{e71a}",
            Self::Id => "\u{e8bc}",
            Self::Divider => "",
        }
    }
}
pub struct Item {
    id: usize,
    symbol: Symbol,
    title: String,
    enabled: bool,
}
impl Item {
    pub fn new(id: usize, symbol: Symbol, title: &str, enabled: bool) -> Self {
        Self {
            id,
            symbol,
            title: title.into(),
            enabled,
        }
    }
    pub fn divider() -> Self {
        Self::new(0, Symbol::Divider, "", false)
    }
}

// Store indices in itemData, never addresses supplied by window messages.
thread_local! {static ACTIVE:RefCell<Vec<Item>>=const{RefCell::new(Vec::new())};}

pub unsafe fn show(owner: HWND, point: POINT, items: Vec<Item>) -> anyhow::Result<usize> {
    let menu = CreatePopupMenu();
    anyhow::ensure!(!menu.is_null(), "Could not create context menu.");
    let brush = CreateSolidBrush(rgb(colors()[1]));
    let style = MENUINFO {
        cbSize: size_of::<MENUINFO>() as _,
        fMask: MIM_BACKGROUND | MIM_STYLE,
        dwStyle: MNS_NOCHECK,
        hbrBack: brush,
        ..Default::default()
    };
    SetMenuInfo(menu, &style);
    let prev = ACTIVE.replace(items);
    let inserted = ACTIVE.with_borrow(|items| {
        items.iter().enumerate().all(|(i, item)| {
            let mut title = wide(&item.title);
            let mut info = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as _,
                fMask: MIIM_FTYPE | MIIM_ID | MIIM_DATA | MIIM_STATE | MIIM_STRING,
                fType: MFT_OWNERDRAW
                    | if item.symbol == Symbol::Divider {
                        MFT_SEPARATOR
                    } else {
                        0
                    },
                fState: if item.enabled {
                    MFS_ENABLED
                } else {
                    MFS_DISABLED
                },
                wID: item.id as _,
                dwItemData: i + 1,
                dwTypeData: title.as_mut_ptr(),
                ..Default::default()
            };
            if item.symbol == Symbol::Divider {
                info.fMask &= !MIIM_STRING;
            }
            InsertMenuItemW(menu, i as u32, 1, &info) != 0
        })
    });
    let command = if inserted {
        TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            owner,
            nil(),
        )
    } else {
        0
    };
    DestroyMenu(menu);
    DeleteObject(brush);
    ACTIVE.set(prev);
    anyhow::ensure!(inserted, "Could not populate context menu.");
    Ok(command as usize)
}
pub fn measure(m: &mut MEASUREITEMSTRUCT) {
    ACTIVE.with_borrow(|items| {
        if let Some(item) = items.get(m.itemData.wrapping_sub(1)) {
            m.itemWidth = if item.symbol == Symbol::Process {
                (item.title.chars().count() as u32 * 8 + 44).clamp(264, 384)
            } else {
                264
            };
            m.itemHeight = match item.symbol {
                Symbol::Divider => 9,
                Symbol::Process => 38,
                _ => 34,
            };
        }
    })
}
pub fn mnemonic(key: u16) -> Option<isize> {
    let key = char::from_u32(key as u32)?;
    ACTIVE.with_borrow(|items| {
        items
            .iter()
            .position(|item| {
                item.enabled
                    && item
                        .title
                        .split_once('&')
                        .and_then(|(_, v)| v.chars().next())
                        .is_some_and(|c| c.eq_ignore_ascii_case(&key))
            })
            .map(|i| ((MNC_EXECUTE as isize) << 16) | i as isize)
    })
}
pub unsafe fn draw(d: &DRAWITEMSTRUCT) {
    ACTIVE.with_borrow(|items| {
        let Some(item) = items.get(d.itemData.wrapping_sub(1)) else {
            return;
        };
        let dc = d.hDC;
        let r = d.rcItem;
        let w = r.right - r.left;
        let ht = r.bottom - r.top;
        let [_, panel, fg, muted, accent, selected, line, _] = colors();
        fill(dc, r, panel, 0);
        if item.symbol == Symbol::Divider {
            fill(dc, rect(r.left + 12, r.top + ht / 2, w - 24, 1), line, 0);
            return;
        }
        let header = item.symbol == Symbol::Process;
        let enabled = item.enabled && d.itemState & (ODS_GRAYED | ODS_DISABLED) == 0;
        let danger = matches!(item.symbol, Symbol::Delete | Symbol::Stop);
        let red = if ui::THEME.get() == 2 {
            0xb53232
        } else {
            0xff9088
        };
        if enabled && d.itemState & ODS_SELECTED != 0 {
            let shade = if danger {
                mix(panel, red, 0.16)
            } else {
                selected
            };
            fill(dc, rect(r.left + 4, r.top + 1, w - 8, ht - 2), shade, 8);
        }
        let dim = mix(panel, fg, 0.46);
        let ink = if header {
            muted
        } else if !enabled {
            dim
        } else if danger {
            red
        } else {
            fg
        };
        let glyph = if header {
            muted
        } else if !enabled {
            dim
        } else if danger {
            red
        } else {
            accent
        };
        let saved = SaveDC(dc);
        if item.symbol == Symbol::Folder {
            let x = r.left + 14;
            let y = r.top + (ht - 14) / 2;
            fill(dc, rect(x, y, 8, 6), glyph, 3);
            fill(dc, rect(x, y + 2, 17, 12), glyph, 3);
            fill(dc, rect(x + 1, y + 4, 15, 9), mix(panel, glyph, 0.22), 2);
        } else {
            icon(
                dc,
                rect(r.left + 14, r.top, 22, ht),
                item.symbol.glyph(),
                glyph,
            );
        }
        let (label, hint) = item.title.split_once('\t').unwrap_or((&item.title, ""));
        // Reserve the PID or group count even when the executable name is long.
        let (label, hint) = if header {
            label
                .rsplit_once(" (")
                .map_or((label, String::new()), |(name, tail)| {
                    (name, format!("({tail}"))
                })
        } else {
            (label, hint.to_owned())
        };
        let font = CreateFontW(
            -14,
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
        let old = SelectObject(dc, font);
        let mut space = 0;
        if !hint.is_empty() {
            let mut area = rect(r.left + 44, r.top, w - 59, ht);
            SetBkMode(dc, TRANSPARENT as _);
            SetTextColor(dc, rgb(if enabled || header { muted } else { dim }));
            let hint = wide(&hint);
            let flags = DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
            let mut measure = RECT::default();
            DrawTextW(dc, hint.as_ptr(), -1, &mut measure, flags | DT_CALCRECT);
            space = measure.right - measure.left + 14;
            DrawTextW(dc, hint.as_ptr(), -1, &mut area, flags);
        }
        SelectObject(dc, old);
        DeleteObject(font);
        let label = if header {
            label.replace("&&", "&")
        } else {
            label.replace('&', "")
        };
        text(
            dc,
            rect(r.left + 44, r.top, w - 58 - space, ht),
            &label,
            ink,
            15,
            header,
        );
        RestoreDC(dc, saved);
    })
}

#[test]
fn accelerators_track_native_positions_and_skip_disabled_commands() {
    ACTIVE.set(vec![
        Item::new(1, Symbol::Open, "&Open\tEnter", true),
        Item::divider(),
        Item::new(2, Symbol::Apps, "Open &with", false),
        Item::new(3, Symbol::Folder, "Show in &folder", true),
    ]);
    assert_eq!(
        mnemonic(b'F' as u16),
        Some(((MNC_EXECUTE as isize) << 16) | 3)
    );
    assert_eq!(mnemonic(b'w' as u16), None);
    ACTIVE.set(Vec::new());
    assert_eq!(mnemonic(b'O' as u16), None);
}
