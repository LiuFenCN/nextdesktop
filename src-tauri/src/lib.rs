#[cfg(windows)]
pub mod audio; // `pub` for the mixer_dump diagnostic example
#[cfg(windows)]
mod box_watch;
mod config;
mod desktop_boxes;
pub mod desktop_shell; // `pub` for the icon_probe diagnostic example
pub mod dock; // `pub` for the dock_icons diagnostic example
mod dock_native;
mod fx;
#[cfg(windows)]
mod hotkey;
#[cfg(windows)]
mod ime;
pub mod netinfo; // `pub` for the net_probe diagnostic example
mod paths;
pub mod platform; // `pub` for the vol_check diagnostic example
pub mod shell_ops;
mod shell_menu;
mod snap;
mod theme;
mod tray_watch;
mod wallpaper;
mod weather;
mod weather_geo;
mod widgets;
mod widget_windows;
mod box_windows;
mod hud_window;
mod box_resize_ghost;
pub mod wifi;
#[cfg(windows)]
mod thumb_win; // shell thumbnail provider for box covers
mod win32;

use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State};

#[derive(Default)]
pub struct AppState {
    pub spike: Mutex<platform::SpikeState>,
    pub wallpaper: Mutex<wallpaper::WallpaperState>,
    pub video: Mutex<wallpaper::VideoCtrl>,
    pub program: Mutex<wallpaper::ProgramCtrl>,
    pub program_clips: Mutex<Vec<wallpaper::ProgramClipInfo>>,
    pub fx: Mutex<fx::FxState>,
    pub weather: Mutex<Option<weather::WeatherSnapshotDto>>,
    #[cfg(windows)]
    pub rain: Mutex<platform::RainOverlay>,
    #[cfg(windows)]
    pub compositor: Mutex<platform::WallpaperCompositor>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyWallpaperRequest {
    pub kind: String,
    pub path: String,
}

fn emit_fx(app: &AppHandle, config: &serde_json::Value) {
    let _ = app.emit("fx://config", config.clone());
}

fn emit_wallpaper(app: &AppHandle, payload: &serde_json::Value) {
    let _ = app.emit("wallpaper://changed", payload.clone());
}

fn emit_video(app: &AppHandle, ctrl: &wallpaper::VideoCtrl) {
    let _ = app.emit("wallpaper://video", ctrl.clone());
}
fn emit_program(app: &AppHandle, ctrl: &wallpaper::ProgramCtrl) {
    let _ = app.emit("wallpaper://program", ctrl.clone());
}

fn emit_program_clips(app: &AppHandle, clips: &[wallpaper::ProgramClipInfo]) {
    let _ = app.emit("wallpaper://program-clips", clips);
}

fn emit_boxes(app: &AppHandle) {
    let file = desktop_boxes::load_boxes();
    let enabled = file.layer_enabled;
    let hide_icons = file.hide_icons;
    let _ = app.emit(
        "boxes://changed",
        serde_json::json!({ "ok": true, "layerEnabled": enabled, "hideIcons": hide_icons }),
    );
    let _ = app.emit(
        "boxes://state",
        serde_json::json!({ "layerEnabled": enabled, "hideIcons": hide_icons }),
    );
}

fn emit_widgets(app: &AppHandle) {
    let file = widgets::load_widgets();
    let enabled = file.layer_enabled;
    let _ = app.emit(
        "widgets://changed",
        serde_json::json!({ "ok": true, "layerEnabled": enabled }),
    );
    let _ = app.emit("widgets://state", serde_json::json!({ "layerEnabled": enabled }));
}

#[tauri::command]
async fn weather_layer_start(
    app: AppHandle,
    _state: State<'_, AppState>,
    res: String,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        platform::weather_layer_start(&app, &state, &res)
    })
    .await
    .map_err(|e| format!("天气层启动失败: {e}"))?
}

#[tauri::command]
async fn weather_layer_stop(app: AppHandle, _state: State<'_, AppState>) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        platform::weather_layer_stop(&app, &state)
    })
    .await
    .map_err(|e| format!("天气层关闭失败: {e}"))?
}

/// Make the live weather layer visible *right now*, without rebuilding it:
/// show it if something hid it and put it back into its slot above the desktop.
/// The settings panel calls this after 叠加模式 changes — switching 壁纸层 ↔
/// 沉浸 used to leave the user staring at a bare wallpaper until the weather
/// was switched off and on again.
///
/// If the layer is not running at all but the 天气层 is enabled in the config
/// (some earlier failure left it stopped), it is restarted, because a mode
/// switch that leaves the weather invisible is exactly the complaint this
/// command exists for. When the user has turned the 天气层 off, it stays off.
#[tauri::command]
async fn weather_layer_reassert(app: AppHandle, _state: State<'_, AppState>) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let running = {
            let rain = state.rain.lock().unwrap();
            rain.reassert()
        };
        match running {
            Some(msg) => Ok(msg),
            None => {
                let cfg = crate::config::load();
                if !cfg.weather.enabled {
                    return Ok("off".to_string());
                }
                platform::weather_layer_start(&app, &state, "1080p").map(|m| {
                    format!("restarted: {m}")
                })
            }
        }
    })
    .await
    .map_err(|e| format!("天气层刷新失败: {e}"))?
}

#[tauri::command]
fn weather_occluders() -> serde_json::Value {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, serde_json::Value)>> = Mutex::new(None);
    if let Ok(mut g) = CACHE.lock() {
        if let Some((at, val)) = g.clone() {
            if at.elapsed() < Duration::from_millis(400) {
                return val;
            }
        }
        let (rects, taskbar_h) = platform::weather_occluders();
        let val = serde_json::json!({
            "rects": rects,
            "taskbarHeight": taskbar_h,
        });
        *g = Some((Instant::now(), val.clone()));
        return val;
    }
    serde_json::json!({ "rects": [], "taskbarHeight": 48 })
}

#[tauri::command]
async fn wallpaper_apply(
    app: AppHandle,
    _state: State<'_, AppState>,
    request: ApplyWallpaperRequest,
) -> Result<serde_json::Value, String> {
    // Only create engine WebView for video/web/program; images use system wallpaper.
    let kind = request.kind.clone();
    if kind == "video" || kind == "web" || kind == "program" {
        platform::ensure_wallpaper(&app)?;
    }
    // SPI + registry must never run on the WebView IPC thread — that froze
    // the whole UI (and the cursor) during wallpaper switches.
    let payload = tauri::async_runtime::spawn_blocking(move || {
        // State cannot cross threads; re-enter via AppHandle.
        let state = app.state::<AppState>();
        wallpaper::apply(&app, &state, request)
    })
    .await
    .map_err(|e| format!("壁纸应用任务失败: {e}"))??;
    Ok(payload)
}

/// Video wallpaper playback state, as the engine and the panel both see it.
#[tauri::command]
fn wallpaper_video_get(state: State<'_, AppState>) -> wallpaper::VideoCtrl {
    state.video.lock().unwrap().clone()
}

/// `None` = leave as-is, so a panel that only has a play button cannot reset
/// the volume the user set from the other one.
#[tauri::command]
fn wallpaper_video_set(
    app: AppHandle,
    state: State<'_, AppState>,
    playing: Option<bool>,
    muted: Option<bool>,
    volume: Option<u32>,
) -> wallpaper::VideoCtrl {
    let ctrl = {
        let mut guard = state.video.lock().unwrap();
        if let Some(v) = playing {
            guard.playing = v;
        }
        if let Some(v) = muted {
            guard.muted = v;
        }
        if let Some(v) = volume {
            guard.volume = v.min(100);
        }
        guard.clone()
    };
    emit_video(&app, &ctrl);
    ctrl
}

#[tauri::command]
fn wallpaper_program_get(state: State<'_, AppState>) -> wallpaper::ProgramCtrl {
    state.program.lock().unwrap().clone()
}

/// 动画控件：None = 不改该项，面板可只传发生变化的那一项。
#[tauri::command]
fn wallpaper_program_set(
    app: AppHandle,
    state: State<'_, AppState>,
    playing: Option<bool>,
    speed: Option<f32>,
    rotate: Option<bool>,
    clip: Option<String>,
    reset: Option<bool>,
    pos_x: Option<f32>,
    pos_y: Option<f32>,
    rot_y: Option<f32>,
    scale: Option<f32>,
    // false = 滑块拖动中的实时预览（只更新内存并广播，不写盘）；
    // 松开滑块/重置时传 true（或省略）把摆放写进 config。
    persist: Option<bool>,
) -> wallpaper::ProgramCtrl {
    let mut transform_touched = false;
    let ctrl = {
        let mut guard = state.program.lock().unwrap();
        if let Some(v) = playing {
            guard.playing = v;
        }
        if let Some(v) = speed {
            guard.speed = v.clamp(0.25, 2.0);
        }
        if let Some(v) = rotate {
            guard.auto_rotate = v;
        }
        if let Some(v) = clip {
            guard.clip = v;
        }
        if reset == Some(true) {
            guard.camera_rev = guard.camera_rev.wrapping_add(1);
        }
        if let Some(v) = pos_x {
            guard.pos_x = v.clamp(-2.5, 2.5);
            transform_touched = true;
        }
        if let Some(v) = pos_y {
            guard.pos_y = v.clamp(-2.5, 2.5);
            transform_touched = true;
        }
        if let Some(v) = rot_y {
            guard.rot_y = v;
            transform_touched = true;
        }
        if let Some(v) = scale {
            guard.scale = v.clamp(0.3, 3.0);
            transform_touched = true;
        }
        if transform_touched {
            let t = guard.transform();
            guard.set_transform(t);
        }
        guard.clone()
    };
    if transform_touched && persist.unwrap_or(true) {
        let key = {
            let wp = state.wallpaper.lock().unwrap();
            if wp.current.kind == "program" && !wp.current.path.is_empty() {
                Some(wp.current.path.clone())
            } else {
                None
            }
        };
        if let Some(path) = key {
            config::save_program_transform(&path, ctrl.transform());
        }
    }
    emit_program(&app, &ctrl);
    ctrl
}

#[tauri::command]
fn wallpaper_program_clips_get(state: State<'_, AppState>) -> Vec<wallpaper::ProgramClipInfo> {
    state.program_clips.lock().unwrap().clone()
}

#[tauri::command]
fn wallpaper_program_clips_set(
    app: AppHandle,
    state: State<'_, AppState>,
    clips: Vec<wallpaper::ProgramClipInfo>,
) -> Vec<wallpaper::ProgramClipInfo> {
    *state.program_clips.lock().unwrap() = clips.clone();
    emit_program_clips(&app, &clips);
    clips
}
#[tauri::command]
fn wallpaper_current(state: State<'_, AppState>) -> serde_json::Value {
    let wp = state.wallpaper.lock().unwrap();
    serde_json::to_value(wp.current.clone())
        .unwrap_or_else(|_| serde_json::json!({ "kind": "gradient", "path": "" }))
}

/// The action library of a program wallpaper, straight from
/// `<package>/clips/index.json` — one small JSON read instead of parsing every
/// GLB in the folder.
#[tauri::command]
fn program_clips_list(path: String) -> Vec<wallpaper::ClipIndexEntry> {
    wallpaper::read_clip_index(&path)
}

/// Persist a rendered preview for a program wallpaper.
///
/// The payload is a `data:image/png;base64,…` URL produced by a canvas (the
/// settings page renders the GLB offscreen, the wallpaper page captures its own
/// NPR frame). Written as PNG so the character keeps its transparent cut-out.
#[tauri::command]
fn program_preview_save(path: String, data_url: String) -> Result<String, String> {
    let body = data_url
        .split_once(',')
        .map(|(_, b)| b)
        .unwrap_or(data_url.as_str());
    let png = base64_decode(body).ok_or_else(|| "预览数据不是合法 base64".to_string())?;
    if png.len() < 128 {
        return Err("预览数据为空".into());
    }
    config::save_program_preview(&path, &png)
}

/// Minimal base64 decoder — the only reason to avoid a crate here is that this
/// is the single place in the app that needs one.
fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4 + 3);
    let mut buf: u32 = 0;
    let mut bits = 0u32;
    for b in input.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' | b' ' | b'\t' => continue,
            _ => return None,
        } as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

/// The HUD page measures its own content and asks for a window that fits.
#[tauri::command]
fn hud_resize(app: AppHandle, width: f64, height: f64) -> Result<(), String> {
    hud_window::resize(&app, width, height)
}

/// Make sure the control bar matches the current wallpaper (used when the HUD
/// page boots and after a wallpaper change it did not see).
#[tauri::command]
fn hud_sync(app: AppHandle) {
    hud_window::sync(&app);
}

/// Mean luminance of the wallpaper currently on the desktop, 0..=255, or `null`
/// when the wallpaper has no still frame (video / web / gradient).
///
/// This is the global day/night signal: the pages turn it into
/// `data-tone="light"` above `TONE_LIGHT_LUMA`, and the native dock reads the
/// same number for its own palette. Off the IPC thread — a 4K decode is not
/// something the cursor should wait for.
#[tauri::command]
async fn theme_luma(app: tauri::AppHandle, rect: Option<Vec<f64>>) -> Option<u8> {
    let (kind, path) = {
        let state = app.state::<AppState>();
        let wp = state.wallpaper.lock().unwrap();
        (wp.current.kind.clone(), wp.current.path.clone())
    };
    let label = format!("{kind} {}", short_wp(&path));
    let region = rect.filter(|r| r.len() == 4);
    let luma = tauri::async_runtime::spawn_blocking(move || match region {
        // A borderless widget wants the tone behind its own box: a clock in the
        // dark corner of a bright wallpaper must stay white.
        Some(r) => wallpaper::luma_region(&kind, &path, r[0], r[1], r[2], r[3]),
        None => wallpaper::luma_of(&kind, &path),
    })
    .await
    .ok()
    .flatten();
    blog(&format!("theme_luma: {label} → {luma:?}"));
    // The pages get the number back; the painted surfaces are told. A page that
    // never asks (a boot before the first wallpaper resolves) would otherwise
    // leave the preview card dark over a white desktop forever.
    dock_native::set_tone(luma.is_some_and(|l| l > dock_native::TONE_LIGHT_LUMA));
    luma
}

/// Wallpaper paths carry the user's file names; keep the log line readable
/// without dumping a full path every time a page asks for the tone.
fn short_wp(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string())
}

// --- Network panel (self-drawn flyout) ---

/// Everything the network flyout paints, in one call: the Wi-Fi list from
/// `wlanapi` and the wired/internet verdict from the tray probe.
///
/// Blocking on purpose — `WlanGetAvailableNetworkList` costs 50–200 ms and the
/// radio must not be queried on the IPC thread.
#[tauri::command]
async fn net_panel_status() -> serde_json::Value {
    #[cfg(windows)]
    {
        // Both reads are blocking; do them in one worker so the panel gets the
        // Wi-Fi list and the live adapter/IP set from the same instant.
        let (wifi, connections) = tauri::async_runtime::spawn_blocking(|| {
            (wifi::status(), crate::netinfo::connections())
        })
        .await
        .unwrap_or_else(|_| (wifi::offline_status(), Vec::new()));
        let wired = crate::platform::tray_probe::net_kind();
        serde_json::json!({
            "wifi": wifi,
            "wired": matches!(wired, crate::platform::tray_probe::NetKind::Wired),
            // "wifi" | "wired" | "offline" — the page owns the wording.
            "kind": match wired {
                crate::platform::tray_probe::NetKind::Wifi => "wifi",
                crate::platform::tray_probe::NetKind::Wired => "wired",
                crate::platform::tray_probe::NetKind::Offline => "offline",
            },
            // Every up adapter with its IP — wired and Wi-Fi together, so a box
            // on both shows two connections instead of hiding one.
            "connections": connections,
        })
    }
    #[cfg(not(windows))]
    {
        serde_json::json!({ "wifi": null, "wired": false, "kind": "offline", "connections": [] })
    }
}

#[tauri::command]
async fn net_wifi_connect(profile: String) -> Result<(), String> {
    #[cfg(windows)]
    {
        let r = tauri::async_runtime::spawn_blocking(move || wifi::connect(&profile)).await;
        return r.map_err(|e| e.to_string())?;
    }
    #[cfg(not(windows))]
    {
        let _ = profile;
        Err("仅支持 Windows".to_string())
    }
}

/// Join a network we have not joined before: store a WPA2 profile with the key,
/// then connect. The passphrase is never logged.
#[tauri::command]
async fn net_wifi_join(ssid: String, passphrase: String) -> Result<(), String> {
    #[cfg(windows)]
    {
        let r = tauri::async_runtime::spawn_blocking(move || wifi::join_new(&ssid, &passphrase)).await;
        return r.map_err(|e| e.to_string())?;
    }
    #[cfg(not(windows))]
    {
        let _ = (ssid, passphrase);
        Err("仅支持 Windows".to_string())
    }
}

#[tauri::command]
async fn net_wifi_disconnect() -> Result<(), String> {
    #[cfg(windows)]
    {
        let r = tauri::async_runtime::spawn_blocking(wifi::disconnect).await;
        return r.map_err(|e| e.to_string())?;
    }
    #[cfg(not(windows))]
    {
        Err("仅支持 Windows".to_string())
    }
}

#[tauri::command]
async fn net_wifi_forget(profile: String) -> Result<(), String> {
    #[cfg(windows)]
    {
        let r = tauri::async_runtime::spawn_blocking(move || wifi::forget(&profile)).await;
        return r.map_err(|e| e.to_string())?;
    }
    #[cfg(not(windows))]
    {
        let _ = profile;
        Err("仅支持 Windows".to_string())
    }
}

/// The hidden-icons list, as JSON: `[{name, png, exe}, …]`. `""` until the
/// tray helper has had one turn — the page polls rather than waits.
#[tauri::command]
fn tray_panel() -> String {
    #[cfg(windows)]
    {
        tray_watch::json()
    }
    #[cfg(not(windows))]
    {
        String::new()
    }
}

/// Ask the tray helper to re-read the overflow. Costs one trip through the
/// shell's own flyout, so the page only does it when the list looks stale.
#[tauri::command]
fn tray_refresh() {
    #[cfg(windows)]
    tray_watch::refresh();
}

/// Show the shell's flyout instead of ours — the only way to reach a tray
/// icon's context menu, which a XAML-island button cannot hand us any other way.
#[tauri::command]
fn tray_system_overflow() {
    #[cfg(windows)]
    tray_watch::system_overflow();
}

/// Left click on one of our tray tiles. A tile's label is the shell's own
/// tooltip, and the helper turns that tooltip back into the button to press;
/// `exe` only serves a tile that came without a label.
#[tauri::command]
fn tray_activate(exe: String, name: String) -> bool {
    #[cfg(windows)]
    {
        tray_watch::activate(&exe, &name)
    }
    #[cfg(not(windows))]
    {
        let _ = (exe, name);
        false
    }
}

/// File icon for one tray program, as a cached PNG path. The shell paints the
/// overflow at 16 device px and our tiles are bigger than that, so the page
/// asks for the real icon and keeps the grab only as a fallback.
#[tauri::command]
fn tray_icon(exe: String) -> String {
    #[cfg(windows)]
    {
        if exe.is_empty() {
            return String::new();
        }
        dock::icon_for_exe(&exe)
    }
    #[cfg(not(windows))]
    {
        let _ = exe;
        String::new()
    }
}

/// Close the flyout — the page's Escape key and its own close button. The Rust
/// side also hides it when focus leaves (a click anywhere else).
#[tauri::command]
fn flyout_hide() {
    platform::hide_flyout();
}

// --- Audio mixer (self-drawn flyout) ---

/// Master level plus one row per live output stream. A fresh read every call:
/// streams appear and disappear as apps open and close, and caching a list of
/// COM objects across threads is how the mixer would end up showing dead rows.
#[tauri::command]
async fn audio_panel() -> serde_json::Value {
    #[cfg(windows)]
    {
        let snap = tauri::async_runtime::spawn_blocking(audio::snapshot).await;
        match snap {
            Ok(s) => serde_json::to_value(s).unwrap_or(serde_json::json!(null)),
            Err(_) => serde_json::json!({ "master": 0, "muted": true, "sessions": [] }),
        }
    }
    #[cfg(not(windows))]
    {
        serde_json::json!({ "master": 0, "muted": true, "sessions": [] })
    }
}

/// Drag of one row's slider. `id` is the session instance identifier, not the
/// row number — the list re-sorts as streams come and go.
#[tauri::command]
async fn audio_set_volume(id: String, pct: u8) -> bool {
    #[cfg(windows)]
    {
        let r = tauri::async_runtime::spawn_blocking(move || audio::set_volume(&id, pct)).await;
        return r.unwrap_or(false);
    }
    #[cfg(not(windows))]
    {
        let _ = (id, pct);
        false
    }
}

