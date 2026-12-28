use super::*;
use std::path::Path;
pub unsafe fn selected(list: HWND) -> Option<String> {
    let i = SendMessageW(list, LB_GETCURSEL, 0, 0);
    HITS.with_borrow(|v| v.get(i as usize).map(|a| a.path.clone()))
}
pub unsafe fn popup(h: HWND, anchor: HWND, items: &[String]) -> usize {
    let menu = CreatePopupMenu();
    for (i, item) in items.iter().enumerate() {
        if item.is_empty() {
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        } else {
            AppendMenuW(
                menu,
                MF_STRING,
                i + 1,
                wide(&item.replace('&', "&&")).as_ptr(),
            );
        }
    }
    let mut pos = RECT::default();
    GetWindowRect(anchor, &mut pos);
    let cmd = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_NONOTIFY,
        pos.left,
        pos.bottom,
        0,
        h,
        std::ptr::null(),
    );
    DestroyMenu(menu);
    cmd as usize
}
pub unsafe fn toggle_float(h: HWND, edit: HWND, original: &mut RECT) {
    if !ui::COMPACT.get() {
        ShowWindow(h, SW_RESTORE);
        GetWindowRect(h, original);
        ui::COMPACT.set(true);
        let mut work = RECT::default();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0);
        let x = work.left + (work.right - work.left - 830) / 2;
        SetWindowPos(h, HWND_TOPMOST, x, work.top + 80, 830, 390, SWP_SHOWWINDOW);
    } else {
        ui::COMPACT.set(false);
        SetWindowPos(
            h,
            HWND_NOTOPMOST,
            original.left,
            original.top,
            original.right - original.left,
            original.bottom - original.top,
            SWP_SHOWWINDOW,
        );
    }
    PostMessageW(h, ACTION, 10, 0);
    SetForegroundWindow(h);
    SetFocus(edit);
    SendMessageW(edit, EM_SETSEL, 0, -1);
}
pub unsafe fn library(
    h: HWND,
    anchor: HWND,
    db: &Path,
    key: &str,
    edit: HWND,
    list: HWND,
) -> anyhow::Result<String> {
    let mut entries = lines(db, key);
    let mut menu = vec![
        match key {
            "saved" => "Toggle current search   Ctrl+D",
            "favorites" => "Toggle selected path    Ctrl+B",
            _ => "Exclude selected folder",
        }
        .into(),
        String::new(),
    ];
    menu.extend(entries.clone());
    let action = popup(h, anchor, &menu);
    if action == 1 {
        let mut v = if key == "saved" {
            format!("{} {}", input(edit), NAV[ACTIVE.get() - 20].1)
                .trim()
                .to_owned()
        } else {
            selected(list).ok_or_else(|| anyhow::anyhow!("Select a result first"))?
        };
        if key == "exclude" {
            if !Path::new(&v).is_dir() {
                v = Path::new(&v).parent().unwrap().display().to_string();
            }
            if MessageBoxW(
                h,
                wide(&format!(
                    "Toggle exclusion for {v}? Rebuild to fully apply."
                ))
                .as_ptr(),
                w!("Index exclusions"),
                MB_OKCANCEL,
            ) != IDOK
            {
                return Ok(String::new());
            }
        }
        let added = toggle(db, key, &v)?;
        return Ok(if key == "exclude" {
            "Rebuild to apply changes"
        } else if added {
            "Saved"
        } else {
            "Removed"
        }
        .into());
    }
    if action > 2 {
        let v = entries.remove(action - 3);
        match key {
            "saved" => {
                PostMessageW(h, ACTION, 20, 0);
                label(edit, &v);
                SetFocus(edit);
            }
            "favorites" => {
                match MessageBoxW(
                    h,
                    wide(&format!(
                        "{v}\n\nShow in Explorer? Choose No to remove this favorite."
                    ))
                    .as_ptr(),
                    w!("Favorite"),
                    MB_YESNOCANCEL,
                ) {
                    IDNO => {
                        toggle(db, key, &v)?;
                        return Ok("Removed".into());
                    }
                    IDYES => reveal(&v)?,
                    _ => (),
                }
            }
            _ => {
                toggle(db, key, &v)?;
                return Ok("Removed. Rebuild to apply.".into());
            }
        }
    }
    Ok(String::new())
}
pub fn reveal(p: &str) -> anyhow::Result<()> {
    anyhow::ensure!(Path::new(p).exists(), "Path unavailable");
    std::process::Command::new(
        PathBuf::from(std::env::var_os("WINDIR").unwrap_or_default()).join("explorer.exe"),
    )
    .arg(format!("/select,{p}"))
    .spawn()?;
    Ok(())
}
