use super::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};

pub enum Command {
    Toggle,
    Seek(u32),
    Volume(u32),
    Resize,
}
pub struct State {
    pub playing: bool,
    pub position: u32,
    pub time: String,
}
pub struct Session(mpsc::Sender<Command>);
impl Session {
    pub fn start(
        path: String,
        seq: usize,
        surface: HWND,
        parent: HWND,
        out: mpsc::Sender<Event>,
        volume: u32,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let (surface, parent) = (surface as usize, parent as usize);
        thread::spawn(move || unsafe {
            let publish = |state| {
                let _ = out.send(Event::Playback(seq, state));
                PostMessageW(parent as HWND, WM_TIMER, 1, 0);
            };
            if RoInitialize(RO_INIT_MULTITHREADED).is_err() {
                publish(Err("Could not start Windows media playback.".into()));
                return;
            }
            if let Err(e) = run(&path, surface as HWND, rx, volume, |v| publish(Ok(v))) {
                publish(Err(format!(
                    "Video unavailable. Check the file and installed codecs.\r\n\r\n{e}"
                )));
            }
            RoUninitialize();
        });
        Self(tx)
    }
    pub fn send(&self, cmd: Command) {
        let _ = self.0.send(cmd);
    }
}

// Resolve the optional Windows media component only on Play. Windows N
// installations without the media pack can still use all other features.
unsafe fn open(path: &str, window: HWND) -> anyhow::Result<IMFPMediaPlayer> {
    use windows::core::{HRESULT, PCWSTR};
    type Create = unsafe extern "system" fn(
        PCWSTR,
        i32,
        i32,
        *mut std::ffi::c_void,
        HWND,
        *mut Option<IMFPMediaPlayer>,
    ) -> HRESULT;
    static FACTORY: std::sync::OnceLock<Option<Create>> = std::sync::OnceLock::new();
    let create = FACTORY
        .get_or_init(|| {
            let module = LoadLibraryExW(w!("mfplay.dll"), nil(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            if module.is_null() {
                return None;
            }
            GetProcAddress(module, c"MFPCreateMediaPlayer".as_ptr().cast())
                .map(|p| std::mem::transmute::<unsafe extern "system" fn() -> isize, Create>(p))
        })
        .ok_or_else(|| anyhow::anyhow!("Windows Media Feature Pack is unavailable."))?;
    let mut player = None;
    create(
        PCWSTR(wide(path).as_ptr()),
        0,
        MFP_OPTION_FREE_THREADED_CALLBACK.0,
        nil(),
        window,
        &mut player,
    )
    .ok()?;
    player.ok_or_else(|| anyhow::anyhow!("No media player"))
}

struct Player(IMFPMediaPlayer);
impl Drop for Player {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.Shutdown();
        }
    }
}
fn elapsed(t: i64) -> String {
    let seconds = t.max(0) / 10_000_000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}
unsafe fn run(
    path: &str,
    window: HWND,
    rx: mpsc::Receiver<Command>,
    volume: u32,
    notify: impl Fn(State),
) -> anyhow::Result<()> {
    let guard = Player(open(path, window)?);
    let player = &guard.0;
    let unit = &MFP_POSITIONTYPE_100NS;
    for _ in 0..80 {
        if player.GetState()? != MFP_MEDIAPLAYER_STATE_EMPTY {
            break;
        }
        if let Err(mpsc::RecvTimeoutError::Disconnected) =
            rx.recv_timeout(Duration::from_millis(50))
        {
            return Ok(());
        }
    }
    let duration = i64::try_from(&player.GetDuration(unit)?)?;
    anyhow::ensure!(duration > 0, "Missing video duration");
    let mut size = windows::Win32::Foundation::SIZE::default();
    player.GetNativeVideoSize(Some(&mut size), None)?;
    anyhow::ensure!(size.cx > 0 && size.cy > 0, "Missing video stream");
    let mut level = volume;
    // Do not start a player that was closed while the codec loaded.
    loop {
        match rx.try_recv() {
            Ok(Command::Volume(v)) => level = v,
            Ok(_) => (),
            Err(mpsc::TryRecvError::Empty) => break,
            Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
        }
    }
    let _ = player.SetVolume(level as f32 / 100.);
    player.Play()?;
    loop {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, nil(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        match rx.recv_timeout(Duration::from_millis(120)) {
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
            Ok(Command::Resize) => {
                let _ = player.UpdateVideo();
                continue;
            }
            Ok(Command::Toggle) => {
                if player.GetState()? == MFP_MEDIAPLAYER_STATE_PLAYING {
                    player.Pause()?;
                } else {
                    player.Play()?;
                }
            }
            Ok(Command::Volume(v)) => {
                let _ = player.SetVolume(v as f32 / 100.);
            }
            Ok(Command::Seek(v)) => {
                let target = (duration / 1000) * v.min(999) as i64;
                player.SetPosition(unit, &PROPVARIANT::from(target))?;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        let position = player
            .GetPosition(unit)
            .ok()
            .and_then(|p| i64::try_from(&p).ok())
            .unwrap_or(0)
            .clamp(0, duration);
        notify(State {
            playing: player.GetState()? == MFP_MEDIAPLAYER_STATE_PLAYING,
            position: (1000. * position as f64 / duration as f64) as u32,
            time: format!("{} / {}", elapsed(position), elapsed(duration)),
        });
    }
}

#[test]
fn timestamps() {
    assert_eq!(elapsed(125 * 10_000_000), "2:05");
    assert_eq!(elapsed(0), "0:00");
}