#[tauri::command]
async fn audio_set_mute(id: String, muted: bool) -> bool {
    #[cfg(windows)]
    {
        let r = tauri::async_runtime::spawn_blocking(move || audio::set_muted(&id, muted)).await;
        return r.unwrap_or(false);
    }
    #[cfg(not(windows))]
    {
        let _ = (id, muted);
        false
    }
}

/// The output device's own level — the big slider above the rows.
#[tauri::command]
fn audio_set_master(pct: u8) {
    #[cfg(windows)]
    crate::platform::tray_probe::set_volume_percent(pct);
    #[cfg(not(windows))]
    let _ = pct;
}

#[tauri::command]
fn audio_set_master_mute(muted: bool) {
    #[cfg(windows)]
    crate::platform::tray_probe::set_mute(muted);
    #[cfg(not(windows))]
    let _ = muted;
}

/// The output devices the mixer's picker lists, default first.
#[tauri::command]
async fn audio_devices() -> serde_json::Value {
    #[cfg(windows)]
    {
        let r = tauri::async_runtime::spawn_blocking(audio::devices).await;
        return serde_json::to_value(r.unwrap_or_default()).unwrap_or(serde_json::json!([]));
    }
    #[cfg(not(windows))]
    {
        serde_json::json!([])
    }
}

/// Switch the default output device. `id` is an endpoint id from `audio_devices`.
#[tauri::command]
async fn audio_set_default_device(id: String) -> bool {
    #[cfg(windows)]
    {
        let r = tauri::async_runtime::spawn_blocking(move || audio::set_default_device(&id)).await;
        return r.unwrap_or(false);
    }
    #[cfg(not(windows))]
    {
        let _ = id;
        false
    }
}

/// The input methods the dock's IME key flyout lists.
#[tauri::command]
async fn ime_panel_status() -> serde_json::Value {
    #[cfg(windows)]
    {
        let r = tauri::async_runtime::spawn_blocking(ime::status).await;
        return serde_json::to_value(r.unwrap_or(ime::ImeStatus { entries: Vec::new() }))
            .unwrap_or(serde_json::json!({ "entries": [] }));
    }
    #[cfg(not(windows))]
    {
        serde_json::json!({ "entries": [] })
    }
}

/// Switch to the input method `id` (an HKL hex string from `ime_panel_status`).
#[tauri::command]
async fn ime_select(id: String) -> Result<(), String> {
    #[cfg(windows)]
    {
        let r = tauri::async_runtime::spawn_blocking(move || ime::select(&id)).await;
        return r.map_err(|e| e.to_string())?;
    }
    #[cfg(not(windows))]
    {
        let _ = id;
        Err("仅支持 Windows".to_string())
    }
}

/// Ask the shared flyout window to be exactly as tall as the panel inside it.
/// The width is Rust's own choice — a menu is narrower than a panel.
#[tauri::command]
fn flyout_fit(height: f64, kind: Option<String>) {
    platform::fit_flyout(height, kind);
}

/// A row of a glass context menu was clicked. `who` says whose menu it was, so
/// the desktop's menu does not run the dock's command table.
#[tauri::command]
fn flyout_menu_pick(who: String, id: u32) {
    crate::blog(&format!("menu pick: {who} #{id}"));
    platform::hide_flyout();
    match who.as_str() {
        "desktop" => desktop_shell::handle_menu_choice(id),
        _ => dock_native::menu_pick(id),
    }
}

fn b64(data: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = ((chunk[0] as u32) << 16) | (b1 << 8) | b2;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { T[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(n & 63) as usize] as char } else { '=' });
    }
    out
}

static GLASS_CACHE: std::sync::Mutex<Option<(String, String)>> = std::sync::Mutex::new(None);

/// The desktop pixels captured from the four corners under the launchpad.
///
/// A WebView2 windowed controller cannot be per-pixel transparent on Windows:
/// wherever the page is transparent, the host window's own painted surface
/// shows through, and Tauri paints that surface opaque black. Measured on the
/// real window, the pixels outside the 22px arc read a flat rgb(3,4,6) instead
/// of the desktop — and with DWM's blur-behind on top, four *different*
/// acrylic plates (rgb(18,19,21) / rgb(13,14,16) / rgb(15,17,19) /
/// rgb(20,22,23)) against a desktop that read a flat rgb(31,31,31) right next
/// to it. That is the "直角" and the "四个角各不相同".
///
/// So the launchpad paints the desktop itself: Rust grabs the four corner
/// squares off the screen while the launchpad is still hidden, and the page
/// drops them back in under the glass.
///
/// Returns `{ tile, tiles: [{ x, y, url }] }`, where `x`/`y` are the tile's
/// top-left in physical pixels inside the client area.
#[tauri::command]
fn launchpad_corners() -> Option<serde_json::Value> {
    platform::last_launchpad_corners()
}

/// A small, pre-blurred, pre-darkened copy of the current wallpaper, as a data
/// URL. The windows paint it as a plain `background-image`.
///
/// Why not blur in CSS: the launchpad used to run
/// `filter: blur(26px) saturate(1.45) brightness(0.7)` on the wallpaper layer.
/// A blur makes Chromium rasterise that layer at a coarse scale, and in this
/// per-pixel-alpha WebView2 window the parent's 22px rounded clip is rasterised
/// with it — so the arc degenerates into a polygon whose error differs per
/// corner (measured on a full-resolution capture: the glass ended 5px *early*
/// at the top-left arc and 6px *late* at the bottom-right one). Straight edges
/// have no curvature, so they stayed pixel-exact, which is exactly why only the
/// four corners ever looked like a second, nested edge ("three layers").
///
/// Baking the blur removes the filtered layer: a background image is painted
/// strictly inside the border box, so it cannot escape the rounded clip however
/// the compositor behaves. The blur is computed at thumbnail scale and the
/// browser upscales it with bilinear filtering, so it costs nothing per frame.
#[tauri::command]
fn wallpaper_glass_thumb(state: State<'_, AppState>) -> String {
    let path = {
        let wp = state.wallpaper.lock().unwrap();
        wp.current.path.clone()    };
    if path.is_empty() {
        return String::new();
    }
    let stamp = std::fs::metadata(&path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let key = format!("{}|{}", path, stamp);
    if let Ok(cache) = GLASS_CACHE.lock() {
        if let Some((k, v)) = cache.as_ref() {
            if *k == key {
                return v.clone();
            }
        }
    }

    let Ok(reader) = image::ImageReader::open(&path).and_then(|r| r.with_guessed_format()) else {
        return String::new();
    };
    let Ok(img) = reader.decode() else { return String::new() };
    let (sw, sh) = (img.width().max(1), img.height().max(1));
    // Keep the source aspect: `background-size: cover` then crops identically
    // to the unblurred wallpaper, so the glass shows the same part of the image.
    let tw = 320u32.min(sw.max(1));
    let th = ((tw as f64 * sh as f64 / sw as f64).round() as u32).max(1);
    let small = img.resize_exact(tw, th, image::imageops::FilterType::Triangle);
    // blur(26px) in CSS is a gaussian with sigma = 13 CSS px. The thumb is drawn
    // at roughly (panel_height * 1.28) / th, so divide that out.
    let display_scale = (880.0 * 1.28) / th as f64;
    let sigma = ((13.0 / display_scale) as f32).max(0.6);
    let blurred = image::imageops::blur(&small, sigma);
    // `imageops::blur` hands back an RGBA8 buffer already.
    let mut rgba = blurred;
    for px in rgba.pixels_mut() {
        let (r, g, b) = (px[0] as f32, px[1] as f32, px[2] as f32);
        let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let mix = |c: f32| {
            // saturate(1.45) then brightness(0.7) — same order as the CSS filter
            ((l + 1.45 * (c - l)) * 0.7).clamp(0.0, 255.0) as u8
        };
        px[0] = mix(r);
        px[1] = mix(g);
        px[2] = mix(b);
    }
    let mut buf = Vec::new();
    if rgba
        .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
        .is_err()
    {
        return String::new();
    }
    let url = format!("data:image/png;base64,{}", b64(&buf));
    if let Ok(mut cache) = GLASS_CACHE.lock() {
        *cache = Some((key, url.clone()));
    }
    url
}

#[tauri::command]
fn fx_get_config(state: State<'_, AppState>) -> serde_json::Value {
    let fx = state.fx.lock().unwrap();
    serde_json::to_value(fx.config.clone()).unwrap_or_default()
}

fn rain_params_from_fx(config: &fx::FxConfigDto) -> platform::RainParams {
    platform::RainParams {
        preset: platform::RainPreset::parse(&config.preset),
        intensity: config.intensity as f32,
        wind_deg: config.wind_deg as f32,
        wind_kmh: config.wind_speed_kmh as f32,
        // Includes the schedule window: the native rain layer used to ignore
        // it, so "21:30–06:00 只下雨" only worked on the wallpaper page.
        paused: config.is_paused(),
        immersive: config.overlay_mode == "immersive",
    }
}

fn sync_rain_from_fx(app: &AppHandle, state: &State<'_, AppState>, start_if_system: bool) {
    #[cfg(windows)]
    {
        let cfg = {
            let fx = state.fx.lock().unwrap();
            fx.config.clone()
        };
        let params = rain_params_from_fx(&cfg);
        let system_mode = state.spike.lock().unwrap().system_wallpaper;
        let mut rain = state.rain.lock().unwrap();
        rain.set_params(params);
        state.compositor.lock().unwrap().stop();
        if !system_mode && !start_if_system {
            if rain.is_running() {
                rain.stop();
            }
        }
        // Do NOT start rain here — weather_layer_start owns window lifetime.
        // Double start/stop on toggle was a visible hitch.
        let _ = app;
    }
    #[cfg(not(windows))]
    {
        let _ = (app, state, start_if_system);
    }
}

#[tauri::command]
async fn fx_set_config(
    app: AppHandle,
    _state: State<'_, AppState>,
    config: fx::FxConfigDto,
) -> Result<(), String> {
    // A click in the panel may be the thing that makes a surface appear (the
    // first rain on a system wallpaper, for instance), so it re-places them.
    fx_apply(&app, config, true).await
}

/// Store an FX config, persist it, and tell every surface that draws weather.
/// This is the body behind the `fx_set_config` command, split out because the
/// background weather refresher has an `AppHandle` and no command state.
///
/// `refresh_surfaces` is `false` for a background round: re-running
/// `show_surface_windows` every ten minutes would `SetWindowPos` the wallpaper
/// layer on a timer, which is a visible hitch for a value nobody touched.
async fn fx_apply(
    app: &AppHandle,
    mut config: fx::FxConfigDto,
    refresh_surfaces: bool,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    let (saved, value) = {
        let mut fx = state.fx.lock().map_err(|_| "FX 状态锁不可用".to_string())?;
        config.keep_schedule_from(&fx.config);
        fx.config = config;
        (
            fx.config.clone(),
            serde_json::to_value(fx.config.clone()).unwrap_or_default(),
        )
    };
    // Persist: the FX panel used to be memory-only, so every restart dropped
    // the preset, intensity and schedule window the user had chosen.
    {
        let mut cfg = config::load();
        cfg.fx = saved;
        config::save(&cfg)?;
    }
    emit_fx(app, &value);
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        sync_rain_from_fx(&app, &state, true);
        if !refresh_surfaces {
            return;
        }
        let system_mode = state.spike.lock().unwrap().system_wallpaper;
        if !system_mode {
            let _ = platform::show_surface_windows(&app, &state);
        }
    })
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn fx_set_schedule(
    app: AppHandle,
    state: State<'_, AppState>,
    start: String,
    end: String,
) -> Result<(), String> {
    let (value, saved) = {
        let mut fx = state.fx.lock().unwrap();
        fx.config.schedule_start = Some(start);
        fx.config.schedule_end = Some(end);
        (
            serde_json::to_value(fx.config.clone()).unwrap_or_default(),
            fx.config.clone(),
        )
    };
    let mut cfg = config::load();
    cfg.fx = saved;
    config::save(&cfg)?;
    emit_fx(&app, &value);
    Ok(())
}

#[tauri::command]
async fn weather_fetch(
    app: AppHandle,
    _state: State<'_, AppState>,
    lat: f64,
    lon: f64,
) -> Result<weather::WeatherSnapshotDto, String> {
    fetch_and_remember_weather(&app, lat, lon).await
}

/// The reading the weather toggle needs. It used to be `weather_fetch`, so every
/// click spent DNS + TLS + a live API call to get weather the background round
/// had already parked in memory minutes ago — and on a stalling network the whole
/// panel sat disabled for the duration. Only a cold or stale cache hits the
/// network here.
#[tauri::command]
async fn weather_ensure(
    app: AppHandle,
    state: State<'_, AppState>,
    lat: f64,
    lon: f64,
) -> Result<weather::WeatherSnapshotDto, String> {
    let cached = state.weather.lock().unwrap().clone();
    if let Some(snap) = cached.filter(|s| weather::reading_is_fresh(&s.fetched_at)) {
        // Still apply it: the click is an explicit request for the real sky, so
        // it ends a preview and clears a manual pause exactly as a fetch would.
        apply_weather_to_fx(&app, &snap, true).await?;
        blog("weather: toggle served from the in-memory reading (no request)");
        return Ok(snap);
    }
    fetch_and_remember_weather(&app, lat, lon).await
}

async fn fetch_and_remember_weather(
    app: &AppHandle,
    lat: f64,
    lon: f64,
) -> Result<weather::WeatherSnapshotDto, String> {
    let snapshot = weather::fetch_current(lat, lon).await?;
    remember_weather(app, snapshot.clone());
    // An explicit fetch is the user asking for the real sky, so it also ends a
    // preview and any manual pause.
    apply_weather_to_fx(app, &snapshot, true).await?;
    Ok(snapshot)
}

/// Park a reading in memory: `weather_last` and the panel read it back without
/// spending another quota-limited request.
fn remember_weather(app: &AppHandle, snapshot: weather::WeatherSnapshotDto) {
    let state = app.state::<AppState>();
    let Ok(mut guard) = state.weather.lock() else {
        return;
    };
    *guard = Some(snapshot);
    drop(guard);
    // Widgets poll `weather_last` on a one-minute beat, so a reading that lands
    // a second after they mount would otherwise sit unseen. Announce it.
    let _ = app.emit("weather://changed", serde_json::json!({}));
}

/// Let the sky drive the visuals. Weather owns preset/intensity/wind; the
/// overlay mode, the quality and the schedule window stay the user's choice.
/// `takeover` marks an explicit user action: it ends a preview (`follow_weather
/// == false`) and clears a manual pause. The background round passes `false`, so
/// previewing an effect is no longer overwritten ten minutes later.
async fn apply_weather_to_fx(
    app: &AppHandle,
    snapshot: &weather::WeatherSnapshotDto,
    takeover: bool,
) -> Result<(), String> {
    let mut fx_config = {
        let state = app.state::<AppState>();
        let fx = state.fx.lock().map_err(|_| "FX 状态锁不可用".to_string())?;
        fx.config.clone()
    };
    if !fx_config.follow_weather && !takeover {
        return Ok(());
    }
    let intensity = if snapshot.intensity > 0.05 {
        snapshot.intensity
    } else if snapshot.fx == "clear" {
        0.0
    } else if snapshot.fx == "cloudy" {
        0.2
    } else if snapshot.fx == "fog" {
        0.5
    } else {
        0.45
    };
    fx_config.preset = snapshot.fx.clone();
    fx_config.intensity = intensity;
    fx_config.wind_deg = snapshot.wind_direction_deg;
    fx_config.wind_speed_kmh = snapshot.wind_speed_kmh;
    fx_config.follow_weather = true;
    if takeover {
        fx_config.paused = false;
    }
    // Only an explicit user action re-places the surfaces; see `fx_apply`.
    fx_apply(app, fx_config, takeover).await
}

/// The reading the background refresher last parked in memory — no network.
/// Lets the panel show what the dock is displaying instead of re-fetching.
#[tauri::command]
fn weather_last(state: State<'_, AppState>) -> Option<weather::WeatherSnapshotDto> {
    state.weather.lock().unwrap().clone()
}

#[tauri::command]
fn config_get() -> serde_json::Value {
    let cfg = config::load();
    serde_json::to_value(&cfg).unwrap_or_default()
}

/// Appearance presets: every page boots with this.
///
/// Returns the choice *and* the token map it produces, so a page applies one
/// `setProperty` per token and never has to know the arithmetic. Native
/// surfaces read the same table through `theme::glass_alpha/rim`.
#[tauri::command]
fn theme_get() -> serde_json::Value {
    let p = theme::prefs();
    let doc = theme::active_doc();
    let mut tokens = serde_json::Map::new();
    for (k, v) in theme::css_tokens_for(p) {
        tokens.insert(k, serde_json::json!(v));
    }
    let themes: Vec<serde_json::Value> = theme::list_themes().iter().map(|d| d.summary()).collect();
    serde_json::json!({
        "prefs": p,
        "theme": { "id": doc.id, "name": doc.name, "dark": doc.dark, "description": doc.description },
        "doc": doc,
        "themes": themes,
        "tokens": tokens,
    })
}

/// Change a preset, persist it, and let every window redraw.
#[tauri::command]
fn theme_set(app: AppHandle, prefs: theme::Prefs) -> Result<serde_json::Value, String> {
    let mut cfg = config::load();
    cfg.theme = prefs;
    config::save(&cfg)?;
    theme::set_prefs(prefs);
    let _ = app.emit("theme://changed", serde_json::json!(prefs));
    // Native painters (dock capsule, hover card, bubbles) cache their frames;
    // ask for one repaint instead of waiting for the next hover.
    crate::platform::repaint_native_surfaces();
    Ok(theme_get())
}

/// Switch the live theme document. Unknown ids are refused rather than silently
/// falling back, so a typo in the picker cannot quietly reset the user's look.
#[tauri::command]
fn theme_apply(app: AppHandle, id: String) -> Result<serde_json::Value, String> {
    let doc = theme::activate(id.trim())?;
    let mut cfg = config::load();
    cfg.theme_id = doc.id.clone();
    config::save(&cfg)?;
    let _ = app.emit("theme://changed", serde_json::json!(theme::prefs()));
    crate::platform::repaint_native_surfaces();
    crate::blog(&format!("theme: applied {} ({})", doc.id, doc.name));
    Ok(theme_get())
}

/// Poll the live theme file and apply it when it changes.
///
/// Deliberately a 1.2 s stat rather than a filesystem watcher: one `metadata()`
/// on one path is cheaper than a `ReadDirectoryChangesW` handle per session, and
/// a theme file is tiny so there is nothing to debounce. A half-written file
/// simply fails to parse and keeps the previous look until the next tick, which
/// is what an editor's save-in-place needs.
fn spawn_theme_watcher(app: AppHandle) {
    std::thread::spawn(move || {
        use std::time::{Duration, SystemTime};
        let mut last: Option<(SystemTime, u64)> = None;
        let mut primed = false;
        loop {
            std::thread::sleep(Duration::from_millis(1200));
            let id = theme::active_doc().id;
            let path = theme::themes_dir().join(format!("{id}.json"));
            let Ok(meta) = std::fs::metadata(&path) else { continue };
            let (Ok(mtime), len) = (meta.modified(), meta.len()) else { continue };
            let stamp = (mtime, len);
            if last == Some(stamp) {
                continue;
            }
            let changed_after_boot = primed;
            last = Some(stamp);
            primed = true;
            if !changed_after_boot {
                continue;
            }
            if let Ok(doc) = theme::activate(&id) {
                let _ = app.emit("theme://changed", serde_json::json!(theme::prefs()));
                crate::platform::repaint_native_surfaces();
                blog(&format!("theme: hot-reloaded {} from disk", doc.id));
            }
        }
    });
}


/// Re-read the active file from disk — the "I just edited the JSON" button.
#[tauri::command]
fn theme_reload(app: AppHandle) -> Result<serde_json::Value, String> {
    let cfg = config::load();
    let doc = theme::activate(&cfg.theme_id)?;
    let _ = app.emit("theme://changed", serde_json::json!(theme::prefs()));
    crate::platform::repaint_native_surfaces();
    crate::blog(&format!("theme: reloaded {} from disk", doc.id));
    Ok(theme_get())
}

/// Open the theme folder so a user can copy a built-in and edit it.
#[tauri::command]
fn theme_open_dir() -> Result<String, String> {
    theme::seed_themes();
    let dir = theme::themes_dir();
    std::process::Command::new("explorer.exe")
        .arg(&dir)
        .spawn()
        .map_err(|e| format!("打开主题文件夹失败：{e}"))?;
    Ok(dir.display().to_string())
}

