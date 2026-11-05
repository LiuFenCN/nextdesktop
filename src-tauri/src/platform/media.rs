//! Now-playing probe + media-key sender, pure Win32.
//!
//! Track names come from window titles, not from SystemMediaTransportControls:
//! SMTC is WinRT, and this crate deliberately talks to the shell through raw
//! FFI. A player's title bar is the string it already maintains for the taskbar,
//! so the probe is one `EnumWindows` pass. The price is that it is a *guess* —
//! a paused player still advertises its last track, so nothing here claims to
//! know the play/pause state.
//!
//! Media keys are `WM_APPCOMMAND`, which classic players (foobar, iTunes, VLC,
//! PotPlayer, AIMP, Windows Media Player) handle even in the background.
//! Browsers and Store apps route real media keys through SMTC instead and ignore
//! `WM_APPCOMMAND`; when no titled player window can be found we broadcast the
//! command rather than silently doing nothing.

type HWND = isize;
type BOOL = i32;

/// `WM_APPCOMMAND` command codes (HIWORD of wParam).
const APPCOMMAND_MEDIA_PLAY_PAUSE: usize = 14;
const APPCOMMAND_MEDIA_PREVIOUSTRACK: usize = 12;
const APPCOMMAND_MEDIA_NEXTTRACK: usize = 11;
const APPCOMMAND_MEDIA_STOP: usize = 13;
const WM_APPCOMMAND: u32 = 0x0319;
/// Post-sends to every top-level window.
const HWND_BROADCAST: HWND = 0xFFFF;

