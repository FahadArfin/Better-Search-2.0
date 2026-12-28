use super::*;
use windows::{
    Win32::{System::Com::*, UI::Shell::*},
    core::PCWSTR,
};
use windows_sys::Win32::System::{DataExchange::*, Memory::*};

pub struct Apartment;
impl Apartment {
    pub unsafe fn init() -> anyhow::Result<Self> {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum FileAction {
    Open,
    With,
    Reveal,
    Copy,
    Path,
    Delete,
    Properties,
}
use FileAction::*;
pub unsafe fn menu(h: HWND, list: HWND, l: LPARAM) -> Option<FileAction> {
    let mut point = POINT {
        x: l as i16 as i32,
        y: (l >> 16) as i16 as i32,
    };
    if l == -1 {
        let row = SendMessageW(list, LB_GETCURSEL, 0, 0);
        let mut r = RECT::default();
        if row < 0 || SendMessageW(list, LB_GETITEMRECT, row as _, &mut r as *mut _ as _) < 0 {
            return None;
        }
        point = POINT { x: 30, y: r.bottom };
        ClientToScreen(list, &mut point);
    } else {
        let mut pt = point;
        ScreenToClient(list, &mut pt);
        // LB_ITEMFROMPOINT truncates the index to 16 bits. Resolve the full
        // virtual row before offering any file operations.
        let mut bounds = RECT::default();
        GetClientRect(list, &mut bounds);
        let height = SendMessageW(list, LB_GETITEMHEIGHT, 0, 0);
        if height <= 0 || PtInRect(&bounds, pt) == 0 {
            return None;
        }
        let row = SendMessageW(list, LB_GETTOPINDEX, 0, 0) + pt.y as isize / height;
        let mut r = RECT::default();
        if row < 0
            || SendMessageW(list, LB_GETITEMRECT, row as _, &mut r as *mut _ as _) < 0
            || PtInRect(&r, pt) == 0
        {
            return None;
        }
        SetFocus(list);
        SendMessageW(list, LB_SETCURSEL, row as _, 0);
        PostMessageW(h, ACTION, 40, 0);
    }
    let path = selected(list)?;
    use context_menu::{Item, Symbol};
    let mut items = Vec::new();
    let choices = [
        (Open, "&Open\tEnter"),
        (With, "Open &with…"),
        (Reveal, "Show in &folder\tCtrl+Enter"),
        (Copy, "&Copy file\tCtrl+Shift+C"),
        (Path, "Copy &path\tCtrl+C"),
        (Delete, "&Delete…\tDel"),
        (Properties, "P&roperties\tAlt+Enter"),
    ];
    for (i, (action, title)) in choices.iter().enumerate() {
        if matches!(action, Copy | Delete | Properties) {
            items.push(Item::divider());
        }
        let symbol = match action {
            Open => Symbol::Open,
            With => Symbol::Apps,
            Reveal => Symbol::Folder,
            Copy => Symbol::Copy,
            Path => Symbol::Link,
            Delete => Symbol::Delete,
            Properties => Symbol::Info,
        };
        let enabled = *action != With || !std::path::Path::new(&path).is_dir();
        items.push(Item::new(i + 1, symbol, title, enabled));
    }
    let id = context_menu::show(h, point, items).ok()?;
    choices.get(id.checked_sub(1)?).map(|v| v.0)
}

// CF_HDROP is a DROPFILES header followed by a double-NUL terminated path list.
fn payload(path: &str, file: bool) -> Vec<u16> {
    let mut data = if file {
        vec![20, 0, 0, 0, 0, 0, 0, 0, 1, 0]
    } else {
        vec![]
    };
    data.extend(wide(path));
    if file {
        data.push(0);
    }
    data
}
pub(super) unsafe fn clipboard(h: HWND, path: &str, file: bool) -> anyhow::Result<()> {
    let data = payload(path, file);
    let mem = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2);
    anyhow::ensure!(!mem.is_null(), "Clipboard allocation failed");
    let ptr = GlobalLock(mem);
    if !ptr.is_null() {
        std::ptr::copy_nonoverlapping(data.as_ptr(), ptr.cast(), data.len());
        GlobalUnlock(mem);
        if OpenClipboard(h) != 0 {
            let ok = EmptyClipboard() != 0
                && !SetClipboardData(if file { 15 } else { 13 }, mem).is_null();
            CloseClipboard();
            if ok {
                return Ok(());
            }
        }
    }
    GlobalFree(mem);
    anyhow::bail!("Clipboard unavailable")
}
pub unsafe fn perform(h: HWND, path: &str, action: FileAction) -> anyhow::Result<&'static str> {
    let owner = windows::Win32::Foundation::HWND(h);
    let value = wide(path);
    let p = PCWSTR(value.as_ptr());
    let target = std::path::Path::new(path);
    anyhow::ensure!(target.is_absolute() && !path.contains('\0'), "Invalid path");
    if action != Path {
        std::fs::symlink_metadata(target)?;
    }
    match action {
        Open => {
            let res = windows_sys::Win32::UI::Shell::ShellExecuteW(
                h,
                nil(),
                value.as_ptr(),
                nil(),
                nil(),
                SW_SHOWNORMAL,
            );
            anyhow::ensure!(res as usize > 32, "Could not open item. Try Open with.");
        }
        With => SHOpenWithDialog(
            Some(owner),
            &OPENASINFO {
                pcszFile: p,
                pcszClass: PCWSTR::null(),
                oaifInFlags: OAIF_EXEC | OAIF_ALLOW_REGISTRATION,
            },
        )?,
        Reveal => actions::reveal(path)?,
        Properties => SHObjectProperties(Some(owner), SHOP_FILEPATH, p, PCWSTR::null()).ok()?,
        Copy | Path => {
            clipboard(h, path, action == Copy)?;
            return Ok(if action == Copy {
                "Item copied"
            } else {
                "Path copied"
            });
        }
        Delete => {
            anyhow::ensure!(target.file_name().is_some(), "Cannot delete a drive");
            if MessageBoxW(h,wide(&format!("Delete this item?\n\n{path}\n\nWindows will use the Recycle Bin when available.")).as_ptr(),w!("Confirm deletion"),MB_YESNO|MB_DEFBUTTON2|MB_ICONWARNING)!=IDYES {return Ok("Cancelled")}
            let item: IShellItem = SHCreateItemFromParsingName(p, None)?;
            let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
            op.SetOwnerWindow(owner)?;
            op.SetOperationFlags(FOFX_RECYCLEONDELETE | FOF_WANTNUKEWARNING | FOF_ALLOWUNDO)?;
            op.DeleteItem(&item, None)?;
            op.PerformOperations()?;
            if op.GetAnyOperationsAborted()?.as_bool() {
                return Ok("Cancelled");
            }
            anyhow::ensure!(!target.try_exists()?, "Item still exists");
            return Ok("Deleted");
        }
    }
    Ok("")
}
#[test]
fn clipboard_formats() {
    let p = r"C:\test file Ω.txt";
    assert_eq!(payload(p, false), wide(p));
    let data = payload(p, true);
    assert_eq!(data[0], 20);
    assert_eq!(data[8], 1);
    assert_eq!(&data[10..data.len() - 1], wide(p));
    assert_eq!(data.last(), Some(&0));
}