/// Write the active (or a new) theme document to disk — used by the accent
/// colour field, so "make it mine" edits the same file a hand-written theme
/// would be. When the saved id is the live one the change applies immediately;
/// a different id is just stored.
#[tauri::command]
fn theme_save(app: AppHandle, doc: theme::ThemeDoc) -> Result<serde_json::Value, String> {
    theme::save_doc(&doc)?;
    let mut cfg = config::load();
    if cfg.theme_id == doc.id {
        theme::set_doc(doc.clone());
        let _ = app.emit("theme://changed", serde_json::json!(theme::prefs()));
        crate::platform::repaint_native_surfaces();
        crate::blog(&format!("theme: saved live {}", doc.id));
    } else {
        crate::blog(&format!("theme: saved {} (not live)", doc.id));
    }
    Ok(theme_get())
}

/// Fork the live theme into `<id>-copy` so a built-in can be tweaked without
/// losing the original. The copy is *not* activated — the caller picks it from
/// the list, which keeps the two actions (fork / switch) separate.
#[tauri::command]
fn theme_duplicate(id: String) -> Result<serde_json::Value, String> {
    let src = theme::load_theme(id.trim()).ok_or_else(|| format!("主题不存在：{id}"))?;
    let mut doc = src.clone();
    doc.id = theme::fresh_id(&src.id);
    doc.name = format!("{} 副本", src.name);
    theme::save_doc(&doc)?;
    crate::blog(&format!("theme: duplicated {} -> {}", src.id, doc.id));
    Ok(theme_get())
}

#[tauri::command]
fn theme_delete(app: AppHandle, id: String) -> Result<serde_json::Value, String> {
    theme::delete_doc(id.trim())?;
    let mut cfg = config::load();
    if cfg.theme_id == id {
        // Deleting the live theme has to land somewhere; graphite is the
        // documented default and always resolvable (built-in fallback).
        let doc = theme::activate("graphite")?;
        cfg.theme_id = doc.id;
        config::save(&cfg)?;
        let _ = app.emit("theme://changed", serde_json::json!(theme::prefs()));
        crate::platform::repaint_native_surfaces();
    }
    crate::blog(&format!("theme: deleted {id}"));
    Ok(theme_get())
}

#[tauri::command]
fn config_set(
    app: AppHandle,
    state: State<'_, AppState>,
    image_dir: String,
    video_dir: String,
    program_dir: String,
) -> Result<serde_json::Value, String> {
    let mut cfg = config::load();
    cfg.image_dir = image_dir.trim().to_string();
    cfg.video_dir = video_dir.trim().to_string();
    cfg.program_dir = program_dir.trim().to_string();
    config::rebuild_sequence(&mut cfg);
    config::save(&cfg)?;
    // The sequence list drives the wallpaper surface and the launchpad: repaint
    // now instead of waiting for the next restart.
    crate::platform::repaint_native_surfaces();
    let _ = &state;
    Ok(serde_json::to_value(&cfg).unwrap_or_default())
}

/// Re-apply every runtime surface from what the app now holds. The settings
/// window calls this after any change so a save is visible at once — no reopen
/// of the window and no restart. Deliberately cheap: the dock only re-lays out
/// its strip, and the weather surfaces take a config push without being
/// re-placed, so a slider drag does not make windows flicker.
#[tauri::command]
async fn settings_live_apply(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let dto = { state.fx.lock().unwrap().config.clone() };
    fx_apply(&app, dto, false).await?;
    crate::dock_native::native_request_config_reload();
    let cfg = config::load();
    // Intent, not current state: the mode lives in the config file, so re-read
    // it here rather than asking the panel what it remembers.
    let _ = platform::taskbar_accent_set(&cfg.taskbar_accent);
    Ok(())
}

#[tauri::command]
fn library_scan() -> Result<serde_json::Value, String> {
    let mut cfg = config::load();
    config::rebuild_sequence(&mut cfg);
    config::save(&cfg)?;
    Ok(serde_json::to_value(&cfg).unwrap_or_default())
}

#[tauri::command]
fn sequence_shuffle() -> Result<serde_json::Value, String> {
    let mut cfg = config::load();
    config::shuffle_sequence(&mut cfg);
    config::save(&cfg)?;
    Ok(serde_json::to_value(&cfg).unwrap_or_default())
}

#[tauri::command]
async fn sequence_next(
    app: AppHandle,
    _state: State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    // SPI must not run on the command thread — that froze the cursor on switch.
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let mut cfg = config::load();
        let Some(item) = config::next_item(&mut cfg) else {
            return Err("序列为空".to_string());
        };
        config::save(&cfg)?;
        let req = ApplyWallpaperRequest {
            kind: item.kind.clone(),
            path: item.path.clone(),
        };
        let applied = wallpaper::apply(&app, &state, req)?;
        Ok(serde_json::json!({
            "item": item,
            "currentIndex": cfg.current_index,
            "nextIndex": cfg.sequence_index,
            "total": cfg.sequence.len(),
            "applied": applied,
        }))
    })
    .await
    .map_err(|e| format!("切换壁纸失败: {e}"))?
}

#[tauri::command]
async fn sequence_set_index(
    app: AppHandle,
    _state: State<'_, AppState>,
    index: usize,
) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let mut cfg = config::load();
        let Some(item) = config::set_current_index(&mut cfg, index) else {
            return Err("索引超出".to_string());
        };
        config::save(&cfg)?;
        let req = ApplyWallpaperRequest {
            kind: item.kind.clone(),
            path: item.path.clone(),
        };
        let applied = wallpaper::apply(&app, &state, req)?;
        Ok(serde_json::json!({
            "item": item,
            "currentIndex": cfg.current_index,
            "applied": applied
        }))
    })
    .await
    .map_err(|e| format!("切换壁纸失败: {e}"))?
}

#[tauri::command]
fn wallpaper_fill_set(fill: String) -> Result<serde_json::Value, String> {
    let cfg = config::set_wallpaper_fill(&fill)?;
    Ok(serde_json::to_value(&cfg).unwrap_or_default())
}

#[tauri::command]
fn switch_interval_set(sec: u32) -> Result<serde_json::Value, String> {
    let cfg = config::set_switch_interval(sec)?;
    Ok(serde_json::to_value(&cfg).unwrap_or_default())
}

#[tauri::command]
fn sequence_random_set(on: bool) -> Result<serde_json::Value, String> {
    let cfg = config::set_sequence_random(on)?;
    Ok(serde_json::to_value(&cfg).unwrap_or_default())
}

#[tauri::command]
fn wallpaper_import(src: String) -> Result<serde_json::Value, String> {
    let item = config::import_file(&src)?;
    Ok(serde_json::json!({ "item": item }))
}

/// Remove a wallpaper item.
///
/// Async on purpose: the recycle call is a blocking shell operation (and a 3D
/// package folder can be hundreds of MB), so it must never run on the IPC
/// thread — that is what froze the settings window and made the delete look
/// like it had hung. If the deleted item was on the desktop, the next item is
/// applied before returning, so the wallpaper never keeps pointing at a file in
/// the bin.
#[tauri::command]
async fn wallpaper_delete(
    app: AppHandle,
    path: String,
) -> Result<serde_json::Value, String> {
    let del_path = path.clone();
    let outcome = tauri::async_runtime::spawn_blocking(move || config::delete_to_recycle(&del_path))
        .await
        .map_err(|e| format!("删除任务失败: {e}"))??;
    let mut applied = serde_json::Value::Null;
    if outcome.was_current && outcome.current_index >= 0 {
        let idx = outcome.current_index as usize;
        let app2 = app.clone();
        applied = tauri::async_runtime::spawn_blocking(move || {
            let state = app2.state::<AppState>();
            let mut cfg = config::load();
            let Some(item) = config::set_current_index(&mut cfg, idx) else {
                return serde_json::Value::Null;
            };
            let _ = config::save(&cfg);
            let req = ApplyWallpaperRequest {
                kind: item.kind.clone(),
                path: item.path.clone(),
            };
            wallpaper::apply(&app2, &state, req).unwrap_or(serde_json::Value::Null)
        })
        .await
        .unwrap_or(serde_json::Value::Null);
    }
    let cfg = config::load();
    Ok(serde_json::json!({
        "msg": outcome.message,
        "config": cfg,
        "wasCurrent": outcome.was_current,
        "applied": applied,
    }))
}

#[tauri::command]
async fn weather_geo_ip() -> Result<serde_json::Value, String> {
    weather_geo::geo_from_ip().await
}

#[tauri::command]
async fn weather_search_city(name: String) -> Result<serde_json::Value, String> {
    weather_geo::geocode_city(&name).await
}

#[tauri::command]
fn weather_save_location(
    lat: f64,
    lon: f64,
    city: String,
    country: String,
    mode: String,
) -> Result<serde_json::Value, String> {
    let w = config::set_weather_location(lat, lon, &city, &country, &mode)?;
    Ok(serde_json::to_value(&w).unwrap_or_default())
}

#[tauri::command]
fn weather_set_enabled(enabled: bool) -> Result<serde_json::Value, String> {
    let mut cfg = config::load();
    cfg.weather.enabled = enabled;
    config::save(&cfg)?;
    Ok(serde_json::to_value(&cfg.weather).unwrap_or_default())
}

#[tauri::command]
fn desktop_icons_toggle() -> Result<serde_json::Value, String> {
    let hidden = desktop_shell::toggle_desktop_icons()?;
    Ok(serde_json::json!({ "hidden": hidden }))
}

#[tauri::command]
fn desktop_icons_set(hidden: bool) -> Result<serde_json::Value, String> {
    desktop_shell::set_desktop_icons_hidden(hidden)?;
    Ok(serde_json::json!({ "hidden": hidden }))
}

/// Taskbar translucency: "clear" | "blur" | "off" (TranslucentTB-style).
#[tauri::command]
fn taskbar_accent_set(mode: String) -> Result<String, String> {
    let msg = platform::taskbar_accent_set(&mode)?;
    // Remember the choice; the panel used to keep it in localStorage only,
    // so a restart lost it. Exit still restores the stock taskbar.
    let mut cfg = config::load();
    cfg.taskbar_accent = mode.clone();
    config::save(&cfg)?;
    Ok(format!("{msg}（已记住 {mode}）"))
}

// --- Dock ---

#[tauri::command]
fn dock_get() -> serde_json::Value {
    dock::dock_json()
}

#[tauri::command]
async fn dock_add(paths: Vec<String>) -> Result<serde_json::Value, String> {
    // Icon extraction is shell + PNG IO; keep it off the command/UI thread.
    let v = tauri::async_runtime::spawn_blocking(move || dock::add_items(&paths))
        .await
        .map_err(|e| e.to_string())??;
    dock_native::native_request_config_reload();
    Ok(v)
}

#[tauri::command]
async fn start_menu_apps() -> serde_json::Value {
    // Walks both Start Menu trees; a cold/slow disk would otherwise stall the
    // command thread that also services the panel UI.
    tauri::async_runtime::spawn_blocking(dock::start_menu_apps)
        .await
        .ok()
        .and_then(|v| serde_json::to_value(v).ok())
        .unwrap_or_else(|| serde_json::json!([]))
}

#[tauri::command]
fn dock_remove(index: usize) -> Result<serde_json::Value, String> {
    let v = dock::remove_item(index)?;
    dock_native::native_request_config_reload();
    Ok(v)
}

// --- Launchpad (dock start button) ---

#[tauri::command]
fn launchpad_get() -> serde_json::Value {
    serde_json::to_value(dock::launchpad_items()).unwrap_or_else(|_| serde_json::json!([]))
}

#[tauri::command]
async fn launchpad_add(paths: Vec<String>) -> Result<serde_json::Value, String> {
    // A drop from Explorer can carry dozens of executables; extracting every
    // icon synchronously here used to freeze the launchpad while it worked.
    tauri::async_runtime::spawn_blocking(move || dock::add_launchpad_items(&paths))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn launchpad_remove(index: usize) -> Result<serde_json::Value, String> {
    dock::remove_launchpad_item(index)
}

#[tauri::command]
fn launchpad_reorder(paths: Vec<String>) -> Result<serde_json::Value, String> {
    dock::reorder_launchpad(&paths)
}

#[tauri::command]
fn launchpad_boxes_get() -> serde_json::Value {
    serde_json::to_value(dock::launchpad_boxes()).unwrap_or_else(|_| serde_json::json!([]))
}

#[tauri::command]
fn launchpad_box_add(folder: String, title: String) -> Result<serde_json::Value, String> {
    dock::add_launchpad_box(&folder, &title)
}

#[tauri::command]
fn launchpad_box_add_child(
    parent_id: String,
    folder: String,
    title: String,
) -> Result<serde_json::Value, String> {
    dock::add_launchpad_child_box(&parent_id, &folder, &title)
}

#[tauri::command]
fn launchpad_box_add_tab(
    id: String,
    folder: String,
    title: String,
) -> Result<serde_json::Value, String> {
    dock::add_launchpad_box_tab(&id, &folder, &title)
}

#[tauri::command]
fn launchpad_box_remove_tab(id: String, folder: String) -> Result<serde_json::Value, String> {
    dock::remove_launchpad_box_tab(&id, &folder)
}

#[tauri::command]
async fn launchpad_box_add_items(
    id: String,
    paths: Vec<String>,
) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || dock::add_launchpad_box_items(&id, &paths))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn launchpad_box_remove(id: String) -> Result<serde_json::Value, String> {
    dock::remove_launchpad_box(&id)
}

#[tauri::command]
fn launchpad_box_rename(id: String, title: String) -> Result<serde_json::Value, String> {
    dock::rename_launchpad_box(&id, &title)
}

/// Pull every desktop box into the launchpad as a box tile (one-way import).
#[tauri::command]
fn launchpad_import_desktop_boxes() -> Result<serde_json::Value, String> {
    dock::import_desktop_boxes()
}

/// Keep the start/launchpad window from auto-hiding while a native file
/// picker owns the foreground (the focus guard would otherwise close the
/// panel before the picked files arrive).
#[tauri::command]
fn start_menu_hold(on: bool) {
    platform::start_menu_hold(on);
}

#[tauri::command]
fn dock_set_enabled(enabled: bool) -> Result<String, String> {
    dock::set_enabled(enabled)?;
    let msg = dock_native::native_set_enabled(enabled)?;
    // Only the explicit checkbox may touch the system bar. It used to be
    // `autohide_taskbar || enabled`, which silently auto-hid a taskbar the user
    // had asked to keep: turning the dock on re-wrote a *system* setting, the
    // strip vanished, and Windows put it back later on its own (app focus,
    // shell restart) — reading as "the taskbar randomly disappears then
    // returns". A dock toggle must not rewrite system state nobody asked for.
    let want = dock::load().settings.autohide_taskbar;
    let autohide = platform::taskbar_autohide_set(want);
    config::set_autohide_forced(want);
    Ok(match autohide {
        Ok(()) => format!(
            "{msg}(系统任务栏已{})",
            if want { "自动隐藏" } else { "恢复" }
        ),
        Err(e) => format!("{msg}(系统任务栏自动隐藏失败:{e})"),
    })
}

#[tauri::command]
fn page_log(msg: String) {
    crate::blog(&format!("[start-page] {}", msg));
}

#[tauri::command]
async fn icon_for_lnk(path: String) -> String {
    // Icon extraction (SHGetFileInfo / IExtractIcon) can block on the shell;
    // keep it off the main thread so a grid of shortcuts never freezes the UI.
    tauri::async_runtime::spawn_blocking(move || dock::icon_for_lnk(&path))
        .await
        .unwrap_or_default()
}

/// Resolve many `.lnk` icons in one call, eight at a time.
///
/// The single-path command above is fine for one tile, but the launchpad builds
/// its grid out of ~200 Start-Menu shortcuts: one IPC round-trip per tile meant
/// the icons popped in one by one in invocation order, and every re-open paid it
/// again because nothing on the page remembered the answer. The disk cache in
/// `dock::icon_for_lnk` is still what makes the *second* call cheap; this is
/// what makes the first one bounded.
///
/// Returns one entry per input path, `""` where extraction failed, so the caller
/// can zip by index.
#[tauri::command]
async fn icons_for(paths: Vec<String>) -> Vec<String> {
    let n = paths.len();
    tauri::async_runtime::spawn_blocking(move || {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let n = paths.len();
        let slots: Vec<std::sync::Mutex<String>> =
            (0..n).map(|_| std::sync::Mutex::new(String::new())).collect();
        let next = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..8.min(n.max(1)) {
                scope.spawn(|| loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= n {
                        break;
                    }
                    let icon = dock::icon_for_lnk(&paths[i]);
                    if let Ok(mut slot) = slots[i].lock() {
                        *slot = icon;
                    }
                });
            }
        });
        slots
            .into_iter()
            .map(|s| s.into_inner().unwrap_or_default())
            .collect()
    })
    .await
    .unwrap_or_else(|_| vec![String::new(); n])
}

#[tauri::command]
fn open_settings() -> Result<(), String> {
    platform::open_settings_panel();
    Ok(())
}

#[tauri::command]
fn dock_unblock(exe: String) -> Result<usize, String> {
    let n = dock::unblock_app(&exe)?;
    dock_native::native_request_config_reload();
    Ok(n)
}

#[tauri::command]
fn dock_blocked() -> Vec<String> {
    dock::load().blocked
}