#[link(name = "user32")]
extern "system" {
    fn EnumWindows(
        cb: Option<unsafe extern "system" fn(HWND, isize) -> BOOL>,
        lparam: isize,
    ) -> BOOL;
    fn GetWindowTextW(hwnd: HWND, buf: *mut u16, max: i32) -> i32;
    fn IsWindowVisible(hwnd: HWND) -> BOOL;
    fn GetForegroundWindow() -> HWND;
    fn PostMessageW(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> BOOL;
}

/// Players and sites whose title suffix identifies them as a media surface.
/// Lowercased: matching is case-insensitive because browsers localise some of
/// these ("- Mozilla Firefox" vs "- Firefox 浏览器").
const PLAYERS: [&str; 18] = [
    "spotify",
    "foobar",
    "aimp",
    "itunes",
    "apple music",
    "vlc media player",
    "potplayer",
    "kmplayer",
    "windows media player",
    "groove 音乐",
    "musicbee",
    "mediamonkey",
    "网易云音乐",
    "qq音乐",
    "酷狗音乐",
    "酷我音乐",
    "千千静听",
    "mpv",
];
/// Not players, but the suffix a browser or web player leaves on the title.
const SITES: [&str; 12] = [
    "youtube",
    "bilibili",
    "哔哩哔哩",
    "soundcloud",
    "bandcamp",
    "netease",
    "mozilla firefox",
    "firefox",
    "google chrome",
    "chrome",
    "microsoft edge",
    "edge",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NowPlaying {
    /// Window the transport command should go to.
    pub hwnd: isize,
    /// Song / video title with the app and site suffix stripped.
    pub label: String,
    /// Which app advertised it, for the log line.
    pub app: String,
}

struct Scan {
    fg: HWND,
    /// `score` keeps the foreground player over a background one; ties go to the
    /// first hit, and `EnumWindows` walks in z-order, so the top-most player wins.
    score: u8,
    best: Option<NowPlaying>,
}

/// First known media app mentioned anywhere in the title.
fn known_app(title: &str) -> Option<&'static str> {
    let lower = title.to_lowercase();
    PLAYERS
        .iter()
        .chain(SITES.iter())
        .copied()
        .find(|k| lower.contains(*k))
}

/// Drop trailing " - <app>" / " - <site>" segments, inner whitespace included,
/// so "歌 - 歌手 - Spotify" and "歌 - YouTube - Google Chrome" both end up as
/// "歌 - 歌手" / "歌".
fn strip_suffix(title: &str) -> String {
    let mut out = title.trim().to_string();
    loop {
        let Some((head, tail)) = out.rsplit_once(['-', '—', '–']) else {
            break;
        };
        if known_app(tail.trim()).is_none() {
            break;
        }
        out = head.trim_end().to_string();
    }
    out
}

unsafe extern "system" fn probe(hwnd: HWND, data: isize) -> BOOL {
    if IsWindowVisible(hwnd) == 0 {
        return 1;
    }
    let Some(scan) = (data as *mut Scan).as_mut() else {
        return 0;
    };
    let mut buf = [0u16; 256];
    let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if n <= 0 {
        return 1;
    }
    let title = String::from_utf16_lossy(&buf[..n as usize]);
    let Some(app) = known_app(&title) else {
        return 1;
    };
    // A player window with no separator is just the app name — nothing playing.
    if !title.contains(['-', '—', '–']) {
        return 1;
    }
    let score = if hwnd == scan.fg { 2 } else { 1 };
    if score > scan.score {
        scan.score = score;
        scan.best = Some(NowPlaying {
            hwnd,
            label: strip_suffix(&title),
            app: app.to_string(),
        });
    }
    1
}

/// The top-most (preferring foreground) window whose title names a known
/// player, browser or web player.
pub fn now_playing() -> Option<NowPlaying> {
    let mut scan = Scan {
        fg: unsafe { GetForegroundWindow() },
        score: 0,
        best: None,
    };
    unsafe {
        EnumWindows(Some(probe), (&mut scan as *mut Scan) as isize);
    }
    scan.best.filter(|n| !n.label.is_empty())
}

/// `prev` | `toggle` | `next` | `stop` — the four transport keys the dock draws.
fn command_code(cmd: &str) -> Option<usize> {
    match cmd {
        "prev" => Some(APPCOMMAND_MEDIA_PREVIOUSTRACK),
        "toggle" => Some(APPCOMMAND_MEDIA_PLAY_PAUSE),
        "next" => Some(APPCOMMAND_MEDIA_NEXTTRACK),
        "stop" => Some(APPCOMMAND_MEDIA_STOP),
        _ => None,
    }
}

/// Post a media key. The target is probed at press time, not from a cached
/// hwnd — the player may have closed since the last repaint. With no player
/// window in sight the command goes to the top-level broadcast instead, which
/// is what every classic player listens to.
pub fn send_command(cmd: &str) -> Result<(), String> {
    let code = command_code(cmd).ok_or_else(|| format!("未知媒体命令: {cmd}"))?;
    let target = now_playing().map(|n| n.hwnd);
    let hwnd = target.unwrap_or(HWND_BROADCAST);
    // wParam HIWORD carries the command; lParam's LOWORD is the device and
    // HIWORD the verb, both 0 for a synthetic key press.
    let posted = unsafe { PostMessageW(hwnd, WM_APPCOMMAND, code << 16, 0) };
    if posted == 0 {
        return Err(format!("媒体命令投递失败: {cmd}"));
    }
    crate::blog(&match target {
        Some(h) => format!("media: {cmd} → hwnd {h:#x}"),
        None => format!("media: {cmd} → 广播（没有可识别的播放器窗口）"),
    });
    Ok(())
}

#[cfg(test)]
mod media_tests {
    use super::*;

    #[test]
    fn strip_suffix_removes_app_and_site_tail() {
        assert_eq!(
            strip_suffix("Bohemian Rhapsody - Queen - Spotify"),
            "Bohemian Rhapsody - Queen"
        );
        assert_eq!(strip_suffix("某视频 - YouTube - Google Chrome"), "某视频");
        assert_eq!(
            strip_suffix("README - File Explorer"),
            "README - File Explorer"
        );
        // Whitespace around the separator must not defeat the strip.
        assert_eq!(
            strip_suffix("Song - Artist  -  foobar2000  "),
            "Song - Artist"
        );
    }

    #[test]
    fn only_known_media_apps_count() {
        assert!(known_app("Song - Artist - Mozilla Firefox").is_some());
        assert!(known_app("网易云音乐").is_some());
        assert!(known_app("notes.md - Notepad").is_none());
    }

    #[test]
    fn unknown_command_is_rejected_before_any_post() {
        assert!(send_command("volume_up").is_err());
    }
}
