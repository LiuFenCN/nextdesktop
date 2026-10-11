mod config;
mod desktop_boxes;
#[cfg(windows)]
mod box_watch;
mod paths;
mod desktop_shell;
mod desktop_zones;
mod dock;
mod dock_native;
mod fx;
mod platform;
mod shell_ops;
mod wallpaper;
mod weather;
mod weather_geo;
mod win32;

use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State};

#[derive(Default)]
pub struct AppState {
    pub spike: Mutex<platform::SpikeState>,
    pub wallpaper: Mutex<wallpaper::WallpaperState>,
    pub video: Mutex<wallpaper::VideoCtrl>,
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

fn emit_boxes(app: &AppHandle) {
    let enabled = desktop_boxes::load_boxes().layer_enabled;
    let _ = app.emit(
        "boxes://changed",
        serde_json::json!({ "ok": true, "layerEnabled": enabled }),
    );
    let _ = app.emit(
        "boxes://state",
        serde_json::json!({ "layerEnabled": enabled }),
    );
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
async fn weather_layer_stop(
    app: AppHandle,
    _state: State<'_, AppState>,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        platform::weather_layer_stop(&app, &state)
    })
    .await
    .map_err(|e| format!("天气层关闭失败: {e}"))?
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
    // Only create engine WebView for video/web; images use system wallpaper.
    let kind = request.kind.clone();
    if kind == "video" || kind == "web" {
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
fn wallpaper_current(state: State<'_, AppState>) -> serde_json::Value {
    let wp = state.wallpaper.lock().unwrap();
    serde_json::to_value(wp.current.clone()).unwrap_or_else(|_| {
        serde_json::json!({ "kind": "gradient", "path": "" })
    })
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
    let Ok(mut guard) = state.weather.lock() else { return };
    *guard = Some(snapshot);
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

#[tauri::command]
fn config_set(
    app: AppHandle,
    state: State<'_, AppState>,
    image_dir: String,
    video_dir: String,
) -> Result<serde_json::Value, String> {
    let mut cfg = config::load();
    cfg.image_dir = image_dir.trim().to_string();
    cfg.video_dir = video_dir.trim().to_string();
    config::rebuild_sequence(&mut cfg);
    config::save(&cfg)?;
    let _ = &app;
    let _ = &state;
    Ok(serde_json::to_value(&cfg).unwrap_or_default())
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

#[tauri::command]
fn wallpaper_delete(path: String) -> Result<serde_json::Value, String> {
    let msg = config::delete_to_recycle(&path)?;
    let cfg = config::load();
    Ok(serde_json::json!({ "msg": msg, "config": cfg }))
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
fn dock_add(paths: Vec<String>) -> Result<serde_json::Value, String> {
    let v = dock::add_items(&paths)?;
    dock_native::native_request_config_reload();
    Ok(v)
}

#[tauri::command]
fn start_menu_apps() -> serde_json::Value {
    serde_json::to_value(dock::start_menu_apps()).unwrap_or_else(|_| serde_json::json!([]))
}

#[tauri::command]
fn dock_remove(index: usize) -> Result<serde_json::Value, String> {
    let v = dock::remove_item(index)?;
    dock_native::native_request_config_reload();
    Ok(v)
}

#[tauri::command]
fn dock_set_enabled(enabled: bool) -> Result<String, String> {
    dock::set_enabled(enabled)?;
    let msg = dock_native::native_set_enabled(enabled)?;
    // One rule for both dock commands: the dock hides the system bar while it
    // runs, and an explicit `autohideTaskbar` keeps it hidden after it stops.
    let want = dock::load().settings.autohide_taskbar || enabled;
    let autohide = platform::taskbar_autohide_set(want);
    config::set_autohide_forced(want);
    Ok(match autohide {
        Ok(()) => format!("{msg}(系统任务栏已{})", if want { "自动隐藏" } else { "恢复" }),
        Err(e) => format!("{msg}(系统任务栏自动隐藏失败:{e})"),
    })
}



#[tauri::command]
fn page_log(msg: String) {
    crate::blog(&format!("[start-page] {}", msg));
}

#[tauri::command]
fn icon_for_lnk(path: String) -> String {
    dock::icon_for_lnk(&path)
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
    };
    dock::set_settings(settings.clone())?;
    // `dock_set_enabled(true)` already tucked the system bar away, so an
    // appearance tweak must not push it back: while the dock runs, NexDesk owns
    // that state. The checkbox itself still records only what the user chose.
    let autohide = settings.autohide_taskbar || dock_on;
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
            let _ = std::process::Command::new("shutdown").args(["/s", "/t", "0"]).spawn();
        }
        "reboot" => {
            let _ = std::process::Command::new("shutdown").args(["/r", "/t", "0"]).spawn();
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
fn hide_panel_window(app: AppHandle) -> Result<String, String> {
    if let Some(w) = app.get_webview_window("panel") {
        let _ = w.hide();
    }
    Ok("panel hidden".into())
}

#[tauri::command]
fn boxes_get() -> serde_json::Value {
    desktop_boxes::boxes_json()
}

#[tauri::command]
fn boxes_save(app: AppHandle, boxes: serde_json::Value) -> Result<String, String> {
    let file: desktop_boxes::BoxesFile =
        serde_json::from_value(boxes).map_err(|e| e.to_string())?;
    blog(&format!(
        "boxes_save cmd: boxes={} layer={}",
        file.boxes.len(),
        file.layer_enabled
    ));
    desktop_boxes::save_boxes(&file)?;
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
        let _ = desktop_shell::set_desktop_icons_hidden(false);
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
    let _ = desktop_shell::set_desktop_icons_hidden(false);
    // Gradient-only wallpaper has no value once boxes are gone — drop the
    // engine window so desktop icons are visible again.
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
    emit_boxes(&app);
    Ok("盒子层已关闭：桌面图标已恢复显示".into())
}

#[tauri::command]
fn shell_open(path: String) -> Result<String, String> {
    shell_ops::shell_execute("open", &path, None)?;
    Ok(path)
}

#[tauri::command]
fn shell_reveal(path: String) -> Result<String, String> {
    shell_ops::reveal_in_explorer(&path)?;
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
fn file_rename(path: String, new_name: String) -> Result<serde_json::Value, String> {
    let target = shell_ops::rename(&path, &new_name)?;
    Ok(serde_json::json!({ "ok": true, "path": target }))
}

#[tauri::command]
async fn files_move(paths: Vec<String>, dest_dir: String) -> Result<serde_json::Value, String> {
    let dest = dest_dir.clone();
    let moved = tauri::async_runtime::spawn_blocking(move || shell_ops::move_paths(&paths, &dest_dir))
        .await
        .map_err(|e| e.to_string())??;
    Ok(serde_json::json!({ "ok": true, "moved": moved, "dest": dest }))
}

#[tauri::command]
fn folder_create(parent: String, name: String) -> Result<serde_json::Value, String> {
    let path = shell_ops::create_dir(&parent, &name)?;
    Ok(serde_json::json!({ "ok": true, "path": path }))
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
fn zones_get() -> serde_json::Value {
    desktop_zones::zones_json()
}

#[tauri::command]
fn zones_save(zones: Vec<desktop_zones::ZoneDto>) -> Result<serde_json::Value, String> {
    desktop_zones::save_zones(zones)
}

#[tauri::command]
fn zones_capture_snapshot(current_wallpaper: String) -> Result<serde_json::Value, String> {
    desktop_zones::capture_snapshot(&current_wallpaper)
}

/// Apply a pre-composited wallpaper PNG (zones already baked by the frontend).
#[tauri::command]
async fn wallpaper_apply_baked(
    app: AppHandle,
    state: State<'_, AppState>,
    bytes: Vec<u8>,
) -> Result<serde_json::Value, String> {
    if bytes.is_empty() {
        return Err("合成壁纸为空".into());
    }
    // Capture snapshot BEFORE first bake so restore can undo.
    let current = {
        let wp = state.wallpaper.lock().unwrap();
        wp.current.path.clone()
    };
    if !current.is_empty() {
        let _ = desktop_zones::capture_snapshot(&current);
    }
    let path = desktop_zones::temp_bake_path();
    std::fs::write(&path, &bytes).map_err(|e| e.to_string())?;
    let path_str = path.to_string_lossy().to_string();
    let app2 = app.clone();
    let applied = tauri::async_runtime::spawn_blocking(move || {
        let state = app2.state::<AppState>();
        // With the boxes layer on, the baked image must render in the engine
        // window (the boxes' surface) instead of the OS wallpaper.
        if platform::is_enabled() {
            return wallpaper::apply(
                &app2,
                &state,
                ApplyWallpaperRequest {
                    kind: "image".into(),
                    path: path_str.clone(),
                },
            )
            .map(|v| v.to_string());
        }
        platform::apply_image_as_system_wallpaper(&app2, &state, &path_str)
    })
    .await
    .map_err(|e| format!("应用合成壁纸失败: {e}"))??;
    let _ = desktop_zones::set_applied(true);
    // This bake is the newest file, so it survives; only older ones go.
    let cleaned = desktop_zones::gc_temp_bakes(3);
    if !cleaned.is_empty() {
        blog(&format!(
            "zones: removed {} superseded bake(s) from temp dir",
            cleaned.len()
        ));
    }
    let payload = serde_json::json!({
        "ok": true,
        "path": path.to_string_lossy(),
        "note": applied,
    });
    crate::emit_wallpaper(&app, &payload);
    Ok(payload)
}

/// Restore wallpaper to the pre-zone snapshot (DeskMakeover one-click undo).
#[tauri::command]
async fn zones_restore(
    app: AppHandle,
    _state: State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let snap = desktop_zones::snapshot_wallpaper();
    if let Some(path) = snap.clone() {
        if std::path::Path::new(&path).exists() {
            let app2 = app.clone();
            let p = path.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let state = app2.state::<AppState>();
                if platform::is_enabled() {
                    return wallpaper::apply(
                        &app2,
                        &state,
                        ApplyWallpaperRequest {
                            kind: "image".into(),
                            path: p.clone(),
                        },
                    )
                    .map(|v| v.to_string());
                }
                platform::apply_image_as_system_wallpaper(&app2, &state, &p)
            })
            .await
            .map_err(|e| format!("还原壁纸失败: {e}"))??;
        }
    }
    let _ = desktop_zones::set_applied(false);
    Ok(serde_json::json!({ "ok": true, "restored": snap }))
}

#[tauri::command]
fn folder_list(path: String) -> Result<serde_json::Value, String> {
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
        let is_dir = p.is_dir();
        let (size, modified_ms) = std::fs::metadata(&p)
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
    Ok(serde_json::json!({ "items": items }))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]

/// Auto wallpaper rotation on a background thread. The old front-end
/// setInterval died whenever the main window was hidden to the tray
/// (WebView2 throttles timers on hidden pages) — the setting silently did
/// nothing. Runs the same sequence_next chain off the main thread.
fn spawn_auto_switch(app: tauri::AppHandle) {
    std::thread::Builder::new()
        .name("nexdesk-auto-switch".into())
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
        .name("nexdesk-thumbs".into())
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
            blog(&format!("weather_geo: could not save located position — {e}"));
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

#[tauri::command]
fn autostart_set(enabled: bool) -> Result<bool, String> {
    use crate::win32::{RegCloseKey, RegOpenKeyExW, RegSetValueExW};
    #[link(name = "advapi32")]
    extern "system" {
        fn RegDeleteValueW(h: isize, name: *const u16) -> i32;
    }
    const HKCU: isize = 0x8000_0001u32 as isize;
    const KEY_READ_WRITE: u32 = 0x0002 | 0x0001;
    const REG_SZ: u32 = 1;
    let sub: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Run"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let name: Vec<u16> = "NexDesk".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let mut hk = 0isize;
        if RegOpenKeyExW(HKCU, sub.as_ptr(), 0, KEY_READ_WRITE, &mut hk) != 0 || hk == 0 {
            return Err("打开注册表失败".into());
        }
        if enabled {
            let exe = match std::env::current_exe() {
                Ok(p) => p.to_string_lossy().to_string(),
                Err(e) => {
                    RegCloseKey(hk);
                    return Err(e.to_string());
                }
            };
            let val: Vec<u16> = format!("\\\"{exe}\\\"")
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let r = RegSetValueExW(hk, name.as_ptr(), 0, REG_SZ, val.as_ptr() as *const u8, (val.len() * 2) as u32);
            RegCloseKey(hk);
            if r != 0 {
                return Err("写入失败".into());
            }
        } else {
            let _ = RegDeleteValueW(hk, name.as_ptr());
            RegCloseKey(hk);
        }
    }
    Ok(enabled)
}

#[tauri::command]
fn autostart_get() -> bool {
    use crate::win32::{RegCloseKey, RegOpenKeyExW, RegQueryValueExW};
    const HKCU: isize = 0x8000_0001u32 as isize;
    const KEY_READ: u32 = 0x0001;
    let sub: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Run"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let name: Vec<u16> = "NexDesk".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let mut hk = 0isize;
        if RegOpenKeyExW(HKCU, sub.as_ptr(), 0, KEY_READ, &mut hk) != 0 || hk == 0 {
            return false;
        }
        let mut buf = [0u8; 512];
        let mut cb = buf.len() as u32;
        let present = RegQueryValueExW(hk, name.as_ptr(), std::ptr::null_mut(), std::ptr::null_mut(), buf.as_mut_ptr(), &mut cb) == 0;
        RegCloseKey(hk);
        present
    }
}

#[tauri::command]
fn boxes_theme_set(
    opacity: Option<f64>,
    blur: Option<f64>,
    show_title: Option<bool>,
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
fn box_split_tab(id: String, folder: String) -> Result<(), String> {
    desktop_boxes::box_split_tab(&id, &folder)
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
    let _ = STARTED.set(std::time::Instant::now());
    // Resolve the app data root ONCE, before any module reads its config.
    // On a fresh machine this is %APPDATA%\com.nexdesk.app, not the
    // developer's checkout path — every previous version hardcoded
    // <repo>, so config never persisted anywhere else.
    crate::paths::init(None);
    // WebView2 GPU toggle must be set before any WebView is created.
    if !config::load().hw_accel {
        std::env::set_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", "--disable-gpu");
        blog("hw accel: disabled via WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS");
    }
    // Single instance: a second launch just raises the existing window.
    unsafe {
        extern "system" {
            fn CreateMutexW(
                attrs: *mut std::ffi::c_void,
                initial: i32,
                name: *const u16,
            ) -> isize;
            fn GetLastError() -> u32;
            fn FindWindowW(cls: *const u16, title: *const u16) -> isize;
            fn SetForegroundWindow(hwnd: isize) -> i32;
            fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
        }
        use std::os::windows::ffi::OsStrExt as _;
        let name: Vec<u16> = std::ffi::OsStr::new("NexDeskSingleInstance")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        CreateMutexW(std::ptr::null_mut(), 0, name.as_ptr());
        if GetLastError() == 183 {
            // ERROR_ALREADY_EXISTS — raise the running instance and leave.
            let title: Vec<u16> = std::ffi::OsStr::new("NexDesk")
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
            if hwnd != 0 {
                ShowWindow(hwnd, 9); // SW_RESTORE
                SetForegroundWindow(hwnd);
            }
            // The settings window is built on demand now, so on a desktop where
            // nobody has opened it yet there is no window to raise at all. Ask
            // the running instance to open it instead of the double-click
            // looking like nothing happened.
            #[cfg(windows)]
            if hwnd == 0 && !signal_open_settings() {
                blog("second launch: no settings window to raise and no listener to wake");
            }
            return;
        }
    }
    if std::env::args().any(|a| a == "--selftest") {
        selftest();
        return;
    }
    #[cfg(windows)]
    start_open_settings_listener();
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
            weather_occluders,
            wallpaper_apply,
            wallpaper_current,
            wallpaper_video_get,
            wallpaper_video_set,
            fx_get_config,
            fx_set_config,
            fx_set_schedule,
            weather_fetch,
            weather_ensure,
            weather_last,
            config_get,
            config_set,
            library_scan,
            backup_create,
            backup_list,
            backup_apply,
            backup_delete,
            autostart_set,
            autostart_get,
            boxes_theme_set,
            boxes_theme_get,
            box_merge_as_tab,
            box_split_tab,
            organize_rules_get,
            organize_rules_set,
            organize_execute,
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
            hide_panel_window,
            boxes_get,
            boxes_save,
            organize_preview,
            organize_desktop,
            zones_get,
            zones_save,
            zones_capture_snapshot,
            zones_restore,
            wallpaper_apply_baked,
            show_boxes_window,
            hide_boxes_window,
            boxes_report_rects,
            boxes_set_interactive_override,
            shell_open,
            shell_reveal,
            files_delete,
            file_rename,
            files_move,
            folder_create,
            desktop_dir,
            public_desktop_dir,
            folder_list
        ])
        .setup(|app| {
            platform::store_app_handle(app.handle());
            // Panic hook: any crash in the native dock/rendering paths gets
            // logged so flash-exits are diagnosable.
            std::panic::set_hook(Box::new(|info| {
                crate::blog(&format!("PANIC: {}", info));
            }));
            platform::cleanup_temp_wallpapers();
            blog(&format!(
                "startup: NexDesk {} ({}) root={} setup entered +{}ms",
                env!("CARGO_PKG_VERSION"),
                if cfg!(debug_assertions) { "debug" } else { "release" },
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
                    blog(&format!("startup: dirty exit from pid {} — repairing", prev.pid));
                    restore_system_state("dirty exit");
                }
            }
            config::write_run_marker();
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
            dock::init(app.handle());
            // The start menu's WebView is prewarmed at Ready, right after the
            // wallpaper is up — see `RunEvent::Ready` below.
            platform::start();
            setup_tray(app)?;
            desktop_shell::install_desktop_dblclick_hook();
            desktop_shell::spawn_hotkey_thread();
            // The boxes/wallpaper restore waits for RunEvent::Ready (see
            // `restore_boxes_layer`) so it runs after setup, on the main thread.
            // Folder notifications for the boxes: an Explorer drop lands in
            // ~1 s instead of waiting for the layer's next 5 s re-list.
            #[cfg(windows)]
            box_watch::start();
            // Resolution / monitor changes must re-fit the wallpaper window,
            // the weather overlay and the dock instead of needing a restart.
            #[cfg(windows)]
            platform::start_display_watch(app.handle());
            // Pick a random image from the wallpaper directory every launch
            // (SPI + disk IO are slow — off the main thread).
            let app2 = app.handle().clone();
            tauri::async_runtime::spawn_blocking(move || wallpaper::ensure_default_wallpaper(&app2));
            // Dock: restore if enabled last session (native implementation).
            // Taskbar auto-hide is now opt-in via the settings toggle — no
            // more force-hiding the taskbar on every launch.
            if dock::load().enabled {
                let _ = dock_native::native_set_enabled(true);
                blog("dock restored (native)");
                if dock::load().settings.autohide_taskbar {
                    let _ = platform::taskbar_autohide_set(true);
                    config::set_autohide_forced(true);
                }
            } else {
                blog("dock disabled — skip restore");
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
        .expect("error while building NexDesk")
        .run(|app_handle, event| {
            match event {
                RunEvent::Ready => {
                    restore_boxes_layer(app_handle);
                    // Second: the start menu costs ~390 ms of WebView build
                    // time, and the user cannot see it. It used to run inside
                    // setup, i.e. before the desktop had a wallpaper. Still the
                    // main thread, still created once up front (runtime
                    // creation from a worker thread is what used to deadlock).
                    platform::prewarm_start_menu(app_handle);
                    blog(&format!(
                        "startup: start-menu webview warm +{}ms",
                        startup_ms()
                    ));
                    // Third: thumbnails. Decode-heavy, invisible, and now that the
                    // settings window is created on demand this is the only place
                    // that could still generate them.
                    spawn_thumb_backfill(app_handle.clone());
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
                        blog(&format!(
                            "exit: native layers stopped +{}ms",
                            elapsed()
                        ));
                    }
                    platform::detach_desktop(app_handle, &state);
                    blog(&format!("exit: desktop detached +{}ms", elapsed()));
                    restore_system_state("exit");
                    config::clear_run_marker();
                    blog(&format!("exit: clean shutdown +{}ms", elapsed()));
                }
                _ => {}
            }
        });
}

/// Put the desktop back the way it was before NexDesk touched it: original
/// wallpaper, desktop icons visible, stock taskbar, taskbar un-tucked.
///
/// Every step is idempotent, because this runs twice in the life of the app:
/// on clean exit, and at the next launch when the run marker says the previous
/// process died before it could restore (crash, Task Manager kill, logoff).
fn restore_system_state(reason: &str) {
    let mut cfg = config::load();
    #[cfg(windows)]
    {
        // Restore the wallpaper we captured, or — if we never got a usable
        // original (the registry was already a NexDesk image on first look) —
        // fall back to the stock Windows wallpaper so the desktop isn't left on
        // a random NexDesk picture. Blocking, per `set_system_wallpaper_blocking`.
        let target = if cfg.original_wallpaper.is_empty() {
            platform::windows_default_wallpaper().map(|p| (p, "Windows default"))
        } else {
            Some((cfg.original_wallpaper.clone(), "captured original"))
        };
        match target {
            Some((p, kind)) => {
                match platform::set_system_wallpaper_blocking(&p) {
                    Ok(_) => crate::blog(&format!("restore: wallpaper reset to {p} ({kind})")),
                    Err(e) => crate::blog(&format!("restore: wallpaper FAILED ({e})")),
                }
            }
            None => crate::blog("restore: no original and no default wallpaper found — skipped"),
        }
    }
    let _ = desktop_shell::set_desktop_icons_hidden(false);
    let _ = platform::taskbar_accent_set("off");
    let _ = platform::raise_taskbar();
    // Only undo the auto-hide *we* forced — if the user had their own taskbar
    // set to auto-hide, that choice must survive NexDesk.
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
        return;
    }
    let _ = desktop_boxes::ensure_desktop_box();
    if desktop_boxes::hide_icons_pref() {
        let _ = desktop_shell::set_desktop_icons_hidden(true);
    }
    platform::set_enabled(true);
    if let Err(e) = platform::ensure_wallpaper(app) {
        blog(&format!("restore: ensure_wallpaper failed: {e}"));
        return;
    }
    blog(&format!("restore: wallpaper window created +{}ms", startup_ms()));
    let state = app.state::<AppState>();
    match platform::show_engine_wallpaper(app, &state) {
        Ok(()) => blog(&format!("restore: engine wallpaper shown +{}ms", startup_ms())),
        Err(e) => blog(&format!("restore: show_engine_wallpaper failed: {e}")),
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

/// Second half of the on-demand settings window: with no window built at
/// launch, a second double-click may find no window to raise at all, so it
/// signals this named event and the running instance opens the settings UI.
/// Auto-reset — one launch wakes exactly one window.
///
/// The handle types here deliberately match `box_watch`'s kernel32 declarations:
/// the same symbol may only be declared one way per crate.
#[cfg(windows)]
fn signal_open_settings() -> bool {
    use std::ffi::c_void;
    extern "system" {
        fn OpenEventW(access: u32, inherit: i32, name: *const u16) -> *mut c_void;
        fn SetEvent(handle: *mut c_void) -> i32;
        fn CloseHandle(h: isize) -> i32;
    }
    use std::os::windows::ffi::OsStrExt as _;
    let name: Vec<u16> = std::ffi::OsStr::new("NexDeskOpenSettings")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        // EVENT_MODIFY_STATE
        let h = OpenEventW(0x0002, 0, name.as_ptr());
        if h.is_null() {
            return false;
        }
        let ok = SetEvent(h) != 0;
        CloseHandle(h as isize);
        ok
    }
}

/// The waiting half of `signal_open_settings`: one thread parked on
/// `WaitForSingleObject(INFINITE)` costs nothing until a second launch asks.
#[cfg(windows)]
fn start_open_settings_listener() {
    use std::ffi::c_void;
    extern "system" {
        fn CreateEventW(
            sa: *mut c_void,
            manual_reset: i32,
            initial: i32,
            name: *const u16,
        ) -> *mut c_void;
        fn WaitForSingleObject(handle: *mut c_void, ms: u32) -> u32;
    }
    use std::os::windows::ffi::OsStrExt as _;
    std::thread::Builder::new()
        .name("nexdesk-open-settings".into())
        .spawn(|| {
            let name: Vec<u16> = std::ffi::OsStr::new("NexDeskOpenSettings")
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let h = unsafe { CreateEventW(std::ptr::null_mut(), 0, 0, name.as_ptr()) };
            if h.is_null() {
                return;
            }
            loop {
                // WAIT_OBJECT_0 = 0; anything else is WAIT_FAILED, and spinning
                // on that would burn a core for the rest of the session.
                if unsafe { WaitForSingleObject(h, u32::MAX) } != 0 {
                    return;
                }
                platform::open_settings_panel();
            }
        })
        .ok();
}

/// Debug log (`%TEMP%/nexdesk-boxes-debug.log`), appended then rotated to a
/// single `.1` generation past ~1 MiB. Appends (O(1)) instead of rewriting
/// the whole file — this used to be called per Win32 message.
fn blog(msg: &str) {
    use std::fmt::Write as _;
    use std::io::Write as _;
    let path = std::env::temp_dir().join("nexdesk-boxes-debug.log");
    const MAX_BYTES: u64 = 1024 * 1024;
    if std::fs::metadata(&path).map(|m| m.len() > MAX_BYTES).unwrap_or(false) {
        let _ = std::fs::rename(&path, std::env::temp_dir().join("nexdesk-boxes-debug.log.1"));
    }
    let mut line = String::with_capacity(msg.len() + 16);
    let _ = writeln!(
        line,
        "[{}] {}",
        chrono::Local::now().format("%H:%M:%S%.3f"),
        msg
    );
    if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(&path) {
        let _ = f.write_all(line.as_bytes());
    }
}

fn setup_tray(app: &tauri::App) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let show = MenuItem::with_id(app, "show", "显示 NexDesk", true, None::<&str>)?;
    let panel = MenuItem::with_id(app, "panel", "文件面板", true, None::<&str>)?;
    let icons = MenuItem::with_id(app, "icons", "隐藏/显示桌面图标", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &panel, &icons, &quit])?;

    let mut builder = TrayIconBuilder::with_id("nexdesk-tray")
        .tooltip("NexDesk")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => platform::open_settings_panel(),
            "panel" => {
                platform::show_panel();
            }
            "icons" => {
                if let Ok(hidden) = desktop_shell::toggle_desktop_icons() {
                    let _ = app.emit("desktop://icons", serde_json::json!({ "hidden": hidden }));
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

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

fn selftest() {
    use std::fmt::Write as _;
    let log_path = std::env::temp_dir().join("nexdesk-selftest.log");
    let mut out = String::new();
    // Every support report starts with these three: which build, which data
    // root, which profile. "My config never saved" was always a wrong-root
    // problem, and the exe has no console to ask.
    let _ = writeln!(
        out,
        "==== NexDesk {} selftest, {} ====",
        env!("CARGO_PKG_VERSION"),
        chrono::Local::now()
    );
    let _ = writeln!(
        out,
        "profile={} data_root={}",
        if cfg!(debug_assertions) { "debug" } else { "release" },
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
    let win_count = rects
        .iter()
        .filter(|o| o["kind"] == "window")
        .count();
    let _ = writeln!(
        out,
        "weather_occluders: total={} windows={} taskbar_h={}",
        rects.len(),
        win_count,
        taskbar_h
    );
    let _ = writeln!(out, "--- occluder walk debug ---");
    let _ = writeln!(out, "{}", platform::weather_occluders_debug());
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
        "nexdesk-selftest-{}",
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
        preview["categories"].as_array().map(|a| a.len()).unwrap_or(0)
    );
    let organized = desktop_boxes::organize_desktop(
        tmp.to_string_lossy().as_ref(),
        tmp.join("sorted").to_string_lossy().as_ref(),
        "apply",
    );
    let _ = writeln!(out, "organize apply ok={} moved={}", organized["ok"], organized["moved"]);
    let _ = std::fs::remove_dir_all(&tmp);
    let _ = writeln!(out, "boxes hit layer: enabled flag toggles only (GUI verified separately)");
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
    partial.preset = "leaves".into();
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
    // `NexDesk.exe --selftest`, then read %TEMP%\nexdesk-selftest.log.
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
            let (dx, dy, dw, dh) = dock_native::dock_preview(
                m,
                &dock_cfg.settings,
                dock_cfg.items.len(),
                0,
            );
            // The wallpaper window spans the whole virtual desktop, so each
            // display must fall inside it — otherwise that screen shows the
            // system wallpaper next to ours.
            let covered = dx >= vx
                && dy >= vy
                && dx + dw <= vx + vw
                && dy + dh <= vy + vh;
            let center = platform::monitors::from_point(m.x + m.width / 2, m.y + m.height / 2);
            let roundtrip = center
                .as_ref()
                .map(|h| h.index == m.index)
                .unwrap_or(false);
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
        let watch_dir = std::env::temp_dir().join(format!("nexdesk-watch-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&watch_dir);
        let _ = writeln!(
            out,
            "folder watch probe: {}",
            box_watch::probe(&watch_dir)
        );
        let _ = std::fs::remove_dir_all(&watch_dir);
        // Read-only: which type the shell will actually find for HideIcons.
        let _ = writeln!(out, "hide-icons registry: {}", desktop_shell::hideicons_probe());
        let _ = writeln!(out, "topology summary: {}", platform::monitors::summary());
    }
    let _ = writeln!(out, "==== end ====");
    let _ = std::fs::write(&log_path, &out);
    print!("{out}");
}