/// Every physical display: index, device name, bounds, work area and DPI.
/// The settings UI uses it for the dock's anchor-display picker.
#[tauri::command]
fn display_monitors() -> Vec<serde_json::Value> {
    #[cfg(windows)]
    {
        crate::platform::monitors::all()
            .into_iter()
            .map(|m| {
                serde_json::json!({
                    "index": m.index,
                    "name": m.name,
                    "x": m.x,
                    "y": m.y,
                    "width": m.width,
                    "height": m.height,
                    "workX": m.work_x,
                    "workY": m.work_y,
                    "workWidth": m.work_width,
                    "workHeight": m.work_height,
                    "dpi": m.dpi,
                    "scale": m.scale(),
                    "primary": m.is_primary,
                })
            })
            .collect()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

#[tauri::command]
fn dock_set_settings(
    align: String,
    icon_size: i32,
    icon_spacing: i32,
    corner_radius: i32,
    y_offset: i32,
    custom_x: Option<i32>,
    autohide_taskbar: Option<bool>,
    monitor: Option<i32>,
    hide_delay_ms: Option<u64>,
    reveal_delay_ms: Option<u64>,
) -> Result<(), String> {
    let dock_cfg = dock::load();
    let dock_on = dock_cfg.enabled;
    let current = dock_cfg.settings;
    let settings = dock::DockSettings {
        align,
        icon_size,
        icon_spacing,
        corner_radius,
        y_offset,
        // Option = "keep what's there" — a settings-slider save must not
        // wipe the free-drag x, the anchor display or the taskbar toggle.
        custom_x: custom_x.unwrap_or(current.custom_x),
        autohide_taskbar: autohide_taskbar.unwrap_or(current.autohide_taskbar),
        monitor: monitor.unwrap_or(current.monitor),
        show_clock: current.show_clock,
        clock_seconds: current.clock_seconds,
        clock_date: current.clock_date,
        show_weather: current.show_weather,
        show_media: current.show_media,
        auto_hide: current.auto_hide,
        // Clamped here as well as in the strip: a typo in the config must not
        // turn into a five-second stall or an instant reveal.
        hide_delay_ms: hide_delay_ms
            .unwrap_or(current.hide_delay_ms)
            .clamp(200, 5_000),
        reveal_delay_ms: reveal_delay_ms
            .unwrap_or(current.reveal_delay_ms)
            .clamp(0, 3_000),
    };
    dock::set_settings(settings.clone())?;
    // The checkbox is the only thing this command may act on. `dock_on` used to
    // be folded in here as well, so saving an unrelated slider (icon size,
    // radius) re-asserted an auto-hide the user never chose.
    let autohide = settings.autohide_taskbar;
    let _ = dock_on;
    let applied = crate::platform::taskbar_autohide_set(autohide);
    config::set_autohide_forced(autohide);
    dock_native::native_request_config_reload();
    // The settings are saved at this point, so report the failure the way
    // `dock_set_enabled` does (a message) instead of swallowing it.
    applied.map_err(|e| format!("设置已保存，但任务栏未能自动隐藏：{e}"))
}

#[tauri::command]
fn dock_set_clock_flags(
    show: Option<bool>,
    seconds: Option<bool>,
    date: Option<bool>,
    weather: Option<bool>,
    media: Option<bool>,
) -> Result<(), String> {
    // `None` = leave as-is, so the clock menu toggles one flag at a time and
    // the settings card can bring the whole area back after a right-click hid
    // it.
    dock::set_clock_flags(show, seconds, date, weather, media)?;
    dock_native::native_request_config_reload();
    Ok(())
}

#[tauri::command]
fn dock_set_auto_hide(on: bool) -> Result<(), String> {
    dock::set_auto_hide(on)?;
    dock_native::native_request_config_reload();
    Ok(())
}

#[tauri::command]
fn dock_get_settings() -> serde_json::Value {
    serde_json::to_value(dock::load().settings).unwrap_or_else(|_| serde_json::json!({}))
}

#[tauri::command]
fn user_name() -> String {
    #[link(name = "secur32")]
    extern "system" {
        fn GetUserNameW(buf: *mut u16, size: *mut u32) -> i32;
    }
    let mut buf = [0u16; 128];
    let mut size = buf.len() as u32;
    let ok = unsafe { GetUserNameW(buf.as_mut_ptr(), &mut size) };
    if ok != 0 && size > 1 {
        String::from_utf16_lossy(&buf[..size as usize - 1])
    } else {
        String::new()
    }
}

#[tauri::command]
fn power_action(action: String) -> Result<(), String> {
    match action.as_str() {
        "shutdown" => {
            let mut cmd = std::process::Command::new("shutdown");
            cmd.args(["/s", "/t", "0"]);
            crate::hide_console(&mut cmd);
            let _ = cmd.spawn();
        }
        "reboot" => {
            let mut cmd = std::process::Command::new("shutdown");
            cmd.args(["/r", "/t", "0"]);
            crate::hide_console(&mut cmd);
            let _ = cmd.spawn();
        }
        "lock" => {
            #[link(name = "user32")]
            extern "system" {
                fn LockWorkStation() -> i32;
            }
            unsafe {
                LockWorkStation();
            }
        }
        _ => return Err("未知操作".into()),
    }
    Ok(())
}

/// Seam detection: flood the engine wallpaper with a solid color for a few
/// seconds, then restore. Edges turning the solid color = full coverage
/// (the "seam" is the image's own edge pixels).
#[tauri::command]
fn wallpaper_report_viewport(w: u32, h: u32, dpr: f64) {
    platform::set_wallpaper_viewport(w, h, dpr);
}

#[tauri::command]
fn boxes_get() -> serde_json::Value {
    let mut value = desktop_boxes::boxes_json();
    if let Some(obj) = value.as_object_mut() {
        obj.insert(
            "iconsHidden".into(),
            serde_json::json!(desktop_shell::icons_hidden()),
        );
        obj.insert(
            "contentHidden".into(),
            serde_json::json!(desktop_shell::content_hidden()),
        );
    }
    value
}

#[tauri::command]
fn boxes_save(app: AppHandle, boxes: serde_json::Value) -> Result<String, String> {
    let previous = desktop_boxes::load_boxes();
    // Several call sites only send `{ boxes, layerEnabled }` (drag-to-move,
    // delete, add-from-folder). Deserializing that partial object used to
    // reset every omitted field to its default -- notably `hideIcons=false`,
    // which put the native desktop icons back on top of the boxes layer.
    // Overlay the patch onto the current file so partial saves stay partial.
    let mut merged = serde_json::to_value(&previous).map_err(|e| e.to_string())?;
    let patch = boxes
        .as_object()
        .ok_or_else(|| "boxes payload must be an object".to_string())?;
    if let Some(obj) = merged.as_object_mut() {
        for (key, value) in patch {
            obj.insert(key.clone(), value.clone());
        }
    }
    let file: desktop_boxes::BoxesFile =
        serde_json::from_value(merged).map_err(|e| e.to_string())?;
    let mut file = file;
    if desktop_boxes::unique_box_titles(&mut file) {
        blog("boxes_save cmd: renamed a duplicate box title");
    }
    blog(&format!(
        "boxes_save cmd: boxes={} layer={} hideIcons={}",
        file.boxes.len(),
        file.layer_enabled,
        file.hide_icons
    ));
    desktop_boxes::save_boxes(&file)?;
    // Adding/removing a box can leave Explorer's icon view out of sync with
    // the layer (a new box used to reveal all native icons). Re-assert the
    // preference when the box set or the preference itself changed; plain
    // drag-saves keep the cheap path.
    if file.layer_enabled != previous.layer_enabled
        || file.hide_icons != previous.hide_icons
        || file.boxes.len() != previous.boxes.len()
    {
        let hidden = file.layer_enabled && file.hide_icons;
        let _ = desktop_shell::set_desktop_icons_hidden(hidden);
    }
    // Boxes are their own windows now: every save can change the set, the
    // geometry or the folder they show.
    box_windows::sync(&app);
    emit_boxes(&app);
    Ok("boxes saved".into())
}

/// Rects (CSS px, wallpaper-window coords) of currently interactive boxes.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RectDto {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[tauri::command]
fn boxes_report_rects(rects: Vec<RectDto>) {
    let rects: Vec<platform::HitRect> = rects
        .into_iter()
        .map(|r| platform::HitRect {
            x: r.x,
            y: r.y,
            w: r.w,
            h: r.h,
        })
        .collect();
    platform::set_rects(rects);
}

/// Hold wallpaper-window interactivity during box move/resize drags.
#[tauri::command]
fn boxes_set_interactive_override(on: bool) {
    platform::set_override(on);
}

/// Keep the layer interactive while a box popup (context menu, tab picker) is
/// open — those are positioned at the cursor and reach outside every box rect,
/// so a rect-only hit test would render them but not let the user click them.
#[tauri::command]
fn boxes_set_menu_open(on: bool) {
    platform::set_menu_open(on);
}

// ---------------------------------------------------------------------------
// Desktop widgets (see src/widgets.rs). Same surface + hit-test dance as the
// boxes layer, but a separate rect set so either layer can be off.
// ---------------------------------------------------------------------------

#[tauri::command]
fn widgets_get() -> serde_json::Value {
    widgets::widgets_json()
}

/// Partial saves stay partial: the panel only sends the fields it touched and
/// the rest comes from the file, exactly like `boxes_save`.
#[tauri::command]
fn widgets_save(app: AppHandle, widgets: serde_json::Value) -> Result<String, String> {
    let previous = widgets::load_widgets();
    let mut merged = serde_json::to_value(&previous).map_err(|e| e.to_string())?;
    let patch = widgets
        .as_object()
        .ok_or_else(|| "widgets payload must be an object".to_string())?;
    if let Some(obj) = merged.as_object_mut() {
        for (key, value) in patch {
            obj.insert(key.clone(), value.clone());
        }
    }
    let mut file: widgets::WidgetsFile =
        serde_json::from_value(merged).map_err(|e| e.to_string())?;
    // Boy-scout guard: drop widgets with an empty id, which would make React
    // keys collide and the layer unable to tell them apart.
    file.widgets.retain(|w| !w.id.is_empty());
    blog(&format!(
        "widgets_save cmd: widgets={} layer={}",
        file.widgets.len(),
        file.layer_enabled
    ));
    widgets::save_widgets(&file)?;
    // Per-window model: the file is the single source of truth, so every edit
    // (add / hide / delete / resize / theme) re-syncs the native windows.
    widget_windows::sync(&app);
    emit_widgets(&app);
    Ok("widgets saved".into())
}

/// Move one widget window. Called from the widget's own page after a native
/// drag; `x`/`y` are logical pixels, already scaled by the caller.
#[tauri::command]
fn widget_move(app: AppHandle, id: String, x: f64, y: f64) -> Result<(), String> {
    widget_windows::move_widget(&app, &id, x, y)?;
    widget_windows::sync(&app);
    emit_widgets(&app);
    Ok(())
}

/// Persist a resize that happened inside a widget's own window. The page
/// drives the window size live (it *is* the widget) and reports the final
/// logical size when the handle is released.
#[tauri::command]
fn widget_resize(app: AppHandle, id: String, w: f64, h: f64) -> Result<(), String> {
    widget_windows::resize_widget(&app, &id, w, h)?;
    widget_windows::sync(&app);
    emit_widgets(&app);
    Ok(())
}

/// Throwaway diagnostic: the box page reports how far its resize flow got.
#[tauri::command]
fn probe_note(msg: String) -> Result<(), String> {
    blog(&format!("probe: {msg}"));
    Ok(())
}

/// Resize the calling widget window from its bottom-right corner.
///
/// The page only asks; the size loop runs natively (see
/// `platform::resize_by_cursor`) because a JS `pointermove` loop calling
/// `setSize()` per frame froze the window. The final logical size is persisted
/// against the widget id carried in the window label.
#[tauri::command]
fn resize_native(app: AppHandle, window: tauri::WebviewWindow) -> Result<(), String> {
    let label = window.label().to_string();
    let Some(id) = label.strip_prefix("widget-") else {
        return Err(format!("not a widget window: {label}"));
    };
    let id = id.to_string();
    let scale = window.scale_factor().unwrap_or(1.0);
    let app2 = app.clone();
    let ok = platform::resize_by_cursor(&window, 180, 110, move |w, h| {
        let (lw, lh) = (w as f64 / scale, h as f64 / scale);
        let _ = widget_windows::resize_widget(&app2, &id, lw, lh);
        widget_windows::sync(&app2);
        emit_widgets(&app2);
    });
    if ok {
        Ok(())
    } else {
        Err("resize loop could not start".into())
    }
}

/// Resize the calling box window from its bottom-right corner, the same native
/// loop the widget layer uses. A JS `pointermove` → `setSize` loop pays one IPC
/// round trip per frame, which froze the window; the loop here runs in Rust and
/// resizes the HWND directly, so WebView2 relayouts through its own WM_SIZE
/// path and repaints the whole plate.
#[tauri::command]
fn box_resize_native(app: AppHandle, window: tauri::WebviewWindow) -> Result<(), String> {
    let label = window.label().to_string();
    let Some(id) = label.strip_prefix("box-") else {
        return Err(format!("not a box window: {label}"));
    };
    let id = id.to_string();
    let scale = window.scale_factor().unwrap_or(1.0);
    let app2 = app.clone();
    let ok = platform::resize_by_cursor(&window, 220, 150, move |w, h| {
        let lw = w as f64 / scale;
        let lh = h as f64 / scale;
        let mut file = desktop_boxes::load_boxes();
        if let Some(b) = file.boxes.iter_mut().find(|b| b.id == id) {
            if !b.locked {
                b.w = lw.max(220.0);
                // Collapsed capsule height must not overwrite the expanded h.
                if !b.collapsed {
                    b.h = lh.max(150.0);
                }
            }
        }
        if let Err(e) = desktop_boxes::save_boxes(&file) {
            blog(&format!("box resize: save failed: {e}"));
        }
        box_windows::sync(&app2);
    });
    if ok {
        Ok(())
    } else {
        Err("box resize loop could not start".into())
    }
}

/// Move one box window. Called from the box's own page after a native drag;
/// `x`/`y` are logical pixels, already scaled by the caller.
#[tauri::command]
fn box_move(app: AppHandle, id: String, x: f64, y: f64) -> Result<(), String> {
    let mut file = desktop_boxes::load_boxes();
    let Some(b) = file.boxes.iter_mut().find(|b| b.id == id) else {
        return Err(format!("unknown box {id}"));
    };
    if b.locked {
        return Ok(());
    }
    b.x = x.max(0.0);
    b.y = y.max(0.0);
    desktop_boxes::save_boxes(&file)?;
    box_windows::sync(&app);
    Ok(())
}

/// Persist a native resize of one box window. The page owns the minimum sizes.
#[tauri::command]
fn box_resize(app: AppHandle, id: String, w: f64, h: f64) -> Result<(), String> {
    let mut file = desktop_boxes::load_boxes();
    let Some(b) = file.boxes.iter_mut().find(|b| b.id == id) else {
        return Err(format!("unknown box {id}"));
    };
    if b.locked {
        return Ok(());
    }
    b.w = w.max(220.0);
    // A collapsed capsule reports the capsule height; saving it would overwrite
    // the expanded height, so re-expanding later came back short. Keep the
    // stored expanded height while collapsed.
    if !b.collapsed {
        b.h = h.max(150.0);
    }
    desktop_boxes::save_boxes(&file)?;
    box_windows::sync(&app);
    Ok(())
}

/// Preview a resize without resizing the window (see `box_resize_ghost`).
///
/// Growing a WebView2 window is a surface reallocation, so a per-frame resize
/// can never be smooth; the ghost draws the outline instead and the window is
/// set to its final size once, when the mouse is released.
#[tauri::command]
fn box_resize_ghost_cmd(app: AppHandle, window: tauri::WebviewWindow) -> Result<(), String> {
    box_resize_ghost::start(app, window);
    Ok(())
}

/// Let one box window accept the keyboard, or hand it back to the desk band.
///
/// `WS_EX_NOACTIVATE` is what keeps boxes from jumping over app windows, but it
/// also means an in-place rename can never receive a keystroke. The box page
/// calls this with `on=true` when an edit starts and `on=false` when it ends;
/// the window is lowered again on the way back so it cannot stay on top.
#[tauri::command]
fn box_editing(app: AppHandle, id: String, on: bool) -> Result<(), String> {
    let label = format!("box-{id}");
    let Some(window) = app.get_webview_window(&label) else {
        return Err(format!("no window {label}"));
    };
    platform::set_noactivate(&window, !on);
    if on {
        let _ = window.set_focus();
    } else {
        let _ = window.set_always_on_bottom(true);
    }
    Ok(())
}

/// Move the calling window with the cursor.
///
/// `getCurrentWindow().startDragging()` is useless here: every desktop item is
/// `WS_EX_NOACTIVATE`, and DefWindowProc will not enter its move loop for a
/// window that cannot be activated — the call returns Ok and nothing moves.
/// This does the loop by hand (see `platform::drag_by_cursor`); the frontend's
/// existing `onMoved` listener still persists the new position.
#[tauri::command]
fn drag_native(app: AppHandle, window: tauri::WebviewWindow) -> Result<(), String> {
    let label = window.label().to_string();
    // Window rects are physical pixels, the config is logical ones — take the
    // scale now, on the command thread, so the drop callback can convert.
    let scale = window.scale_factor().unwrap_or(1.0);
    // Guide lines (monitor centre + edges, other widgets/boxes, the dock) are
    // gathered once here: nothing else can move mid-drag, and the drag thread
    // runs at ~125 Hz.
    let targets = match window.hwnd() {
        Ok(h) => snap::collect(h.0 as isize, &label),
        Err(_) => snap::collect(0, &label),
    };
    // The widget layer has its own "吸附" switch; boxes always magnet.
    let magnet = !label.starts_with("widget-") || widgets::load_widgets().settings.snap;
    let app2 = app.clone();
    let landed = label.clone();
    let ok = platform::drag_by_cursor(
        &window,
        move |x, y, w, h| {
            if magnet {
                targets.apply(x, y, w, h)
            } else {
                (x, y)
            }
        },
        move |x, y| {
        // The config write happens here rather than in the page's `onMoved`
        // handler: that listener only debounces the window event, and a drop
        // that ends exactly between two moves left the position unsaved
        // (measured: three windows dragged, both json files untouched).
        let lx = (x as f64) / scale;
        let ly = (y as f64) / scale;
        if let Some(id) = landed.strip_prefix("widget-") {
            match widget_windows::move_widget(&app2, id, lx, ly) {
                Ok(()) => {
                    widget_windows::sync(&app2);
                    emit_widgets(&app2);
                    blog(&format!("drag: saved widget {id} at {lx:.0},{ly:.0}"));
                }
                Err(e) => blog(&format!("drag: widget save failed: {e}")),
            }
        } else if let Some(id) = landed.strip_prefix("box-") {
            let mut file = desktop_boxes::load_boxes();
            match file.boxes.iter_mut().find(|b| b.id == id) {
                Some(b) => {
                    b.x = lx.max(0.0);
                    b.y = ly.max(0.0);
                    match desktop_boxes::save_boxes(&file) {
                        Ok(()) => {
                            box_windows::sync(&app2);
                            blog(&format!("drag: saved box {id} at {lx:.0},{ly:.0}"));
                        }
                        Err(e) => blog(&format!("drag: box save failed: {e}")),
                    }
                }
                None => blog(&format!("drag: unknown box {id}")),
            }
        }
    });
    if ok {
        Ok(())
    } else {
        Err("拿不到窗口句柄".into())
    }
}

#[tauri::command]
fn widgets_theme_set(
    app: AppHandle,
    opacity: Option<f64>,
    blur: Option<f64>,
    shadow: Option<bool>,
    snap: Option<bool>,
    labels: Option<bool>,
) -> Result<(), String> {
    let mut file = widgets::load_widgets();
    if let Some(v) = opacity {
        file.settings.opacity = v.clamp(0.2, 1.0);
    }
    if let Some(v) = blur {
        file.settings.blur = v.clamp(0.0, 40.0);
    }
    if let Some(v) = shadow {
        file.settings.shadow = v;
    }
    if let Some(v) = snap {
        file.settings.snap = v;
    }
    if let Some(v) = labels {
        file.settings.labels = v;
    }
    widgets::save_widgets(&file)?;
    emit_widgets(&app);
    Ok(())
}

#[tauri::command]
fn widgets_theme_get() -> serde_json::Value {
    serde_json::to_value(widgets::load_widgets().settings).unwrap_or_default()
}

#[tauri::command]
fn widgets_report_rects(rects: Vec<RectDto>) {
    let rects: Vec<platform::HitRect> = rects
        .into_iter()
        .map(|r| platform::HitRect {
            x: r.x,
            y: r.y,
            w: r.w,
            h: r.h,
        })
        .collect();
    platform::set_widget_rects(rects);
}

/// Enable the widgets layer. The engine wallpaper window is the surface the
/// widgets paint on, so it is created/shown even when the boxes layer is off.
#[tauri::command]
async fn show_widgets_layer(
    app: AppHandle,
    _state: State<'_, AppState>,
) -> Result<String, String> {
    let seeded = widgets::ensure_starter_widgets();
    widgets::set_layer_enabled(true)?;
    platform::set_widgets_enabled(true);
    platform::ensure_wallpaper(&app)?;
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app2.state::<AppState>();
        let _ = platform::show_engine_wallpaper(&app2, &state);
    })
    .await
    .map_err(|e| e.to_string())?;
    emit_widgets(&app);
    Ok(if seeded {
        "小组件已启用：已放置时钟 / 天气 / 系统监控三个默认组件".into()
    } else {
        "小组件已启用：光标移入组件即可交互，移出则点击穿透到桌面".into()
    })
}

#[tauri::command]
fn hide_widgets_layer(app: AppHandle) -> Result<String, String> {
    widgets::set_layer_enabled(false)?;
    platform::set_widgets_enabled(false);
    platform::set_widget_rects(Vec::new());
    emit_widgets(&app);
    // Drop the engine window only when nothing else needs it.
    if !platform::any_enabled() {
        let app2 = app.clone();
        tauri::async_runtime::spawn(async move {
            let state = app2.state::<AppState>();
            let kind = state.wallpaper.lock().unwrap().current.kind.clone();
            if kind.is_empty() || kind == "gradient" {
                if let Some(w) = app2.get_webview_window("wallpaper") {
                    let _ = w.hide();
                }
                let mut spike = state.spike.lock().unwrap();
                spike.system_wallpaper = true;
            }
        });
    }
    Ok("小组件层已关闭".into())
}

/// CPU/RAM/disk/uptime/battery snapshot for the sysmon widget.
#[tauri::command]
fn system_stats() -> serde_json::Value {
    widgets::system_stats()
}

/// Now playing label/app for the media widget (window-title probe, no SMTC).
#[tauri::command]
fn media_now_playing() -> serde_json::Value {
    match platform::now_playing() {
        Some((label, app)) => serde_json::json!({ "label": label, "app": app }),
        None => serde_json::json!(null),
    }
}

#[tauri::command]
fn media_command(cmd: String) -> Result<(), String> {
    platform::media_command(&cmd)
}

/// Diagnostics + manual toggle for desktop adoption (child of SHELLDLL_DefView).
///
/// `on = None` reports only. `Some(true)` adopts the wallpaper surface; `Some(false)`
/// detaches it and returns to the top-level always-on-bottom strategy.
#[tauri::command]
fn desktop_adopt(app: AppHandle, on: Option<bool>) -> Result<serde_json::Value, String> {
    #[cfg(windows)]
    {
        let def = platform::find_defview();
        let mut out = serde_json::json!({
            "requested": platform::adopt_requested(),
            "defview": def.map(|h| h as i64),
        });
        let Some(win) = app.get_webview_window("wallpaper") else {
            return Err("壁纸窗口不存在".into());
        };
        let Ok(h) = win.hwnd() else {
            return Err("壁纸窗口无 HWND".into());
        };
        let hwnd = h.0 as isize;
        match on {
            None => {
                out["adopted"] = serde_json::json!(platform::is_adopted(hwnd));
            }
            Some(true) => {
                let msg = platform::adopt_into_desktop(hwnd)?;
                out["adopted"] = serde_json::json!(true);
                out["message"] = serde_json::json!(msg);
            }
            Some(false) => {
                platform::unadopt_from_desktop(hwnd);
                let _ = win.set_always_on_bottom(true);
                out["adopted"] = serde_json::json!(false);
            }
        }
        Ok(out)
    }
    #[cfg(not(windows))]
    {
        let _ = on;
        Err("仅 Windows 支持".into())
    }
}

