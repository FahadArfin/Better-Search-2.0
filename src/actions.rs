use super::*;
use std::path::Path;
pub unsafe fn selected(list: HWND) -> Option<String> {
    let i = SendMessageW(list, LB_GETCURSEL, 0, 0);
    HITS.with_borrow(|v| v.get(i as usize).map(|a| a.path.clone()))
}
pub unsafe fn popup(h: HWND, anchor: HWND, items: &[String]) -> usize {
    menu_at(h, anchor, items, None)
}

pub unsafe fn settings(
    h: HWND,
    anchor: HWND,
    items: &[String],
    logical: bool,
    quiet: bool,
) -> usize {
    let mut choices = items.to_vec();
    if !choices.is_empty() {
        choices.push(String::new());
    }
    let first = choices.len() + 1;
    choices.extend([
        "Storage size   On disk".into(),
        "Storage size   Logical".into(),
        format!("SSD-friendly mode   {}", if quiet { "On" } else { "Off" }),
        "Read / write activity".into(),
        "Full rebuild...".into(),
    ]);
    let cmd = menu_at(h, anchor, &choices, Some((first, logical)));
    if cmd >= first { 22 + cmd - first } else { cmd }
}

unsafe fn menu_at(h: HWND, anchor: HWND, items: &[String], radio: Option<(usize, bool)>) -> usize {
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
    if let Some((first, logical)) = radio {
        let first = first as u32;
        CheckMenuRadioItem(
            menu,
            first,
            first + 1,
            first + u32::from(logical),
            MF_BYCOMMAND,
        );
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
#[derive(Default)]
pub struct Compact {
    original: RECT,
    maximized: bool,
    motion: Option<(Instant, RECT, RECT, i32)>,
}
fn ease(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
impl Compact {
    pub unsafe fn toggle(&mut self, h: HWND, edit: HWND) {
        let mut from = RECT::default();
        GetWindowRect(h, &mut from);
        let compact = !ui::COMPACT.get();
        ui::COMPACT.set(compact);
        let to = if compact {
            if self.motion.is_none() {
                self.original = from;
                self.maximized = IsZoomed(h) != 0;
                if self.maximized {
                    SendMessageW(h, WM_SETREDRAW, 0, 0);
                    ShowWindow(h, SW_RESTORE);
                    SetWindowPos(
                        h,
                        nil(),
                        from.left,
                        from.top,
                        from.right - from.left,
                        from.bottom - from.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    SendMessageW(h, WM_SETREDRAW, 1, 0);
                }
            }
            let mut monitor = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut monitor);
            let work = monitor.rcWork;
            ui::rect(
                work.left + (work.right - work.left - 830) / 2,
                work.top + 80,
                830,
                390,
            )
        } else {
            self.original
        };
        SetWindowPos(
            h,
            if compact {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            },
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        let mut enabled = 0i32;
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        );
        self.motion = Some((Instant::now(), from, to, ui::left()));
        if enabled == 0 || SetTimer(h, 7, 15, None) == 0 {
            self.frame(h, true);
        }
        SetForegroundWindow(h);
        SetFocus(edit);
        SendMessageW(edit, EM_SETSEL, 0, -1);
    }
    pub unsafe fn frame(&mut self, h: HWND, skip: bool) {
        let Some((now, a, b, start)) = self.motion else {
            return;
        };
        let t = if skip {
            1.
        } else {
            ease(now.elapsed().as_secs_f32() / 0.245)
        };
        let lerp = |x: i32, y: i32| x + ((y - x) as f32 * t).round() as i32;
        ui::SIDE.set(lerp(start, if ui::COMPACT.get() { 0 } else { 188 }));
        let x = lerp(a.left, b.left);
        let y = lerp(a.top, b.top);
        SetWindowPos(
            h,
            nil(),
            x,
            y,
            lerp(a.right, b.right) - x,
            lerp(a.bottom, b.bottom) - y,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOCOPYBITS | SWP_NOREDRAW,
        );
        if t >= 1. {
            KillTimer(h, 7);
            self.motion = None;
            if !ui::COMPACT.get() && self.maximized {
                ShowWindow(h, SW_MAXIMIZE);
            }
        }
        PostMessageW(h, ACTION, 10, 0);
    }
}
#[test]
fn compact_timing() {
    assert_eq!(ease(0.), 0.);
    assert_eq!(ease(0.5), 0.5);
    assert_eq!(ease(1.1), 1.);
    assert!(ease(0.1) < 0.1 && ease(0.9) > 0.9);
}
pub unsafe fn library(
    h: HWND,
    anchor: HWND,
    db: &Path,
    key: &str,
    edit: HWND,
    list: HWND,
    drive_scope: &mut String,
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
            scoped(&input(edit), drive_scope)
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
                drive_scope.clear();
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
