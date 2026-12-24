//! One native window per desktop widget — Rainmeter's model.
//!
//! The old arrangement drew every widget inside the full-screen engine wallpaper
//! surface. That surface has to sit *above* `Progman` (a top-level window cannot
//! go below the shell), so it covered the desktop icons; parenting it into
//! `SHELLDLL_DefView` was measured to paint black. Neither is what Wallpaper
//! Engine/Rainmeter do: their skins are **small windows of their own**, floating
//! above the icon layer and covering nothing but their own rectangle.
//!
//! So each visible widget gets a frameless, transparent, non-activating window
//! sized to its config rect. Icons elsewhere on the desktop stay visible and
//! clickable; a double click on blank wallpaper toggles Explorer's icons without
//! touching these windows.

use tauri::{AppHandle, Manager};

use crate::widgets::{load_widgets, WidgetDto};

fn label_for(id: &str) -> String {
    format!("widget-{id}")
}

/// Bring every per-widget window in line with `nextdesktop-widgets.json`.
///
/// Idempotent: existing windows are repositioned/resized, missing ones created,
/// and windows whose widget was deleted or hidden are destroyed. Safe to call on
/// startup, after a panel edit and after a drag.
pub fn sync(app: &AppHandle) {
    let file = load_widgets();
    let mut keep: Vec<String> = Vec::new();

    if file.layer_enabled {
        for widget in &file.widgets {
            if widget.id.is_empty() || !widget.visible {
                continue;
            }
            let label = label_for(&widget.id);
            keep.push(label.clone());
            match app.get_webview_window(&label) {
                Some(window) => {
                    let _ = window.set_size(tauri::LogicalSize::new(
                        widget.w.max(80.0),
                        widget.h.max(60.0),
                    ));
                    let _ =
                        window.set_position(tauri::LogicalPosition::new(widget.x, widget.y));
                }
                None => create(app, widget),
            }
        }
    }

    // Tauri has no "list my windows" filter, so walk the registry labels.
    for label in app.webview_windows().keys().cloned().collect::<Vec<_>>() {
        if label.starts_with("widget-") && !keep.contains(&label) {
            if let Some(window) = app.get_webview_window(&label) {
                let _ = window.destroy();
            }
        }
    }

    crate::blog(&format!(
        "widget windows: layer={} wanted={} open={}",
        file.layer_enabled,
        keep.len(),
        app.webview_windows()
            .keys()
            .filter(|l| l.starts_with("widget-"))
            .count()
    ));
}

fn create(app: &AppHandle, widget: &WidgetDto) {
    let label = label_for(&widget.id);
    // The page needs the widget id before it can read the config; a query string
    // survives `WebviewUrl::App` untouched.
    let url = format!("widget.html?id={}", widget.id);
    let built = tauri::webview::WebviewWindowBuilder::new(
        app,
        label.clone(),
        tauri::WebviewUrl::App(url.into()),
    )
    .title(format!("NextDesktop {}", widget.kind))
    .inner_size(widget.w.max(80.0), widget.h.max(60.0))
    .decorations(false)
    // Transparent + zero background: the page paints only the glass panel, the
    // rest of the rectangle must show the wallpaper and the icons underneath.
    .transparent(true)
    .background_color(tauri::window::Color(0, 0, 0, 0))
    .shadow(false)
    .resizable(false)
    .skip_taskbar(true)
    .focused(false)
    .visible(true)
    .build();

    match built {
        Ok(window) => {
            #[cfg(windows)]
            {
                crate::platform::hide_from_taskbar(&window);
                crate::platform::make_webview_transparent(&window);
            }
            // Bottom of the normal band: above the desktop/icons, below every
            // app window — the Rainmeter "on desktop" position.
            let _ = window.set_always_on_bottom(true);
            let (px, py) = clamp_on_screen(app, widget.w, widget.h, widget.x, widget.y);
            let _ = window.set_position(tauri::LogicalPosition::new(px, py));
            #[cfg(windows)]
            {
                // Last, and applied twice: `set_always_on_bottom` re-applies
                // tao's cached window styles and wiped `WS_EX_NOACTIVATE` when
                // this ran before it (measured: ex 0x8000190 -> 0x40110).
                crate::platform::make_desktop_item(&window);
                let again = window.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(700));
                    crate::platform::make_desktop_item(&again);
                });
            }
            crate::blog(&format!("widget window: created {label}"));
        }
        Err(e) => crate::blog(&format!("widget window: create {label} failed: {e}")),
    }
}

/// Persist a drag that happened inside a widget's own window.
///
/// The window reports its physical position; the config is in logical (CSS) px,
/// so the caller passes the already-converted numbers.
pub fn move_widget(app: &AppHandle, id: &str, x: f64, y: f64) -> Result<(), String> {
    let mut file = load_widgets();
    let Some(widget) = file.widgets.iter_mut().find(|w| w.id == id) else {
        return Err(format!("unknown widget {id}"));
    };
    // A drag can end anywhere the cursor can reach — including above the top
    // edge, where the widget keeps running but is invisible and unreachable.
    // Keep a grip of it on screen instead (measured: y = -165 after one drag).
    let (x, y) = clamp_on_screen(app, widget.w, widget.h, x, y);
    widget.x = x;
    widget.y = y;
    crate::widgets::save_widgets(&file)
}

/// Screen size in logical pixels, with a sane fallback.
fn screen_size(app: &AppHandle) -> (f64, f64) {
    app.primary_monitor()
        .ok()
        .flatten()
        .map(|m| {
            let s = m.scale_factor();
            (m.size().width as f64 / s, m.size().height as f64 / s)
        })
        .unwrap_or((1920.0, 1080.0))
}

/// Keep at least a corner of the widget inside the desktop: 160 px across, and
/// the whole top edge below y = 0 so the drag area never vanishes above the
/// screen.
fn clamp_on_screen(app: &AppHandle, w: f64, h: f64, x: f64, y: f64) -> (f64, f64) {
    let (sw, sh) = screen_size(app);
    let grip_x = (w.min(160.0)).max(60.0);
    let grip_y = (h.min(120.0)).max(60.0);
    let x = x.clamp(grip_x - w, sw - grip_x);
    let y = y.clamp(0.0, (sh - grip_y).max(0.0));
    (x, y)
}

/// Persist a resize that happened inside a widget's own window.
///
/// The page drives the window size live and reports the final logical size on
/// pointer-up; the floor here matches the Swiss clock's minimum, so a stray
/// call can never shrink a widget below the point where the type fits.
pub fn resize_widget(_app: &AppHandle, id: &str, w: f64, h: f64) -> Result<(), String> {
    let mut file = load_widgets();
    let Some(widget) = file.widgets.iter_mut().find(|w| w.id == id) else {
        return Err(format!("unknown widget {id}"));
    };
    widget.w = w.clamp(180.0, 4000.0);
    widget.h = h.clamp(110.0, 3000.0);
    crate::widgets::save_widgets(&file)
}