/// The pid handed to `--restore-guard <pid>`, if that is how we were launched.
fn restore_guard_pid() -> Option<u32> {
    let mut it = std::env::args().skip_while(|a| a != "--restore-guard");
    it.next()?;
    it.next()?.trim().parse::<u32>().ok()
}

/// Start the companion process that restores the desktop when this process
/// dies without running its exit path.
///
/// The guard is a second copy of this exe, blocked on a handle to us. It costs
/// nothing while we live (one sleeping process) and replaces what no crash can
/// run: putting Explorer's icon layer and wallpaper back.
fn spawn_restore_guard() {
    #[cfg(windows)]
    {
        let exe = match std::env::current_exe() {
            Ok(p) => p,
            Err(e) => {
                blog(&format!("guard: cannot locate own exe ({e})"));
                return;
            }
        };
        match std::process::Command::new(exe)
            .arg("--restore-guard")
            .arg(std::process::id().to_string())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            Ok(c) => blog(&format!("guard: watching pid {} via pid {}", std::process::id(), c.id())),
            Err(e) => blog(&format!("guard: spawn failed ({e})")),
        }
    }
}

/// Route Rust panics into the debug log.
///
/// A panic inside a window procedure or a `user32` enumeration callback does
/// not print anywhere a human can see: it either aborts the process (the
/// desktop left icon-less) or surfaces as `0xC000041D`. Logging the payload and
/// location turns the next such death into a line with a file and line number.
fn install_panic_log() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "<unknown>".into());
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "<non-string payload>".into());
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("unnamed").to_string();
        blog(&format!("panic[{name}] at {loc}: {msg}"));
        prev(info);
    }));
}

/// Enable the interactive boxes layer on the engine wallpaper window.
#[tauri::command]
async fn show_boxes_window(app: AppHandle, _state: State<'_, AppState>) -> Result<String, String> {
    // DeskBox workflow: with the layer on, desktop icons sit behind the
    // wallpaper window — files stay reachable through a box bound to the
    // real desktop folder.
    let added = desktop_boxes::ensure_desktop_box();
    desktop_boxes::set_layer_enabled(true)?;
    platform::set_enabled(true);
    if desktop_boxes::hide_icons_pref() {
        let _ = desktop_shell::set_desktop_icons_hidden(true);
    } else {
        // Explicitly restore: sessions from the occluding era left
        // HideIcons=1 / a hidden SHELLDLL_DefView behind, and nothing ever
        // cleared them. Non-occluding mode must reset both at every launch.
        desktop_shell::restore_desktop_icons();
    }
    platform::ensure_wallpaper(&app)?;
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app2.state::<AppState>();
        let _ = platform::show_engine_wallpaper(&app2, &state);
    })
    .await
    .map_err(|e| e.to_string())?;
    emit_boxes(&app);
    Ok(if added {
        "盒子层已启用：已创建「桌面」盒子（桌面文件从盒子里打开），移出盒子即点击穿透"
    } else {
        "盒子层已启用：光标移入盒子即可交互，移出则点击穿透到桌面"
    }
    .into())
}

/// Disable the interactive boxes layer (wallpaper itself keeps running).
#[tauri::command]
fn hide_boxes_window(app: AppHandle) -> Result<String, String> {
    desktop_boxes::set_layer_enabled(false)?;
    platform::set_enabled(false);
    platform::set_rects(Vec::new());
    desktop_shell::restore_desktop_icons();
    // Gradient-only wallpaper has no value once boxes are gone — drop the
    // engine window so desktop icons are visible again. Unless the widgets
    // layer still lives on that same surface.
    if !platform::any_enabled() {
        let app2 = app.clone();
        tauri::async_runtime::spawn(async move {
            let state = app2.state::<AppState>();
            let kind = state.wallpaper.lock().unwrap().current.kind.clone();
            if kind.is_empty() || kind == "gradient" {
                if let Some(w) = app2.get_webview_window("wallpaper") {
                    let _ = w.hide();
                }
                let mut spike = state.spike.lock().unwrap();
                spike.system_wallpaper = true;
            }
        });
    }
    emit_boxes(&app);
    Ok("盒子层已关闭：桌面图标已恢复显示".into())
}

#[tauri::command]
async fn shell_open(path: String) -> Result<String, String> {
    // ShellExecuteW blocks (association resolution, DDE, UAC, process spawn).
    // A sync command runs on the main thread, so launching an app froze the
    // whole UI/event loop — the "mouse won't move" lag. Run it off-thread.
    let p = path.clone();
    tauri::async_runtime::spawn_blocking(move || shell_ops::shell_execute("open", &p, None))
        .await
        .map_err(|e| e.to_string())??;
    Ok(path)
}

#[tauri::command]
async fn shell_reveal(path: String) -> Result<String, String> {
    let p = path.clone();
    tauri::async_runtime::spawn_blocking(move || shell_ops::reveal_in_explorer(&p))
        .await
        .map_err(|e| e.to_string())??;
    Ok(path)
}

#[tauri::command]
async fn files_delete(paths: Vec<String>) -> Result<serde_json::Value, String> {
    let count = paths.len();
    tauri::async_runtime::spawn_blocking(move || shell_ops::delete_to_recycle(&paths))
        .await
        .map_err(|e| e.to_string())??;
    Ok(serde_json::json!({ "ok": true, "deleted": count }))
}

#[tauri::command]
async fn file_rename(path: String, new_name: String) -> Result<serde_json::Value, String> {
    let target =
        tauri::async_runtime::spawn_blocking(move || shell_ops::rename(&path, &new_name))
            .await
            .map_err(|e| e.to_string())??;
    Ok(serde_json::json!({ "ok": true, "path": target }))
}

#[tauri::command]
async fn files_move(paths: Vec<String>, dest_dir: String) -> Result<serde_json::Value, String> {
    let dest = dest_dir.clone();
    let moved =
        tauri::async_runtime::spawn_blocking(move || shell_ops::move_paths(&paths, &dest_dir))
            .await
            .map_err(|e| e.to_string())??;
    Ok(serde_json::json!({ "ok": true, "moved": moved, "dest": dest }))
}

#[tauri::command]
async fn folder_create(parent: String, name: String) -> Result<serde_json::Value, String> {
    let path =
        tauri::async_runtime::spawn_blocking(move || shell_ops::create_dir(&parent, &name))
            .await
            .map_err(|e| e.to_string())??;
    Ok(serde_json::json!({ "ok": true, "path": path }))
}

/// The real Windows shell verb tree for a file/folder, merged into the box's
/// glass menu. COM (IContextMenu) can be slow with shell extensions, so it runs
/// off the main thread like the other shell ops.
#[tauri::command]
async fn shell_context_verbs(path: String) -> Result<Vec<shell_menu::NativeVerb>, String> {
    tauri::async_runtime::spawn_blocking(move || shell_menu::context_verbs(&path))
        .await
        .map_err(|e| e.to_string())?
}

/// Invoke a native verb. `verb` is the canonical name when known, else "" and
/// `offset` (the command id from extraction) drives a shell-extension verb.
#[tauri::command]
async fn shell_invoke_verb(path: String, offset: u32, verb: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || shell_menu::invoke_verb(&path, offset, &verb))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn desktop_dir() -> String {
    shell_ops::known_desktop_dir()
}

#[tauri::command]
fn public_desktop_dir() -> String {
    shell_ops::public_desktop_dir()
}

#[tauri::command]
fn organize_preview(desktop_dir: String) -> serde_json::Value {
    desktop_boxes::organize_preview(&desktop_dir)
}

#[tauri::command]
fn organize_desktop(desktop_dir: String, dest_root: String, mode: String) -> serde_json::Value {
    desktop_boxes::organize_desktop(&desktop_dir, &dest_root, &mode)
}

#[tauri::command]
fn path_is_dir(path: String) -> bool {
    std::path::Path::new(&path).is_dir()
}

#[tauri::command]
async fn folder_list(path: String) -> Result<serde_json::Value, String> {
    // read_dir + a stat per entry (hundreds for a big folder) must not run on
    // the main thread: splitting into type sub-boxes fired this 7× and froze
    // the UI. Off-load it like every other heavy command.
    tauri::async_runtime::spawn_blocking(move || folder_list_sync(path))
        .await
        .map_err(|e| e.to_string())?
}

fn folder_list_sync(path: String) -> Result<serde_json::Value, String> {
    use std::time::UNIX_EPOCH;
    let d = std::path::Path::new(&path);
    if !d.is_dir() {
        return Err(format!("不是目录: {path}"));
    }
    let mut items = Vec::new();
    let rd = std::fs::read_dir(d).map_err(|e| e.to_string())?;
    for e in rd.flatten() {
        let p = e.path();
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        // Shell bookkeeping, not content: `desktop.ini` shows up as a gear
        // tile in the launchpad grid, and Thumbs.db/.DS_Store are pure
        // metadata. Explorer hides these by default; so do we. Same for the
        // hidden attribute — a folder's dotfiles are not launchpad items.
        let meta = std::fs::metadata(&p).ok();
        let lower = name.to_ascii_lowercase();
        if lower == "desktop.ini" || lower == "thumbs.db" || lower == ".ds_store" {
            continue;
        }
        #[cfg(windows)]
        if meta
            .as_ref()
            .map(|m| {
                use std::os::windows::fs::MetadataExt;
                m.file_attributes() & 0x2 != 0
            })
            .unwrap_or(false)
        {
            continue;
        }
        let is_dir = p.is_dir();
        let (size, modified_ms) = meta
            .map(|m| {
                let size = if m.is_dir() { 0 } else { m.len() };
                let modified = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                (size, modified)
            })
            .unwrap_or((0, 0));
        let full = p.to_string_lossy().to_string();
        // A cached 256px cover, if one already exists, is what the grid should
        // load. The wallpaper folder holds 8K PNGs and thirty decoded originals
        // for 52x38 tiles is what made the view toggle stutter. This is one stat
        // per entry — nothing is decoded here, generation stays on the backfill
        // thread.
        let thumb = if is_dir {
            None
        } else {
            config::existing_thumb(&full)
        };
        items.push(serde_json::json!({
            "name": name,
            "path": full,
            "isDir": is_dir,
            "size": size,
            "modifiedMs": modified_ms,
            "thumb": thumb,
        }));
    }
    items.sort_by_key(|x| {
        (
            !x["isDir"].as_bool().unwrap_or(false),
            x["name"].as_str().unwrap_or("").to_lowercase(),
        )
    });
    // Whatever we just showed without a cover is now the highest-priority
    // decode work there is: the caller is looking at it. Queuing here costs one
    // stat per entry and no new round trip for the page.
    let bare: Vec<String> = items
        .iter()
        .filter(|x| x["isDir"].as_bool() != Some(true) && x["thumb"].is_null())
        .filter_map(|x| x["path"].as_str().map(|s| s.to_string()))
        .collect();
    if !bare.is_empty() {
        config::thumb_want(&bare);
    }
    Ok(serde_json::json!({ "items": items }))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]

/// Auto wallpaper rotation on a background thread. The old front-end
/// setInterval died whenever the main window was hidden to the tray
/// (WebView2 throttles timers on hidden pages) — the setting silently did
/// nothing. Runs the same sequence_next chain off the main thread.
fn spawn_auto_switch(app: tauri::AppHandle) {
    std::thread::Builder::new()
        .name("nextdesktop-auto-switch".into())
        .spawn(move || {
            let (tx, rx) = std::sync::mpsc::sync_channel::<()>(1);
            let _ = config::SWITCH_WAKE.set(tx);
            let mut last = std::time::Instant::now();
            // Next wake: 2 s to read the setting once, then sleep to the
            // deadline. `set_switch_interval` nudges the channel, so a changed
            // interval applies at once instead of on the next tick; the 5 s cap
            // self-corrects if a nudge is ever lost.
            let mut wait = std::time::Duration::from_secs(2);
            loop {
                let _ = rx.recv_timeout(wait);
                let sec = config::load().switch_interval_sec;
                if sec == 0 {
                    last = std::time::Instant::now();
                    wait = std::time::Duration::from_secs(3600);
                    continue;
                }
                // Suspended (fullscreen app or battery saver): the switch would
                // be invisible anyway. Restarting the clock here also means the
                // wallpaper does not change the second a game closes.
                if platform::suspend::is_suspended() {
                    last = std::time::Instant::now();
                    wait = std::time::Duration::from_secs(2);
                    continue;
                }
                let period = std::time::Duration::from_secs(u64::from(sec));
                // Read `elapsed()` once and let the comparison and the
                // subtraction share the value. The old code read it twice, so a
                // second read that crossed the deadline made the subtraction
                // underflow and killed the rotation thread for the rest of the
                // session (`overflow when subtracting durations`).
                let since = last.elapsed();
                if since < period {
                    wait = (period - since).min(std::time::Duration::from_secs(5));
                    continue;
                }
                wait = std::time::Duration::from_secs(5);
                last = std::time::Instant::now();
                let state = app.state::<AppState>();
                let mut cfg = config::load();
                let Some(item) = config::next_item(&mut cfg) else {
                    continue;
                };
                if config::save(&cfg).is_err() {
                    continue;
                }
                let req = ApplyWallpaperRequest {
                    kind: item.kind.clone(),
                    path: item.path.clone(),
                };
                let app2 = app.clone();
                let _ = wallpaper::apply(&app2, &state, req);
                blog(&format!("auto-switch: {}", item.name));
            }
        })
        .ok();
}

/// Thumbnail backfill, on its own thread.
///
/// It used to live in the settings page (`pumpThumbs`): sleep 12 s, then walk
/// the sequence three items at a time with 220 ms pauses, re-fetching the whole
/// config between batches. Two things were wrong with that. The 12 s was a blind
/// guess at "let startup settle" (the same shape as the 1500 ms sleep this
/// replaces), and since the settings window is now built on demand, that code
/// only runs once someone opens settings — a machine with a fresh folder showed
/// "…" placeholders in the wallpaper grid until then, which is what "壁纸预览
/// 缓慢" actually was. Here the sequence gets its thumbs right after the desktop
/// is up, and the page only has to listen.
fn spawn_thumb_backfill(app: tauri::AppHandle) {
    std::thread::Builder::new()
        .name("nextdesktop-thumbs".into())
        .spawn(move || {
            let (tx, rx) = std::sync::mpsc::sync_channel::<()>(1);
            let _ = config::THUMB_WAKE.set(tx);
            // One measured wait instead of twelve: the first wallpaper frame owns
            // the CPU for the moment it takes to appear.
            let _ = rx.recv_timeout(std::time::Duration::from_secs(2));
            let mut last_park_note = u64::MAX;
            loop {
                // A fullscreen app or battery saver is not the time to decode
                // two-thousand-megapixel JPEGs.
                if platform::suspend::is_suspended() {
                    let _ = rx.recv_timeout(std::time::Duration::from_secs(30));
                    continue;
                }
                // Boxes first: those covers are what a folder on the desktop is
                // waiting on. The rotation is background work by comparison, so
                // it resumes only once nothing is pending in front of the user.
                let ready = config::thumb_wants_generate(8);
                if !ready.is_empty() {
                    let _ = app.emit(
                        "thumbs://ready",
                        ready
                            .iter()
                            .map(|(src, thumb)| {
                                serde_json::json!({ "src": src, "thumb": thumb })
                            })
                            .collect::<Vec<_>>(),
                    );
                }
                if config::thumb_wants_pending() > 0 {
                    // Still backlogged — keep going without the 300 ms the
                    // sequence paces itself with.
                    std::thread::sleep(std::time::Duration::from_millis(80));
                    continue;
                }
                let r = config::thumbs_generate_batch(3);
                let generated = r["generated"].as_u64().unwrap_or(0);
                let remaining = r["remaining"].as_u64().unwrap_or(0);
                if generated > 0 {
                    let _ = app.emit("thumbs://batch", &r);
                }
                if remaining == 0 {
                    // Parked until a sequence change lands (see `config::save`).
                    // The 5-minute ceiling only catches a nudge lost to a full
                    // queue or a thumb file deleted from disk behind a
                    // still-recorded path.
                    let _ = rx.recv_timeout(std::time::Duration::from_secs(300));
                    continue;
                }
                if generated == 0 {
                    // Nothing was produced and work still remains, i.e. these
                    // sources cannot be decoded (or no longer exist). Retrying is
                    // not progress: the old front-end loop stopped on exactly this
                    // (`if (!r.generated) break`), and without the same guard the
                    // thread re-read 141 entries and re-attempted the same dead
                    // decodes forever. Say it once per distinct backlog, then park.
                    if remaining != last_park_note {
                        last_park_note = remaining;
                        blog(&format!(
                            "thumbs: {remaining} items have no cover and cannot be decoded — \
                             parked until the sequence changes"
                        ));
                    }
                    let _ = rx.recv_timeout(std::time::Duration::from_secs(300));
                    continue;
                }
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
        })
        .ok();
}

/// One IP lookup per launch, for the user who already chose "IP 定位" and left
/// the weather layer on. A machine showing no weather never spends the free
/// geolocation quotas (they are per-IP and small), and a city someone picked by
/// hand (`mode == "manual"`) is never overwritten.
///
/// Fires at 8 s, i.e. deliberately *before* the refresher's first round at 15 s,
/// so that round reads the freshly resolved coordinates instead of the stale ones.
fn spawn_startup_geolocate() {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(8)).await;
        let cfg = config::load();
        if !cfg.weather.enabled || cfg.weather.mode != "auto" {
            return;
        }
        let Ok(g) = weather_geo::geo_from_ip().await else {
            blog("weather_geo: startup locate failed — keeping the stored location");
            return;
        };
        let (Some(lat), Some(lon)) = (g["lat"].as_f64(), g["lon"].as_f64()) else {
            blog("weather_geo: startup locate returned no coordinates");
            return;
        };
        let city = g["city"].as_str().unwrap_or("未知").to_string();
        let country = g["country"].as_str().unwrap_or("??").to_string();
        if let Err(e) = config::set_weather_location(lat, lon, &city, &country, "auto") {
            blog(&format!(
                "weather_geo: could not save located position — {e}"
            ));
            return;
        }
        blog(&format!(
            "weather_geo: located {city} {lat:.3},{lon:.3} via {}",
            g["source"].as_str().unwrap_or("?")
        ));
    });
}

/// The one weather poller. One round per 10 minutes — Open-Meteo refreshes on a
/// similar cadence, the readings are decorative, and a tighter loop would only
/// spend the laptop's radio. A first round waits 15 s so boot stays off the
/// network path (and after the startup IP locate at 8 s).
fn spawn_weather_refresher(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(15)).await;
        loop {
            let wait = refresh_weather(&app).await;
            tokio::time::sleep(wait).await;
        }
    });
}

/// One round; returns the pause before the next one. Also called straight from
/// `dock_set_clock_flags` when the user turns the dock column on, so the reading
/// appears without waiting for the loop.
///
/// Two things consume a reading: the dock column and, while the weather layer is
/// on, the FX preset. The gate used to be the dock column alone, so with the
/// gadget off (which is the default) nothing ever fetched — the wallpaper layer
/// kept whatever preset the panel had last clicked, and "real weather" only ever
/// appeared if the user pressed a button.
async fn refresh_weather(app: &AppHandle) -> std::time::Duration {
    let settings = dock::load().settings;
    let cfg = config::load();
    let gadget = settings.show_clock && settings.show_weather;
    if !gadget && !cfg.weather.enabled {
        return std::time::Duration::from_secs(600);
    }
    // Suspended for a fullscreen app or battery saver: nobody is looking at
    // the desktop, so re-probe soon instead of spending the radio now.
    if platform::suspend::is_suspended() {
        return std::time::Duration::from_secs(60);
    }
    match weather::fetch_current(cfg.weather.lat, cfg.weather.lon).await {
        Ok(snapshot) => {
            remember_weather(app, snapshot.clone());
            if gadget {
                let temp = weather::gadget_temp(snapshot.temperature_c);
                let cond = weather::condition_zh(snapshot.weather_code).to_string();
                dock_native::native_set_weather(temp, cond);
            }
            if cfg.weather.enabled {
                if let Err(e) = apply_weather_to_fx(app, &snapshot, false).await {
                    blog(&format!("weather: reading fetched but not applied — {e}"));
                }
            }
            std::time::Duration::from_secs(600)
        }
        Err(e) => {
            blog(&format!("weather: fetch failed {e}"));
            // The dock drops the column itself once the reading ages out.
            std::time::Duration::from_secs(120)
        }
    }
}

#[tauri::command]
fn backup_create() -> Result<String, String> {
    desktop_boxes::backup_create()
}

#[tauri::command]
fn backup_list() -> Vec<serde_json::Value> {
    desktop_boxes::backup_list()
}

