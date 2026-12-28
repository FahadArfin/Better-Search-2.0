use super::*;

// A single layered child composites the whole transport over Media Foundation's
// video surface. Leave native buttons and sliders in charge of accessibility.
unsafe extern "system" fn relay(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND | WM_DRAWITEM | WM_NOTIFY | WM_HSCROLL | WM_CTLCOLORSTATIC => {
            SendMessageW(GetParent(h), msg, w, l)
        }
        WM_CLOSE => PostMessageW(GetParent(h), ACTION, 97, 0) as _,
        WM_ERASEBKGND => {
            let dc = w as HDC;
            let mut r = RECT::default();
            GetClientRect(h, &mut r);
            ui::fill(dc, r, ui::colors()[1], 0);
            1
        }
        _ => DefWindowProcW(h, msg, w, l),
    }
}

const MAX_ALPHA: u8 = 226;
const FADE_TIMER: usize = 8;
const IDLE_TIMER: usize = 9;

pub struct Overlay {
    parent: HWND,
    screen: HWND,
    bar: HWND,
    popup: HWND,
    alpha: u8,
    fade: Option<(Instant, u8, u8)>,
    animate: bool,
    last: Option<(i32, i32, bool)>,
}

impl Overlay {
    pub unsafe fn new(parent: HWND, screen: HWND, buttons: &[HWND]) -> anyhow::Result<Self> {
        let instance = GetModuleHandleW(nil());
        let class = WNDCLASSW {
            lpfnWndProc: Some(relay),
            hInstance: instance,
            hCursor: LoadCursorW(nil(), IDC_ARROW),
            lpszClassName: w!("BetterVideoOverlay"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let popup = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.lpszClassName,
            w!("Video fullscreen"),
            WS_POPUP | WS_CLIPCHILDREN,
            0,
            0,
            1,
            1,
            parent,
            nil(),
            instance,
            nil(),
        );
        let bar = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_CONTROLPARENT,
            class.lpszClassName,
            w!("Playback"),
            WS_CHILD | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
            0,
            0,
            1,
            1,
            parent,
            98usize as _,
            instance,
            nil(),
        );
        anyhow::ensure!(
            !popup.is_null()
                && !bar.is_null()
                && SetLayeredWindowAttributes(bar, 0, MAX_ALPHA, LWA_ALPHA) != 0,
            "Could not initialize playback overlay"
        );
        for &b in buttons {
            SetParent(b, bar);
        }
        let mut enabled = 1i32;
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        );
        Ok(Self {
            parent,
            screen,
            bar,
            popup,
            alpha: MAX_ALPHA,
            fade: None,
            animate: enabled != 0,
            last: None,
        })
    }

    pub unsafe fn fullscreen(&self) -> bool {
        GetParent(self.screen) == self.popup
    }

    pub unsafe fn toggle(&mut self) {
        let exiting = self.fullscreen();
        label(
            GetDlgItem(self.bar, 96),
            if !exiting {
                "Exit fullscreen"
            } else if ui::THEATER.get() {
                "Shrink video"
            } else {
                "Expand video"
            },
        );
        let target = if exiting { self.parent } else { self.popup };
        if !exiting {
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(
                MonitorFromWindow(self.parent, MONITOR_DEFAULTTONEAREST),
                &mut info,
            ) == 0
            {
                return;
            }
            let r = info.rcMonitor;
            SetWindowPos(
                target,
                HWND_TOP,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOACTIVATE,
            );
        }
        SetParent(self.screen, target);
        SetParent(self.bar, target);
        SetWindowPos(
            self.bar,
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        ShowWindow(self.popup, if exiting { SW_HIDE } else { SW_SHOW });
        SetActiveWindow(target);
        SetFocus(self.screen);
        self.reveal();
        PostMessageW(self.parent, ACTION, 10, 0);
    }

    pub unsafe fn reset(&mut self) {
        if !ui::VIDEO.get() {
            return;
        }
        if self.fullscreen() {
            self.toggle();
        }
        KillTimer(self.parent, IDLE_TIMER);
        KillTimer(self.parent, FADE_TIMER);
        self.last = None;
        self.fade = None;
        self.set_alpha(MAX_ALPHA);
        ShowWindow(self.bar, SW_HIDE);
    }

    pub unsafe fn place(&self, area: RECT, visible: bool) {
        if !visible {
            ShowWindow(self.bar, SW_HIDE);
            return;
        }
        let width = area.right - area.left;
        let inset = if width > 400 { 12 } else { 4 };
        let w = (width - 2 * inset).min(800);
        let x = area.left + (width - w) / 2;
        let bottom = area.bottom - inset;
        let vol = (w - 222).clamp(40, 100);
        let speaker = w - 38 - vol - 32;

        for (id, x, y, width, height) in [
            (93, 4, 0, w - 8, 24),
            (91, 4, 23, 38, 38),
            (92, 48, 23, speaker - 48, 38),
            (95, speaker, 23, 32, 38),
            (94, speaker + 32, 30, vol, 24),
            (96, w - 34, 23, 32, 38),
        ] {
            SetWindowPos(
                GetDlgItem(self.bar, id),
                HWND_TOP,
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }

        SetWindowPos(
            self.bar,
            HWND_TOP,
            x,
            bottom - 64,
            w,
            64,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        // Populate the layered backing surface on first show, before any hover events.
        for id in 91..=96 {
            RedrawWindow(
                GetDlgItem(self.bar, id),
                nil(),
                nil(),
                RDW_INVALIDATE | RDW_ERASE | RDW_UPDATENOW,
            );
        }
        RedrawWindow(
            self.bar,
            nil(),
            nil(),
            RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW,
        );
    }
    unsafe fn set_alpha(&mut self, alpha: u8) {
        self.alpha = alpha;
        SetLayeredWindowAttributes(self.bar, 0, alpha, LWA_ALPHA);
    }
    unsafe fn transition(&mut self, target: u8) {
        if self.fade.is_some_and(|(_, _, end)| end == target) {
            return;
        }
        if !self.animate || target == self.alpha || SetTimer(self.parent, FADE_TIMER, 15, None) == 0
        {
            KillTimer(self.parent, FADE_TIMER);
            self.fade = None;
            self.set_alpha(target);
        } else {
            self.fade = Some((Instant::now(), self.alpha, target));
        }
    }
    pub unsafe fn reveal(&mut self) {
        SetTimer(self.parent, IDLE_TIMER, 2000, None);
        if self.alpha != MAX_ALPHA || self.fade.is_some() {
            self.transition(MAX_ALPHA);
        }
    }
    unsafe fn hide(&mut self) {
        KillTimer(self.parent, IDLE_TIMER);
        if IsChild(self.bar, GetCapture()) != 0 {
            self.reveal();
            return;
        }
        if self.alpha != 0 || self.fade.is_some() {
            self.transition(0);
        }
    }

    pub unsafe fn handle(&mut self, m: &MSG, playing: bool) -> bool {
        if m.message == WM_TIMER && m.hwnd == self.parent {
            match m.wParam {
                FADE_TIMER => {
                    if let Some((start, from, to)) = self.fade {
                        let t = start.elapsed().as_secs_f32() / if to == 0 { 0.26 } else { 0.13 };
                        self.set_alpha(interpolate(from, to, t));
                        if t >= 1. {
                            self.fade = None;
                            KillTimer(self.parent, FADE_TIMER);
                        }
                    }
                    return true;
                }
                IDLE_TIMER => {
                    if playing {
                        self.hide();
                    }
                    return true;
                }
                _ => {}
            }
        }
        if !playing {
            return false;
        }
        let inside = m.hwnd == self.screen || m.hwnd == self.bar || IsChild(self.bar, m.hwnd) != 0;
        match m.message {
            WM_MOUSEMOVE | WM_NCMOUSEMOVE if self.last != Some((m.pt.x, m.pt.y, inside)) => {
                self.last = Some((m.pt.x, m.pt.y, inside));
                if inside {
                    self.reveal();
                    let mut t = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as _,
                        dwFlags: TME_LEAVE,
                        hwndTrack: m.hwnd,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut t);
                } else {
                    self.hide();
                }
            }
            WM_MOUSELEAVE if inside => {
                let mut point = POINT::default();
                let mut r = RECT::default();
                if GetCursorPos(&mut point) != 0
                    && GetWindowRect(self.screen, &mut r) != 0
                    && PtInRect(&r, point) == 0
                {
                    self.hide();
                }
            }
            WM_LBUTTONDOWN | WM_KEYDOWN if inside => self.reveal(),
            _ => {}
        }
        false
    }
}

fn interpolate(from: u8, to: u8, t: f32) -> u8 {
    let t = t.clamp(0., 1.);
    (from as f32 + (to as f32 - from as f32) * t * t * (3. - 2. * t)).round() as u8
}
#[test]
fn reversible_fade() {
    assert_eq!(interpolate(MAX_ALPHA, 0, 0.), MAX_ALPHA);
    assert_eq!(interpolate(MAX_ALPHA, 0, 1.1), 0);
    let mid = interpolate(MAX_ALPHA, 0, 0.5);
    assert_eq!(mid, 113);
    assert_eq!(interpolate(mid, MAX_ALPHA, 0.), mid);
}