#[tauri::command]
fn backup_apply(id: String) -> Result<(), String> {
    desktop_boxes::backup_apply(&id)
}

#[tauri::command]
fn backup_delete(id: String) -> Result<(), String> {
    desktop_boxes::backup_delete(&id)
}

/// `schtasks` is the only way to launch this app at logon *elevated* without a
/// UAC prompt: a Run-key entry starts unelevated, and because this binary asks
/// for administrator it either fails silently or leaves the user staring at a
/// consent dialog before they have even logged in. A logon task with
/// `/RL HIGHEST` is started by the Task Scheduler service with the same token.
fn schtasks(args: &[&str]) -> (i32, String) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    match std::process::Command::new("schtasks.exe")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        Ok(o) => {
            let text = String::from_utf8_lossy(&o.stdout).to_string()
                + &String::from_utf8_lossy(&o.stderr);
            (o.status.code().unwrap_or(-1), text.trim().to_string())
        }
        Err(e) => (-1, e.to_string()),
    }
}

const AUTOSTART_TASK: &str = "NextDesktop";
const LEGACY_AUTOSTART_TASK: &str = "NexDesk";

/// Drop the old Run-key entries, which is what earlier builds wrote. One of
/// them carried a literal backslash-quote pair, so Windows could never have
/// launched it. Both the legacy NexDesk value and the current one are removed.
fn autostart_clear_run_key() {
    use crate::win32::{RegCloseKey, RegOpenKeyExW};
    #[link(name = "advapi32")]
    extern "system" {
        fn RegDeleteValueW(h: isize, name: *const u16) -> i32;
    }
    const HKCU: isize = 0x8000_0001u32 as isize;
    const KEY_SET_VALUE: u32 = 0x0002;
    let sub: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Run"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    for label in [AUTOSTART_TASK, LEGACY_AUTOSTART_TASK] {
        let name: Vec<u16> = label.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let mut hk = 0isize;
            if RegOpenKeyExW(HKCU, sub.as_ptr(), 0, KEY_SET_VALUE, &mut hk) == 0 && hk != 0 {
                let _ = RegDeleteValueW(hk, name.as_ptr());
                RegCloseKey(hk);
            }
        }
    }
}

/// Move the old `NexDesk` logon task to the new `NextDesktop` name. If the
/// old task was enabled, recreate it for this executable and remove the old
/// entry so Task Scheduler does not keep a stale copy after an upgrade.
fn migrate_legacy_autostart() {
    autostart_clear_run_key();
    let (old_code, _) = schtasks(&["/Query", "/TN", LEGACY_AUTOSTART_TASK]);
    if old_code != 0 {
        return;
    }
    let (del_code, del_out) = schtasks(&["/Delete", "/TN", LEGACY_AUTOSTART_TASK, "/F"]);
    blog(&format!("autostart: delete legacy task -> {del_code} {del_out}"));
    if del_code != 0 {
        return;
    }
    if !autostart_get() {
        match autostart_set(true) {
            Ok(v) => blog(&format!("autostart: migrated legacy task -> {v}")),
            Err(e) => blog(&format!("autostart: migrate legacy task failed -> {e}")),
        }
    }
}

#[tauri::command]
fn autostart_set(enabled: bool) -> Result<bool, String> {
    autostart_clear_run_key();
    if !enabled {
        let (code, out) = schtasks(&["/Delete", "/TN", AUTOSTART_TASK, "/F"]);
        blog(&format!("autostart: delete task -> {code} {out}"));
        if code == 0 || out.contains("cannot find") || out.contains("找不到") {
            return Ok(false);
        }
        return Err(format!("删除启动任务失败: {out}"));
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = exe.to_string_lossy().to_string();
    let (code, out) = schtasks(&[
        "/Create",
        "/TN",
        AUTOSTART_TASK,
        "/TR",
        &format!("\"{exe}\""),
        "/SC",
        "ONLOGON",
        "/RL",
        "HIGHEST",
        "/F",
    ]);
    blog(&format!("autostart: create task -> {code} {out}"));
    if code != 0 {
        return Err(format!("创建启动任务失败: {out}"));
    }
    Ok(true)
}

#[tauri::command]
fn autostart_get() -> bool {
    let (code, _) = schtasks(&["/Query", "/TN", AUTOSTART_TASK]);
    code == 0
}
/// Called once per launch: if the user has autostart on, re-point the task at
/// this image. Cheap (one `schtasks` call) and it is what makes "moved the
/// .exe" stop being a silent autostart failure.
fn autostart_refresh() {
    if !autostart_get() {
        return;
    }
    if let Ok(exe) = std::env::current_exe() {
        let exe = exe.to_string_lossy().to_string();
        let (code, out) = schtasks(&[
            "/Create",
            "/TN",
            AUTOSTART_TASK,
            "/TR",
            &format!("\"{exe}\""),
            "/SC",
            "ONLOGON",
            "/RL",
            "HIGHEST",
            "/F",
        ]);
        blog(&format!("autostart: refresh -> {code} {out}"));
    }
}

#[tauri::command]
fn boxes_theme_set(
    opacity: Option<f64>,
    blur: Option<f64>,
    show_title: Option<bool>,
    auto_collapse: Option<bool>,
) -> Result<(), String> {
    let mut file = desktop_boxes::load_boxes();
    if let Some(v) = opacity {
        file.settings.opacity = v.clamp(0.2, 0.98);
    }
    if let Some(v) = blur {
        file.settings.blur = v.clamp(0.0, 40.0);
    }
    if let Some(v) = show_title {
        file.settings.show_title = v;
    }
    if let Some(v) = auto_collapse {
        file.settings.auto_collapse = v;
    }
    desktop_boxes::save_boxes(&file)?;
    if let Some(app) = crate::platform::current_app() {
        use tauri::Emitter;
        let _ = app.emit("boxes://changed", serde_json::json!({}));
    }
    Ok(())
}

#[tauri::command]
fn boxes_theme_get() -> serde_json::Value {
    serde_json::to_value(desktop_boxes::load_boxes().settings).unwrap_or_default()
}

#[tauri::command]
fn box_merge_as_tab(target_id: String, source_id: String) -> Result<(), String> {
    desktop_boxes::box_merge_as_tab(&target_id, &source_id)
}

#[tauri::command]
fn box_split_tab(id: String, folder: String, filter: String) -> Result<(), String> {
    desktop_boxes::box_split_tab(&id, &folder, &filter)
}

#[tauri::command]
fn organize_rules_get() -> serde_json::Value {
    serde_json::to_value(desktop_boxes::load_boxes().organize_rules).unwrap_or_default()
}

#[tauri::command]
fn organize_rules_set(rules: Vec<desktop_boxes::OrganizeRule>) -> Result<(), String> {
    let mut file = desktop_boxes::load_boxes();
    file.organize_rules = rules;
    desktop_boxes::save_boxes(&file)
}

#[tauri::command]
fn organize_execute() -> Result<serde_json::Value, String> {
    let (moved, skipped, failed) = desktop_boxes::organize_by_rules()?;
    Ok(serde_json::json!({ "moved": moved, "skipped": skipped, "failed": failed }))
}

#[tauri::command]
fn organize_auto_get() -> bool {
    desktop_boxes::load_boxes().auto_organize
}

#[tauri::command]
fn organize_auto_set(enabled: bool) -> Result<(), String> {
    let mut file = desktop_boxes::load_boxes();
    file.auto_organize = enabled;
    desktop_boxes::save_boxes(&file)
}

#[tauri::command]
fn hw_accel_set(enabled: bool) -> Result<(), String> {
    config::set_hw_accel(enabled)
}

#[tauri::command]
fn pause_on_fullscreen_set(enabled: bool) -> Result<(), String> {
    config::set_pause_on_fullscreen(enabled).map(|_| ())
}

#[tauri::command]
fn pause_on_battery_set(enabled: bool) -> Result<(), String> {
    config::set_pause_on_battery(enabled).map(|_| ())
}

/// Live suspension state, so the panel can explain why the weather is frozen.
#[tauri::command]
fn suspend_status() -> serde_json::Value {
    serde_json::json!({
        "suspended": platform::suspend::is_suspended(),
        "reason": platform::suspend::reason_name(platform::suspend::reason()),
    })
}

pub fn run() {
    // One process owns the desktop. Without this guard a second launch (double
    // click, autostart racing a manual start, a relaunch while the old copy is
    // still shutting down) built a whole second set of windows — wallpaper,
    // dock, start, every box and widget — and the user saw the app "open" again
    // and again. A named mutex is the cheapest honest answer: the loser exits
    // before it touches anything.
    if !single_instance_guard() {
        return;
    }
    let _ = STARTED.set(std::time::Instant::now());
    // Where this process actually lives. `blog` writes into `temp_dir`, so when
    // a launch produces no log at all the only way to tell "startup never ran"
    // from "it ran somewhere else" is to stamp the answer before the mutex and
    // the first Tauri call.
    let msg = format!(
        "startup: env temp={} appdata={} exe={}",
        std::env::temp_dir().display(),
        std::env::var_os("APPDATA")
            .map(|v| v.to_string_lossy().to_string())
            .unwrap_or_else(|| "?".into()),
        std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "?".into()),
    );
    blog(&msg);
    // The same line beside the executable, but only when `%TEMP%` was not the
    // directory `blog` ended up using. A process that cannot write anywhere it
    // normally keeps its scratch files produces no log at all, and the launch
    // then looks identical to one that never started; the executable's own
    // folder is the one place that is almost always reachable, so it carries
    // the answer ("which directory did we settle for") plus the failure.
    if crate::paths::work_dir() != std::env::temp_dir() {
        if let Some(dir) = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        {
            let _ = std::fs::write(
                dir.join("nextdesktop-env.log"),
                format!("{}work_dir={}\n", msg, crate::paths::work_dir().display()),
            );
        }
    }
    // Resolve the app data root ONCE, before any module reads its config.
    // Migration runs first so a user upgrading from the old NexDesk build
    // keeps their config/boxes/dock/thumbnails under the new folder and no
    // duplicate legacy directory is left behind.
    crate::paths::migrate_legacy_data();
    // On a fresh machine this is %APPDATA%\com.nextdesktop.app, not the
    // developer's checkout path — every previous version hardcoded
    // <repo>, so config never persisted anywhere else.
    crate::paths::init(None);
    install_panic_log();
    // Read-only probe of "which desktop icon is under this point", used by the
    // verification scripts. It has to answer while the real instance is already
    // running, so it is handled before the single-instance mutex.
    if std::env::args().any(|a| a == "--iconprobe") {
        desktop_shell::icon_probe_cli();
        return;
    }
    // Empirical pin for the dock's taskbar-flash attention: flashes a throwaway
    // window and records whether HSHELL_FLASH arrives. Runs before the mutex so
    // it answers while the real instance is up; touches none of the user's apps.
    if std::env::args().any(|a| a == "--flash-probe") {
        dock_native::flash_probe();
        return;
    }
    // Headless dump of the IME flyout's list (TSF profiles), for verifying the
    // list is complete without opening any UI. Runs before the mutex.
    if std::env::args().any(|a| a == "--ime-probe") {
        ime::ime_probe();
        return;
    }
    // Companion of every running instance (`--restore-guard <pid>`): it holds a
    // handle on the app and, when the app goes away for *any* reason — crash,
    // Task Manager, logoff — hands the desktop back and, if the death was not
    // a clean quit, brings the app up again. Without it, a crash left the
    // desktop icon-less with nothing to run the restore path.
    if let Some(pid) = restore_guard_pid() {
        desktop_shell::restore_guard(pid);
        return;
    }
    // The manifest's highestAvailable only covers shell launches; a
    // CreateProcess launch (autostart, `cmd start`) leaves this process Medium
    // while the apps it manages run High, and UIPI silently eats the dock's
    // ShowWindow/SetForegroundWindow. Self-elevate before the mutex so the
    // elevated copy is the one that claims the instance. CLI probes stay out.
    #[cfg(manifest_elevated)]
    {
        if std::env::args().count() <= 1 && shell_ops::ensure_elevated() {
            return;
        }
    }
    // WebView2 GPU toggle must be set before any WebView is created.
    // `--disable-http-cache` too: when NextDesktop.exe is replaced in place the
    // tauri://asset keys survive, and the profile's HTTP cache kept serving
    // the previous build's frontend bundle (measured: Cache_Data untouched
    // for a day while the new exe logged the new code path every launch) —
    // so native fixes "did nothing" while the stale JS/CSS stayed on screen.
    let mut wv2_args = String::from("--disable-http-cache");
    // Debug-only: expose a WebView2 remote-debugging endpoint so the wallpaper
    // surface (which can never take focus) can be inspected from Edge DevTools.
    // Kept off by default; opt in with NEXDESK_DEBUG_WEBVIEW=1.
    if std::env::var("NEXDESK_DEBUG_WEBVIEW").as_deref() == Ok("1") {
        wv2_args.push_str(" --remote-debugging-port=9222");
    }
    if !config::load().hw_accel {
        wv2_args.push_str(" --disable-gpu");
    }
    std::env::set_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", &wv2_args);
    blog(&format!("webview2 args: {}", wv2_args));
    // `--icons=hide|show|toggle`: drive the Explorer icon layer from a script
    // without touching the mouse. Handled before the single-instance guard so it
    // works while the app is already running, which is also how this gets
    // verified after a build (a real double-click cannot be replayed reliably).
    if let Some(mode) = std::env::args().find_map(|a| a.strip_prefix("--icons=").map(str::to_string)) {
        let result = match mode.as_str() {
            "hide" => desktop_shell::set_desktop_icons_hidden(true).map(|()| true),
            "show" => desktop_shell::set_desktop_icons_hidden(false).map(|()| false),
            _ => desktop_shell::toggle_desktop_icons(),
        };
        match result {
            Ok(hidden) => {
                blog(&format!("cli: icons -> hidden={hidden}"));
                println!("icons hidden={hidden}");
            }
            Err(e) => {
                blog(&format!("cli: icons failed: {e}"));
                eprintln!("icons failed: {e}");
            }
        }
        return;
    }
    // Single instance: a second launch exits quietly.
    unsafe {
        extern "system" {
            fn CreateMutexW(attrs: *mut std::ffi::c_void, initial: i32, name: *const u16) -> isize;
            fn GetLastError() -> u32;
        }
        use std::os::windows::ffi::OsStrExt as _;
        let name: Vec<u16> = std::ffi::OsStr::new("NextDesktopSingleInstance")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        CreateMutexW(std::ptr::null_mut(), 0, name.as_ptr());
        if GetLastError() == 183 {
            // ERROR_ALREADY_EXISTS — leave the running instance alone.
            // A second launch deliberately does NOT open the settings window.
            // It used to `signal_open_settings()` when no window was found, so
            // that a double-click "didn't look like nothing happened" — but the
            // settings window is built on demand, so on a desktop where nobody
            // had opened it that signal *created* one. The result was a stray
            // settings box appearing on launch, and worse: launching a freshly
            // built exe over a still-running old instance silently quit the new
            // one and popped the old one's settings window, so it looked like
            // the new build had run when it never had. A background desktop app
            // should just exit quietly here; the tray and dock are the real
            // entry points to settings.
            return;
        }
    }
    if std::env::args().any(|a| a == "--selftest") {
        selftest();
        return;
    }
    // Split of the time `setup entered` reports: everything above is our own
    // startup work (data root, one config parse, the single-instance mutex),
    // everything from here on is Tauri/WebView2 — building the context and the
    // `main` window declared in tauri.conf.json happens before setup runs.
    blog(&format!("startup: entering builder +{}ms", startup_ms()));
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![
            weather_layer_start,
            weather_layer_stop,
            weather_layer_reassert,
            weather_occluders,
            wallpaper_apply,
            wallpaper_current,
            theme_luma,
            wallpaper_glass_thumb,
            launchpad_corners,
            wallpaper_video_get,
            wallpaper_video_set,
            wallpaper_program_get,
            wallpaper_program_set,
            wallpaper_program_clips_get,
            wallpaper_program_clips_set,
            fx_get_config,
            fx_set_config,
            fx_set_schedule,
            weather_fetch,
            weather_ensure,
            weather_last,
            config_get,
            config_set,
            settings_live_apply,
            theme_get,
            theme_set,
            theme_apply,
            theme_reload,
            theme_open_dir,
            theme_save,
            theme_duplicate,
            theme_delete,
            icons_for,
            library_scan,
            backup_create,
            backup_list,
            backup_apply,
            backup_delete,
            autostart_set,
            autostart_get,
            boxes_theme_set,
            boxes_theme_get,
            widget_move,
            widget_resize,
            box_move,
            box_resize,
            box_resize_ghost_cmd,
            box_resize_native,
            probe_note,
            box_editing,
            drag_native,
            resize_native,
            box_merge_as_tab,
            box_split_tab,
            organize_rules_get,
            organize_rules_set,
            organize_execute,
            organize_auto_get,
            organize_auto_set,
            hw_accel_set,
            pause_on_fullscreen_set,
            pause_on_battery_set,
            suspend_status,
            sequence_shuffle,
            sequence_next,
            sequence_set_index,
            wallpaper_fill_set,
            switch_interval_set,
            sequence_random_set,
            wallpaper_import,
            wallpaper_delete,
            program_clips_list,
            program_preview_save,
            hud_resize,
            hud_sync,
            weather_geo_ip,
            weather_search_city,
            weather_save_location,
            weather_set_enabled,
            desktop_icons_toggle,
            desktop_icons_set,
            taskbar_accent_set,
            wallpaper_report_viewport,
            dock_get,
            page_log,
            icon_for_lnk,
            open_settings,
            dock_unblock,
            dock_blocked,
            dock_set_settings,
            dock_set_clock_flags,
            dock_set_auto_hide,
            dock_get_settings,
            display_monitors,
            user_name,
            power_action,
            dock_add,
            start_menu_apps,
            dock_remove,
            dock_set_enabled,
            launchpad_get,
            launchpad_add,
            launchpad_remove,
            launchpad_reorder,
            launchpad_boxes_get,
            launchpad_box_add,
            launchpad_box_add_child,
            launchpad_box_add_items,
            launchpad_box_add_tab,
            launchpad_box_remove,
            launchpad_box_remove_tab,
            launchpad_box_rename,
            launchpad_import_desktop_boxes,
            start_menu_hold,
            boxes_get,
            boxes_save,
            organize_preview,
            organize_desktop,
            show_boxes_window,
            hide_boxes_window,
            boxes_report_rects,
            boxes_set_interactive_override,
            boxes_set_menu_open,
            widgets_get,
            widgets_save,
            widgets_theme_set,
            widgets_theme_get,
            widgets_report_rects,
            show_widgets_layer,
            hide_widgets_layer,
            system_stats,
            media_now_playing,
            media_command,
            desktop_adopt,
            shell_open,
            shell_reveal,
            files_delete,
            file_rename,
            files_move,
            folder_create,
            shell_context_verbs,
            shell_invoke_verb,
            desktop_dir,
            public_desktop_dir,
            path_is_dir,
            folder_list,
            net_panel_status,
            net_wifi_connect,
            net_wifi_join,
            net_wifi_disconnect,
            net_wifi_forget,
            tray_panel,
            tray_refresh,
            tray_system_overflow,
            tray_activate,
            tray_icon,
            audio_panel,
            audio_set_volume,
            audio_set_mute,
            audio_set_master,
            audio_set_master_mute,
            audio_devices,
            audio_set_default_device,
            ime_panel_status,
            ime_select,
            flyout_fit,
            flyout_menu_pick,
            flyout_hide
        ])
        .setup(|app| {
            platform::store_app_handle(app.handle());
            // Panic hook: any crash in the native dock/rendering paths gets
            // logged so flash-exits are diagnosable.
            std::panic::set_hook(Box::new(|info| {
                crate::blog(&format!("PANIC: {}", info));
            }));
            platform::cleanup_temp_wallpapers();
            // Appearance presets have to be live before the first native paint:
            // the dock capsule and the flyout read `theme::glass_alpha/rim` at
            // paint time, and every page pulls `theme_get` on boot.
            {
                let cfg = config::load();
                theme::set_prefs(cfg.theme);
                // Themes: seed the shipped ones (never overwriting), then make
                // the saved id live. Falls back to the default document if the
                // user deleted or broke the file, so a bad theme is a look
                // change, never a boot failure.
                theme::seed_themes();
                let doc = theme::activate(&cfg.theme_id).unwrap_or_else(|e| {
                    blog(&format!("theme: {e} — falling back to graphite"));
                    let d = theme::ThemeDoc::graphite();
                    theme::set_doc(d.clone());
                    d
                });
                blog(&format!(
                    "theme: material={:?} motion={:?} radius={:?} doc={} ({})",
                    cfg.theme.material, cfg.theme.motion, cfg.theme.radius, doc.id, doc.name
                ));
            }
            // Edits to `<themes>/<id>.json` land without a restart or a click.
            spawn_theme_watcher(app.handle().clone());
            // Warm the launcher's icon cache in the background (disk-cached, so
            // this is only expensive the first run after a new install).
            std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_secs(4));
                dock::prewarm_start_menu_icons();
                blog("start-menu icons: prewarm done");
            });
            blog(&format!(
                "startup: NextDesktop {} ({}) root={} setup entered +{}ms",
                env!("CARGO_PKG_VERSION"),
                if cfg!(debug_assertions) {
                    "debug"
                } else {
                    "release"
                },
                paths::root().display(),
                startup_ms()
            ));
            // Dirty-exit repair: the marker is written now and deleted on
            // RunEvent::Exit. A leftover whose pid is gone means the last
            // process died without restoring the desktop — icons hidden,
            // taskbar tucked, our wallpaper left as the system wallpaper.
            // A live pid means a second copy is running, so leave it alone.
            if let Some(prev) = config::read_run_marker() {
                if platform::pid_alive(prev.pid) {
                    blog(&format!(
                        "startup: run marker from live pid {} — skipping repair",
                        prev.pid
                    ));
                } else {
                    blog(&format!(
                        "startup: dirty exit from pid {} — repairing",
                        prev.pid
                    ));
                    restore_system_state("dirty exit");
                }
            }
            config::write_run_marker();
            // Own taskbar identity before any window exists: this is what makes
            // the settings window keep its icon and stay grouped under NextDesktop.
            #[cfg(windows)]
            platform::set_app_user_model_id("com.nextdesktop.app");
            // From here on a crash leaves the desktop icon-less with nothing
            // left to run the restore path — this companion is that path.
            spawn_restore_guard();
            // FX + taskbar choices live in the config file (they used to be
            // localStorage-only, which the wallpaper webview and a restart
            // could not both see). Load them before any surface starts.
            let weather_on = {
                let cfg = config::load();
                let state = app.state::<AppState>();
                state.fx.lock().unwrap().config = cfg.fx.clone();
                platform::suspend::configure(cfg.pause_on_fullscreen, cfg.pause_on_battery);
                #[cfg(windows)]
                if !cfg.taskbar_accent.is_empty() && cfg.taskbar_accent != "off" {
                    let _ = platform::taskbar_accent_set(&cfg.taskbar_accent);
                }
                cfg.weather.enabled
            };
            desktop_boxes::init(app.handle());
            widgets::init(app.handle());
            dock::init(app.handle());
            // The start menu's WebView is prewarmed at Ready, right after the
            // wallpaper is up — see `RunEvent::Ready` below.
            platform::start();
            setup_tray(app)?;
            desktop_shell::install_desktop_dblclick_hook();
            desktop_shell::spawn_hotkey_thread();
            // Double-tap Alt opens/closes the launchpad. A low-level keyboard
            // hook, because "press Alt twice" is not a chord RegisterHotKey
            // can express.
            #[cfg(windows)]
            hotkey::spawn_double_alt();
            // The boxes/wallpaper restore waits for RunEvent::Ready (see
            // `restore_boxes_layer`) so it runs after setup, on the main thread.
            // Folder notifications for the boxes: an Explorer drop lands in
            // ~1 s instead of waiting for the layer's next 5 s re-list.
            #[cfg(windows)]
            box_watch::start();
            // Notification-area watcher: the tray is the only place a
            // tray-only IM client (微信) ever signals a new message, and the
            // dock cannot see a window that is not there.
            #[cfg(windows)]
            tray_watch::start();
            // Resolution / monitor changes must re-fit the wallpaper window,
            // the weather overlay and the dock instead of needing a restart.
            #[cfg(windows)]
            platform::start_display_watch(app.handle());
            // Bluetooth link state / GATT battery probe, refreshed on its own
            // background thread; the dock only reads the cached snapshot.
            platform::bt_watch_start();
            // Pick a random image from the wallpaper directory every launch
            // (SPI + disk IO are slow — off the main thread).
            let app2 = app.handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                wallpaper::ensure_default_wallpaper(&app2)
            });
            // Dock: restore if enabled last session (native implementation).
            // Taskbar auto-hide is now opt-in via the settings toggle — no
            // more force-hiding the taskbar on every launch.
            let dock_cfg = dock::load();
            if dock_cfg.enabled {
                let _ = dock_native::native_set_enabled(true);
                blog("dock restored (native)");
                if dock_cfg.settings.autohide_taskbar {
                    let _ = platform::taskbar_autohide_set(true);
                    config::set_autohide_forced(true);
                } else if config::load().taskbar_autohide_forced {
                    // Heal installs from the version that hid the system bar
                    // whenever the dock was on: the checkbox is off, so the bar
                    // must come back and the "we did this" flag has to go too.
                    let _ = platform::taskbar_autohide_set(false);
                    config::set_autohide_forced(false);
                    blog("taskbar: cleared a forced auto-hide from an older build");
                }
            } else {
                blog("dock disabled — skip restore");
                if config::load().taskbar_autohide_forced {
                    let _ = platform::taskbar_autohide_set(false);
                    config::set_autohide_forced(false);
                    blog("taskbar: cleared a forced auto-hide from an older build");
                }
            }
            // `weather.enabled` was written by the panel toggle and read by
            // nothing at boot, so every restart left the layer off while the
            // panel still claimed weather was on. Bring it back; the refresher's
            // first round then pushes the real reading into it. It starts even
            // on `clear` — the layer owns the window, and an empty transparent
            // layer is what lets the first reading appear at all.
            if weather_on {
                let app3 = app.handle().clone();
                tauri::async_runtime::spawn_blocking(move || {
                    let state = app3.state::<AppState>();
                    match platform::weather_layer_start(&app3, &state, "1080p") {
                        Ok(msg) => blog(&format!("weather layer restored at boot — {msg}")),
                        Err(e) => blog(&format!("weather layer failed to start at boot — {e}")),
                    }
                });
            }
            // Rewrite the logon task with this binary's current path, so a
            // rebuild that moves/changes the exe does not leave autostart
            // pointing at something that no longer exists.
            migrate_legacy_autostart();
            std::thread::Builder::new()
                .name("nextdesktop-autostart".into())
                .spawn(autostart_refresh)
                .ok();
            // Auto wallpaper rotation (background thread — see doc above).
            spawn_auto_switch(app.handle().clone());
            // IP locate before the gadget's first round, which reads the config.
            spawn_startup_geolocate();
            // Dock weather gadget (10-minute round — see doc above).
            spawn_weather_refresher(app.handle().clone());
            // Daily desktop backup (keeps 7).
            desktop_boxes::backup_daily();
            blog(&format!("startup: setup done +{}ms", startup_ms()));
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    let _ = window.hide();
                    api.prevent_close();
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building NextDesktop")
        .run(|app_handle, event| {
            match event {
                RunEvent::Ready => {
                    // NextDesktop owns the desktop while it runs: Explorer's icons go
                    // away and the boxes/widgets sit on the wallpaper. They come
                    // back on exit (`restore_system_state`, also reached by the
                    // crash guard at the next launch). Done first, so no frame
                    // shows the icons and the boxes together.
                    match desktop_shell::set_desktop_icons_hidden(true) {
                        Ok(()) => {
                            desktop_boxes::set_hide_icons_pref(true);
                            blog("startup: desktop icons hidden (restored on exit)");
                        }
                        Err(e) => {
                            blog(&format!("startup: could not hide desktop icons: {e}"));
                            // Explorer's icon layer can register after our
                            // autostart at logon; retry on a worker thread until
                            // the DefView shows up instead of leaving icons out.
                            desktop_shell::spawn_icon_hide_retry();
                        }
                    }
                    restore_boxes_layer(app_handle);
                    restore_widgets_layer(app_handle);
                    // Second: the start menu costs ~390 ms of WebView build
                    // time, and the user cannot see it. It used to run inside
                    // setup, i.e. before the desktop had a wallpaper. Still the
                    // main thread, still created once up front (runtime
                    // creation from a worker thread is what used to deadlock).
                    platform::prewarm_start_menu(app_handle);
                    // The network/tray flyout is a fifth WebView; worth having
                    // warm, but not worth 400 ms of cold boot.
                    platform::schedule_flyout_prewarm(app_handle);
                    blog(&format!(
                        "startup: start-menu webview warm +{}ms",
                        startup_ms()
                    ));
                    // Third: thumbnails. Decode-heavy, invisible, and now that the
                    // settings window is created on demand this is the only place
                    // that could still generate them.
                    spawn_thumb_backfill(app_handle.clone());
                    // Health: every WebView window must be able to name its own
                    // HWND. When it cannot, the window does not exist on the
                    // desktop at all — `build()` lied, the click handlers hit
                    // `w.hwnd()` and abort, and the app looks alive while
                    // 启动台/设置/右键菜单 do nothing. One line, six seconds
                    // in, turns that silent state into a readable fact.
                    #[cfg(windows)]
                    {
                        let health_app = app_handle.clone();
                        std::thread::spawn(move || {
                            let broken_labels = |app: &tauri::AppHandle| -> Vec<String> {
                                app.webview_windows()
                                    .iter()
                                    .filter_map(|(label, w)| {
                                        if w.hwnd().is_err() {
                                            Some(label.clone())
                                        } else {
                                            None
                                        }
                                    })
                                    .collect()
                            };
                            std::thread::sleep(std::time::Duration::from_secs(6));
                            let broken = broken_labels(&health_app);
                            if broken.is_empty() {
                                blog("health: all webview window handles ok");
                                return;
                            }
                            blog(&format!(
                                "health: ALARM no HWND for {broken:?} — waiting 6s for WebView2 to settle"
                            ));
                            // Boot contention with the dying previous instance /
                            // Explorer can leave a built WebView with no native
                            // handle. Give it a second round, then rebuild the
                            // ones that still have no handle.
                            std::thread::sleep(std::time::Duration::from_secs(6));
                            let still: Vec<String> = broken
                                .iter()
                                .filter(|label| {
                                    health_app
                                        .get_webview_window(label)
                                        .and_then(|w| w.hwnd().ok())
                                        .is_none()
                                })
                                .cloned()
                                .collect();
                            if still.is_empty() {
                                blog("health: broken windows recovered on their own");
                                return;
                            }
                            blog(&format!("health: rebuilding broken windows {still:?}"));
                            let app = health_app.clone();
                            let labels = still;
                            let app2 = app.clone();
                            let _ = app.run_on_main_thread(move || {
                                for label in &labels {
                                    if let Some(w) = app2.get_webview_window(label) {
                                        let _ = w.destroy();
                                    }
                                }
                                box_windows::sync(&app2);
                                widget_windows::sync(&app2);
                                platform::prewarm_start_menu(&app2);
                                let mut ok = 0usize;
                                let mut left: Vec<String> = Vec::new();
                                for (label, w) in app2.webview_windows() {
                                    match w.hwnd() {
                                        Ok(_) => ok += 1,
                                        Err(_) => left.push(label),
                                    }
                                }
                                blog(&format!(
                                    "health: after rebuild ok={ok} broken={left:?}"
                                ));
                            });
                        });
                    }
                    // Fourth (delayed): the settings window, hidden. Building a
                    // WebView2 costs ~1.4 s of main-thread freeze, and the tray
                    // menu's "显示 NextDesktop" ran that build *inside the click* —
                    // every first open read as "点了卡半天". Warm it once the
                    // desktop has settled; a click after that just shows it.
                    let app4 = app_handle.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_secs(5));
                        let _ = app4.run_on_main_thread(platform::prewarm_settings);
                    });
                    // Diagnostic read-back: the wallpaper WebView2 console isn't
                    // inspectable in the sandbox, so poll its page title (the
                    // program-wallpaper component mirrors its status there) and
                    // mirror changes into the debug log. Stops after a few minutes.
                    let app_pw = app_handle.clone();
                    std::thread::spawn(move || {
                        let mut last = String::new();
                        for _ in 0..80 {
                            std::thread::sleep(std::time::Duration::from_secs(3));
                            if let Some(w) = app_pw.get_webview_window("wallpaper") {
                                if let Ok(t) = w.title() {
                                    if t != last {
                                        last = t.clone();
                                        blog(&format!("wallpaper title: {}", t));
                                    }
                                }
                            }
                        }
                    });
                }
                RunEvent::ExitRequested { code, .. } => {
                    // The gap between the tray click and the first `exit:` line
                    // is all Tauri's: `app.exit()` only queues a proxy message,
                    // and the loop tears the windows down before handing us
                    // `RunEvent::Exit`. Nothing of ours runs in that window.
                    blog(&format!("exit: request delivered (code={code:?})"));
                }
                RunEvent::Exit => {
                    // 关闭缓慢 gets logged step by step, so the slow one is a
                    // number in the debug log instead of a guess.
                    let began = std::time::Instant::now();
                    let elapsed = || began.elapsed().as_millis();
                    let state = app_handle.state::<AppState>();
                    #[cfg(windows)]
                    {
                        state.rain.lock().unwrap().stop();
                        state.compositor.lock().unwrap().stop();
                        blog(&format!("exit: native layers stopped +{}ms", elapsed()));
                    }
                    platform::detach_desktop(app_handle, &state);
                    blog(&format!("exit: desktop detached +{}ms", elapsed()));
                    // 正在显示程序壁纸时，把 HUD 里最后的模型摆放落盘。
                    let program_path = {
                        let wp = state.wallpaper.lock().unwrap();
                        if wp.current.kind == "program" && !wp.current.path.is_empty() {
                            Some(wp.current.path.clone())
                        } else {
                            None
                        }
                    };
                    if let Some(path) = program_path {
                        let t = state.program.lock().unwrap().transform();
                        config::save_program_transform(&path, t);
                    }
                    restore_system_state("exit");
                    config::clear_run_marker();
                    blog(&format!("exit: clean shutdown +{}ms", elapsed()));
                }
                _ => {}
            }
        });
}

/// Put the desktop back the way it was before NextDesktop touched it: original
/// wallpaper, desktop icons visible, stock taskbar, taskbar un-tucked.
///
/// Every step is idempotent, because this runs twice in the life of the app:
/// on clean exit, and at the next launch when the run marker says the previous
/// process died before it could restore (crash, Task Manager kill, logoff).
pub(crate) fn restore_system_state(reason: &str) {
    let mut cfg = config::load();
    #[cfg(windows)]
    {
        // Restore the wallpaper we captured, or — if we never got a usable
        // original (the registry was already a NextDesktop image on first look) —
        // fall back to the stock Windows wallpaper so the desktop isn't left on
        // a random NextDesktop picture. Blocking, per `set_system_wallpaper_blocking`.
        // Prefer the image the user was actually looking at. Restoring the
        // *captured* original instead leaves the desktop on whatever wallpaper
        // pre-dated the shell — measured 2026-11-17, straight after a clean
        // quit: "我手动关闭了程序，我的桌面和壁纸没恢复", because the captured
        // value was the stock Windows picture and every wallpaper the user had
        // seen for months was in the sequence. The original stays as the
        // fallback for a first run that never applied an image at all.
        // 只有图片类项能交给 SPI 壁纸；程序(glb)/视频/网页路径推给系统会被
        // Windows 当作无法解码的图片，桌面回退成纯黑。非图片项回退到原始壁纸。
        let engine = cfg
            .sequence
            .get(cfg.current_index)
            .filter(|i| matches!(i.kind.as_str(), "image" | "system_image"))
            .map(|i| i.path.clone())
            .filter(|p| !p.is_empty() && std::path::Path::new(p).exists());
        let target = match engine {
            Some(p) => Some((p, "last shown")),
            None if cfg.original_wallpaper.is_empty() => {
                platform::windows_default_wallpaper().map(|p| (p, "Windows default"))
            }
            None => Some((cfg.original_wallpaper.clone(), "captured original")),
        };
        match target {
            Some((p, kind)) => match platform::set_system_wallpaper_blocking(&p) {
                Ok(_) => crate::blog(&format!("restore: wallpaper reset to {p} ({kind})")),
                Err(e) => crate::blog(&format!("restore: wallpaper FAILED ({e})")),
            },
            None => crate::blog("restore: no original and no default wallpaper found — skipped"),
        }
    }
    desktop_shell::restore_desktop_icons();
    let _ = platform::taskbar_accent_set("off");
    let _ = platform::raise_taskbar();
    // Only undo the auto-hide *we* forced — if the user had their own taskbar
    // set to auto-hide, that choice must survive NextDesktop.
    if cfg.taskbar_autohide_forced {
        let _ = platform::taskbar_autohide_set(false);
        cfg.taskbar_autohide_forced = false;
        let _ = config::save(&cfg);
    }
    blog(&format!("restore: desktop state reset ({reason})"));
}

/// Re-enable the interactive boxes layer if it was on last session.
///
/// Runs from `RunEvent::Ready` — after `setup` has finished and on the thread
/// that owns the event loop. That is the real signal this used to fake with a
/// fixed 1500 ms sleep: the boxes UI lives *inside* the wallpaper window, so
/// the box rects can only be reported after `ensure_wallpaper` creates it, and
/// waiting beforehand bought nothing but latency. Creating it here instead of on
/// a worker thread matters too — window creation from a non-main thread only
/// queues the request, so the `get_webview_window("wallpaper")` right after it
/// could still see nothing and leave the desktop without a wallpaper.
fn restore_boxes_layer(app: &AppHandle) {
    let file = desktop_boxes::load_boxes();
    blog(&format!(
        "restore: layer_enabled={} boxes={} +{}ms",
        file.layer_enabled,
        file.boxes.len(),
        startup_ms()
    ));
    if !file.layer_enabled {
        // Layer off → make sure no stale box window survives the restart.
        box_windows::sync(app);
        return;
    }
    let _ = desktop_boxes::ensure_desktop_box();
    if desktop_boxes::hide_icons_pref() {
        let _ = desktop_shell::set_desktop_icons_hidden(true);
    }
    // Rainmeter model: boxes are small windows above the icon layer. The
    // full-screen engine surface is deliberately *not* created here — it sat
    // above `Progman` and therefore hid the desktop icons. Only a video/web
    // wallpaper that the user applies explicitly brings that surface back.
    platform::set_enabled(false);
    box_windows::sync(app);
    blog(&format!(
        "restore: box windows synced +{}ms",
        startup_ms()
    ));
}

/// Re-enable the widgets layer if it was on last session.
///
/// The widgets paint on the same engine wallpaper window as the boxes, so when
/// the boxes layer stayed off this is the only place that creates it. Runs right
/// after `restore_boxes_layer` on `RunEvent::Ready`.
fn restore_widgets_layer(app: &AppHandle) {
    let file = widgets::load_widgets();
    blog(&format!(
        "restore(widgets): layer_enabled={} widgets={} +{}ms",
        file.layer_enabled,
        file.widgets.len(),
        startup_ms()
    ));
    if !file.layer_enabled {
        return;
    }
    if file.widgets.is_empty() {
        let _ = widgets::ensure_starter_widgets();
    }
    // Rainmeter model: each widget is its own small window above the icon layer.
    // No engine wallpaper surface is created for widgets any more — that surface
    // sat above `Progman` and therefore covered the desktop icons.
    platform::set_widgets_enabled(false);
    widget_windows::sync(app);
    // A weather widget used to open on "还没有天气读数" until someone clicked it:
    // the fetch only ever ran from a button or from the wallpaper page. Warm it
    // once here, off the main thread, so the first frame already has a sky.
    if file.widgets.iter().any(|w| w.kind == "weather" && w.visible) {
        let cfg = config::load();
        // `weather.enabled` only governs whether the sky drives the wallpaper
        // effects. The widget is a plain display, so it gets a reading either
        // way — otherwise it sits on "还没有天气读数" until someone clicks it.
        if cfg.weather.lat != 0.0 && cfg.weather.lon != 0.0 {
            let (lat, lon) = (cfg.weather.lat, cfg.weather.lon);
            let app2 = app.clone();
            tauri::async_runtime::spawn(async move {
                // Fetch + remember only: applying it to fx here would switch the
                // sky preset on every launch, even for users who turned that off.
                // Retried because the first minute after logon is exactly when
                // the network is still settling (measured: both providers timed
                // out together, then answered on the next boot).
                let mut last = String::new();
                for attempt in 1..=3 {
                    match weather::fetch_current(lat, lon).await {
                        Ok(snapshot) => {
                            blog(&format!(
                                "weather warmup: {:.0}°C code={} (attempt {attempt})",
                                snapshot.temperature_c, snapshot.weather_code
                            ));
                            remember_weather(&app2, snapshot);
                            return;
                        }
                        Err(e) => {
                            last = e;
                            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                        }
                    }
                }
                blog(&format!("weather warmup failed: {last}"));
            });
        } else {
            blog("weather warmup skipped: no location configured");
        }
    }
}

/// Process-entry instant, stamped on the first line of `run()`. Every startup
/// log line carries `+Nms` from it, because "启动缓慢" is measured from the
/// double-click, not from `setup` — without this the seconds spent before
/// setup even ran (loader, WebView2, config parse) were invisible.
static STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

fn startup_ms() -> u128 {
    STARTED.get().map(|t| t.elapsed().as_millis()).unwrap_or(0)
}

/// True when this process is the only NextDesktop on the desktop.
///
/// A named kernel mutex, not a lock file: the handle dies with the process, so a
/// crash never leaves a stale "another copy is running" marker behind. The
/// retry window covers the common case of a relaunch that starts while the old
/// copy is still tearing its windows down — without it the new process would
/// quit and the desktop would come up empty.
fn single_instance_guard() -> bool {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn CreateMutexW(
                attrs: *mut core::ffi::c_void,
                owner: i32,
                name: *const u16,
            ) -> isize;
            fn GetLastError() -> u32;
            fn CloseHandle(handle: isize) -> i32;
            fn OpenMutexW(access: u32, inherit: i32, name: *const u16) -> isize;
        }
        const ERROR_ALREADY_EXISTS: u32 = 183;
        const SYNCHRONIZE: u32 = 0x0010_0000;
        let name: Vec<u16> = "Local\\com.nextdesktop.app.instance\0"
            .encode_utf16()
            .collect();
        let legacy_names: [Vec<u16>; 2] = [
            "Local\\com.nexdesk.app.instance\0".encode_utf16().collect(),
            "NexDeskSingleInstance\0".encode_utf16().collect(),
        ];
        let legacy_running = || -> bool {
            legacy_names.iter().any(|legacy| {
                let h = unsafe { OpenMutexW(SYNCHRONIZE, 0, legacy.as_ptr()) };
                if h != 0 {
                    unsafe { CloseHandle(h) };
                    true
                } else {
                    false
                }
            })
        };
        // A relaunch that lands while the old copy is still tearing down used to
        // win the mutex mid-teardown and then build a process whose *every*
        // WebView window silently failed: `build()` returned Ok, the manager
        // listed the windows, and `w.hwnd()` answered `the underlying handle is
        // not available` forever after (measured 2026-11-20 09:56 — the whole
        // instance had zero `Tauri Window` HWNDs, so 启动台/设置/右键菜单 all
        // aborted at their hwnd guard and the user just saw nothing happen).
        // Wait for the previous copy to actually be gone, then let WebView2's
        // browser process finish releasing the shared user-data folder.
        let mut waited = 0u32;
        for attempt in 0..20 {
            // A still-running legacy NexDesk instance owns the desktop. Never
            // start a second engine beside it: wait for it to exit, otherwise
            // both versions would fight over the wallpaper, taskbar and hooks.
            if legacy_running() {
                blog("guard: legacy NexDesk instance still running — waiting for it to exit");
                if attempt == 19 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(300));
                waited += 1;
                continue;
            }
            let handle = unsafe { CreateMutexW(std::ptr::null_mut(), 0, name.as_ptr()) };
            if handle == 0 {
                // Never block startup because a kernel object could not be made.
                return true;
            }
            if unsafe { GetLastError() } != ERROR_ALREADY_EXISTS {
                // Held until the process exits; no explicit release needed.
                std::mem::forget(handle);
                // Also take the legacy names so an old build cannot be started
                // beside this one after an upgrade. They vanish with this process.
                for legacy in &legacy_names {
                    let h = unsafe { CreateMutexW(std::ptr::null_mut(), 0, legacy.as_ptr()) };
                    if h != 0 && unsafe { GetLastError() } != ERROR_ALREADY_EXISTS {
                        std::mem::forget(h);
                    } else if h != 0 {
                        unsafe { CloseHandle(h) };
                    }
                }
                if waited > 0 {
                    // The mutex can be released a moment before the old process
                    // has finished dropping its WebView2 environment; a new
                    // WebView2 on the same user-data folder in that gap is the
                    // failure this guard now refuses to race.
                    std::thread::sleep(std::time::Duration::from_millis(2500));
                    blog(&format!(
                        "guard: previous instance released the mutex, settled +2500ms after {waited} retries"
                    ));
                }
                return true;
            }
            unsafe {
                CloseHandle(handle);
            }
            if attempt == 19 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
            waited += 1;
        }
        blog("guard: another instance still holds the desktop after 6s — exiting");
        false
    }
    #[cfg(not(windows))]
    {
        true
    }
}

/// Diagnostics switch for the idle-cost counters. Environment variables do not
/// survive the app's self-elevation (the runas relaunch starts with a fresh
/// block), so a marker file in the work dir is the reliable channel.
pub(crate) fn perf_flag() -> bool {
    std::env::var("NEXDESK_PERF").is_ok()
        || crate::paths::work_dir().join("nextdesktop-perf.on").exists()
}

/// Suppress the console window of a child process.
///
/// Every helper this app runs (pwsh, ffmpeg, shutdown, schtasks) is a console
/// program. `spawn()` gives it a fresh conhost — a blue PowerShell box that
/// appears for a fraction of a second and takes focus with it. `-WindowStyle
/// Hidden` does not fix this: on Windows 11 the default terminal handoff opens
/// the helper in Windows Terminal first, and the style argument only reaches
/// the console host afterwards. `CREATE_NO_WINDOW` is applied at `CreateProcess`
/// time, so no window is ever created.
#[cfg(windows)]
pub fn hide_console(cmd: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
pub fn hide_console(_cmd: &mut std::process::Command) {}

/// Debug log (`work_dir()/nextdesktop-boxes-debug.log`), appended then rotated to a
/// single `.1` generation past ~1 MiB. Appends (O(1)) instead of rewriting
/// the whole file — this used to be called per Win32 message.
fn blog(msg: &str) {
    use std::fmt::Write as _;
    use std::io::Write as _;
    let dir = crate::paths::work_dir();
    let path = dir.join("nextdesktop-boxes-debug.log");
    const MAX_BYTES: u64 = 1024 * 1024;
    if std::fs::metadata(&path)
        .map(|m| m.len() > MAX_BYTES)
        .unwrap_or(false)
    {
        let _ = std::fs::rename(&path, dir.join("nextdesktop-boxes-debug.log.1"));
    }
    let mut line = String::with_capacity(msg.len() + 16);
    let _ = writeln!(
        line,
        "[{}] {}",
        chrono::Local::now().format("%H:%M:%S%.3f"),
        msg
    );
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(&path)
    {
        let _ = f.write_all(line.as_bytes());
    }
}

fn setup_tray(app: &tauri::App) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let show = MenuItem::with_id(app, "show", "显示 NextDesktop", true, None::<&str>)?;
    let icons = MenuItem::with_id(app, "icons", "隐藏/显示桌面图标", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &icons, &quit])?;

    let mut builder = TrayIconBuilder::with_id("nextdesktop-tray")
        .tooltip("NextDesktop")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| {
            // Timestamp the click itself: the gap from this line to the next
            // `settings window:` / `settings prewarm:` line is the menu lag
            // the user feels as "点了很卡".
            blog(&format!("tray: menu item {:?}", event.id));
            match event.id.as_ref() {
                "show" => platform::open_settings_panel(),
                "icons" => {
                    if let Ok(hidden) = desktop_shell::toggle_desktop_icons() {
                        let _ =
                            app.emit("desktop://icons", serde_json::json!({ "hidden": hidden }));
                    }
                }
                "quit" => {
                    // The click itself gets a timestamp: everything between this
                    // line and the process actually disappearing is shutdown cost,
                    // and the gaps inside it are named by the lines below.
                    blog("exit: quit clicked in tray");
                    app.exit(0)
                }
                _ => {}
            }
        })
        .on_tray_icon_event(|_tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                platform::open_settings_panel();
            }
        });

    // Our own mark, at 16 px like every other tile in the overflow. Going
    // through `default_window_icon` left us with the placeholder the tray crate
    // ships — a blue ring that reads as "some Tauri demo app" next to QQ.
    builder = builder.icon(tauri::image::Image::from_bytes(include_bytes!(
        "../icons/32x32.png"
    ))?);
    builder.build(app)?;
    Ok(())
}

fn selftest() {
    use std::fmt::Write as _;
    let log_path = std::env::temp_dir().join("nextdesktop-selftest.log");
    let mut out = String::new();
    // Every support report starts with these three: which build, which data
    // root, which profile. "My config never saved" was always a wrong-root
    // problem, and the exe has no console to ask.
    let _ = writeln!(
        out,
        "==== NextDesktop {} selftest, {} ====",
        env!("CARGO_PKG_VERSION"),
        chrono::Local::now()
    );
    let _ = writeln!(
        out,
        "profile={} data_root={}",
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
        paths::root().display()
    );
    let _ = writeln!(
        out,
        "desktop icons toggle available: {}",
        desktop_shell::icons_hidden()
    );
    // Occluder sampler sanity: how many top-level windows survive filtering?
    let (occs, taskbar_h) = platform::weather_occluders();
    let rects = occs["rects"].as_array().cloned().unwrap_or_default();
    let win_count = rects.iter().filter(|o| o["kind"] == "window").count();
    let _ = writeln!(
        out,
        "weather_occluders: total={} windows={} taskbar_h={}",
        rects.len(),
        win_count,
        taskbar_h
    );
    // Dock tray readings. The volume probe is a hand-written COM vtable walk,
    // so a wrong slot number surfaces here as a missing or implausible value
    // instead of as an invisible glyph bug on the strip.
    #[cfg(windows)]
    {
        let vol = platform::tray_probe::volume();
        let net = platform::tray_probe::net_kind();
        let _ = writeln!(
            out,
            "tray probe: volume={} network={:?} ({})",
            match vol {
                Some((pct, muted)) => format!("{pct}%{}", if muted { " muted" } else { "" }),
                None => "unavailable".to_string(),
            },
            net,
            net.label()
        );
    }
    let _ = writeln!(out, "--- occluder walk debug ---");    let _ = writeln!(out, "{}", platform::weather_occluders_debug());
    for o in rects.iter().take(4) {
        let _ = writeln!(
            out,
            "  occ kind={} x={} y={} w={} h={} topEdges={}",
            o["kind"],
            o["x"],
            o["y"],
            o["w"],
            o["h"],
            o["topEdges"].as_array().map(|a| a.len()).unwrap_or(0)
        );
    }
    let _ = writeln!(
        out,
        "hot corner + hotkey + dblclick: installed by setup, which this probe skips — \
         see the run log for the install result"
    );
    let _ = writeln!(
        out,
        "boxes: exe={} png={} pdf={} docx={}",
        desktop_boxes::category_of("a.exe"),
        desktop_boxes::category_of("a.png"),
        desktop_boxes::category_of("a.pdf"),
        desktop_boxes::category_of("a.docx"),
    );
    let tmp = std::env::temp_dir().join(format!(
        "nextdesktop-selftest-{}",
        chrono::Utc::now().timestamp_millis()
    ));
    let _ = std::fs::create_dir_all(&tmp);
    let _ = std::fs::write(tmp.join("x.png"), b"1");
    let _ = std::fs::write(tmp.join("y.zip"), b"1");
    let preview = desktop_boxes::organize_preview(tmp.to_string_lossy().as_ref());
    let _ = writeln!(
        out,
        "organize preview ok={} categories={}",
        preview["ok"],
        preview["categories"]
            .as_array()
            .map(|a| a.len())
            .unwrap_or(0)
    );
    let organized = desktop_boxes::organize_desktop(
        tmp.to_string_lossy().as_ref(),
        tmp.join("sorted").to_string_lossy().as_ref(),
        "apply",
    );
    let _ = writeln!(
        out,
        "organize apply ok={} moved={}",
        organized["ok"], organized["moved"]
    );
    let _ = std::fs::remove_dir_all(&tmp);
    let _ = writeln!(
        out,
        "boxes hit layer: enabled flag toggles only (GUI verified separately)"
    );
    // --- persistence truth source (read-only: nothing here writes config) ---
    let cfg = config::load();
    let _ = writeln!(
        out,
        "config: taskbar_accent={} fx(preset={},schedule={}–{})",
        cfg.taskbar_accent,
        cfg.fx.preset,
        cfg.fx.schedule_start.as_deref().unwrap_or("-"),
        cfg.fx.schedule_end.as_deref().unwrap_or("-"),
    );
    // Weather is a chain of gates — located? enabled? allowed to drive the FX?
    // inside the schedule window? — and every one of them has silently swallowed
    // the whole feature at some point. Print each so "天气没反应" is answerable
    // from this log instead of by launching the engine and clicking around.
    let _ = writeln!(
        out,
        "weather chain: enabled={} mode={} located={} @{:.3},{:.3} | fx: preset={} intensity={:.2} follow_weather={} blocked_by_schedule_now={}",
        cfg.weather.enabled,
        cfg.weather.mode,
        cfg.weather.city,
        cfg.weather.lat,
        cfg.weather.lon,
        cfg.fx.preset,
        cfg.fx.intensity,
        cfg.fx.follow_weather,
        cfg.fx.schedule_blocks(fx::minutes_of_day()),
    );
    let roundtrip = serde_json::to_string(&cfg)
        .ok()
        .and_then(|s| serde_json::from_str::<config::AppConfig>(&s).ok());
    let _ = writeln!(
        out,
        "config serde roundtrip: {}",
        if roundtrip.is_some() { "ok" } else { "FAILED" }
    );
    // A config written before these fields existed must still load.
    let legacy = serde_json::from_str::<config::AppConfig>(r#"{"imageDir":"C:\\x"}"#);
    let _ = writeln!(
        out,
        "legacy config without new fields: {}",
        match legacy {
            Ok(c) => format!("ok (schedule={:?})", c.fx.schedule_start),
            Err(e) => format!("FAILED {e}"),
        }
    );
    // Run marker (dirty-exit detection). Read-only: writing it here would
    // leave a stale marker and make the next launch "repair" the desktop of a
    // running instance.
    let marker = config::read_run_marker();
    let _ = writeln!(
        out,
        "run marker: {}",
        match &marker {
            None => "none (last exit was clean, or never written)".into(),
            Some(m) => format!(
                "pid={} alive={} started_ms={}",
                m.pid,
                platform::pid_alive(m.pid),
                m.started_ms
            ),
        }
    );
    let _ = writeln!(
        out,
        "autohide forced by us: {} (exit will {})",
        cfg.taskbar_autohide_forced,
        if cfg.taskbar_autohide_forced {
            "undo it"
        } else {
            "leave the taskbar alone"
        }
    );
    // The repair decision hinges on this probe: our own pid must read alive,
    // a pid nobody owns must read dead. Getting it wrong would either leave
    // the desktop hijacked after a crash or strip a running second instance.
    let _ = writeln!(
        out,
        "pid_alive: self={} bogus(0x7FFFFFFF)={} (expect true,false)",
        platform::pid_alive(std::process::id()),
        platform::pid_alive(0x7FFF_FFFF)
    );
    // Suspension is decided off the mirrored flags, not off the disk config,
    // so the two must agree here or the toggles are not being applied.
    let _ = writeln!(
        out,
        "auto-suspend: configured(fs={},battery={}) now suspended={} reason={}",
        cfg.pause_on_fullscreen,
        cfg.pause_on_battery,
        platform::suspend::is_suspended(),
        platform::suspend::reason_name(platform::suspend::reason())
    );
    // Partial saves (weather preset only) must not clear the schedule.
    let mut stored = fx::FxConfigDto::default();
    stored.schedule_start = Some("21:30".into());
    stored.schedule_end = Some("06:00".into());
    let mut partial = fx::FxConfigDto::default();
    partial.preset = "aurora".into();
    partial.keep_schedule_from(&stored);
    let _ = writeln!(
        out,
        "keep_schedule_from: {:?}–{:?} (expect 21:30–06:00)",
        partial.schedule_start, partial.schedule_end
    );
    let mut cleared = fx::FxConfigDto::default();
    cleared.schedule_start = Some(String::new());
    cleared.schedule_end = Some(String::new());
    cleared.keep_schedule_from(&stored);
    let _ = writeln!(
        out,
        "explicit clear survives merge: {:?}",
        cleared.schedule_start.as_deref().unwrap_or("-")
    );
    // --- display topology + derived geometry (read-only) ---
    // Multi-monitor and per-DPI placement are otherwise only observable by
    // launching the engine, which mutates the live desktop. Printing what every
    // layer would compute lets any machine be checked with one command:
    // `NextDesktop.exe --selftest`, then read %TEMP%\nextdesktop-selftest.log.
    #[cfg(windows)]
    {
        let mons = platform::monitors::all();
        let (vx, vy, vw, vh) = platform::monitors::virtual_bounds();
        let (ux, uy, uw, uh) = platform::monitors::work_union();
        let _ = writeln!(
            out,
            "displays: {} virtual=({},{},{},{}) work_union=({},{},{},{})",
            mons.len(),
            vx,
            vy,
            vw,
            vh,
            ux,
            uy,
            uw,
            uh
        );
        let dock_cfg = dock::load();
        let anchor = platform::monitors::at(dock_cfg.settings.monitor).index;
        for m in &mons {
            let (dx, dy, dw, dh) =
                dock_native::dock_preview(m, &dock_cfg.settings, dock_cfg.items.len(), 0);
            // The wallpaper window spans the whole virtual desktop, so each
            // display must fall inside it — otherwise that screen shows the
            // system wallpaper next to ours.
            let covered = dx >= vx && dy >= vy && dx + dw <= vx + vw && dy + dh <= vy + vh;
            let center = platform::monitors::from_point(m.x + m.width / 2, m.y + m.height / 2);
            let roundtrip = center.as_ref().map(|h| h.index == m.index).unwrap_or(false);
            let _ = writeln!(
                out,
                "  #{}{} {} {}x{}@{}dpi(scale={:.2}) work={}x{}+{}+{} dock=({},{},{}x{}) {}",
                m.index,
                if m.is_primary { "*" } else { "" },
                m.name,
                m.width,
                m.height,
                m.dpi,
                m.scale(),
                m.work_width,
                m.work_height,
                m.work_x,
                m.work_y,
                dx,
                dy,
                dw,
                dh,
                if !covered {
                    "OFF-VIRTUAL-DESKTOP"
                } else if !roundtrip {
                    "HIT-TEST-MISMATCH"
                } else {
                    "ok"
                }
            );
        }
        let _ = writeln!(
            out,
            "dock anchor: settings.monitor={} resolves to #{} ({}); align={} y_offset={} custom_x={}",
            dock_cfg.settings.monitor,
            anchor,
            platform::monitors::at(dock_cfg.settings.monitor).name,
            dock_cfg.settings.align,
            dock_cfg.settings.y_offset,
            dock_cfg.settings.custom_x
        );
        // The dock's right-hand system area is drawn natively, so the only way
        // to check it without launching the engine is to print the same inputs
        // the paint path reads. `now_playing` is the riskiest of them: the track
        // name comes from a window title, so "none" here means the machine has
        // no known player open — not that the widget is broken.
        let st = &dock_cfg.settings;
        let _ = writeln!(
            out,
            "dock system area: clock={} seconds={} date={} weather={} media={}",
            st.show_clock, st.clock_seconds, st.clock_date, st.show_weather, st.show_media
        );
        // The clock column is measured from the real font, not a constant, so
        // print it: a font-metric change would silently re-open the gap
        // between the tray and the time.
        let probe_scale = crate::platform::monitors::at(st.monitor).scale();
        let (col, text, gap) = dock_native::sys_metrics(
            probe_scale,
            st.clock_seconds,
            st.clock_date,
            dock_native::sys_has_battery(),
        );
        let _ = writeln!(
            out,
            "clock column: {}px reserved, widest line {}px, tray->text gap {}px",
            col, text, gap
        );
        let _ = writeln!(
            out,
            "now playing: {}",
            match platform::now_playing() {
                Some((label, app)) => format!("{app} — {label}"),
                None => "none (no window title matched a known player)".into(),
            }
        );
        // The boxes layer no longer polls disk on a timer; it reacts to the
        // kernel notification, so prove the mechanism here rather than
        // requiring a GUI session.
        let watch_dir = std::env::temp_dir().join(format!("nextdesktop-watch-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&watch_dir);
        let _ = writeln!(out, "folder watch probe: {}", box_watch::probe(&watch_dir));
        let _ = std::fs::remove_dir_all(&watch_dir);
        // Read-only: which type the shell will actually find for HideIcons.
        let _ = writeln!(
            out,
            "hide-icons registry: {}",
            desktop_shell::hideicons_probe()
        );
        let _ = writeln!(out, "topology summary: {}", platform::monitors::summary());
    }
    let _ = writeln!(out, "==== end ====");
    let _ = std::fs::write(&log_path, &out);
    print!("{out}");
}
