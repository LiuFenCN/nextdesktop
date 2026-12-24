//! One native window per desktop box — the same Rainmeter-shaped model as
//! `widget_windows`, applied to boxes.
//!
//! A box used to live inside the full-screen engine wallpaper surface, and that
//! surface sits above `Progman`, so every box that was on screen also covered
//! the desktop icons under it. Parenting the surface into `SHELLDLL_DefView`
//! was measured to paint the desktop black. The model that actually works is
//! the one Wallpaper Engine and Rainmeter use: the wallpaper belongs to the
//! shell, and each box is a small frameless transparent window of its own.
//!
//! Consequences worth knowing:
//! - Icons everywhere outside a box stay visible, clickable and droppable.
//! - `boxes_report_rects` / hit-testing is no longer needed for boxes; the
//!   window rectangle *is* the hit rect.
//! - The window is `WS_EX_NOACTIVATE`, so clicking a box never lifts it above
//!   the app the user is working in (Rainmeter's "on desktop").

use tauri::{AppHandle, Manager};

use crate::desktop_boxes::load_boxes;

/// Collapsed boxes shrink to a capsule; keep in sync with `CAPSULE_H` in
/// `packages/app-ui/src/boxes/model.ts`.
const CAPSULE_H: f64 = 36.0;
const MIN_W: f64 = 220.0;
const MIN_H: f64 = 150.0;

fn label_for(id: &str) -> String {
    format!("box-{id}")
}

/// Window size for a box: a collapsed box is a fixed-height capsule, exactly
/// like the BoxView it hosts.
fn size_of(b: &crate::desktop_boxes::DesktopBoxDto) -> (f64, f64) {
    if b.collapsed {
        (b.w.max(MIN_W), CAPSULE_H)
    } else {
        (b.w.max(MIN_W), b.h.max(MIN_H))
    }
}

/// Fold transitions shrink the frame by a few hundred px while the page
/// animates its own height over ~240 ms. Shrinking the window first clips that
/// animation and leaves a square ghost of the vacated pixels, so the *first*
/// sync of a fold only registers the intent; the caller schedules one follow-up
/// sync after the transition, and that call takes the new size.
///
/// Returns true when the caller should skip the resize this round.
fn defer_shrink(label: &str, collapsed: bool, cur_h: f64, want_h: f64) -> bool {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static PENDING: OnceLock<Mutex<HashMap<String, ()>>> = OnceLock::new();
    let map = PENDING.get_or_init(|| Mutex::new(HashMap::new()));
    let Ok(mut g) = map.lock() else {
        return false;
    };
    if !collapsed || cur_h <= want_h + 2.0 {
        g.remove(label);
        return false;
    }
    if g.remove(label).is_some() {
        // Already deferred once for this fold: take the size now.
        return false;
    }
    g.insert(label.to_string(), ());
    true
}

fn schedule_followup_sync(app: &AppHandle) {
    let again = app.clone();
    std::thread::spawn(move || {
        // 260 ms > the page's 240 ms height transition.
        std::thread::sleep(std::time::Duration::from_millis(260));
        sync(&again);
    });
}

/// Bring every per-box window in line with `nextdesktop-boxes.json`.
///
/// Idempotent: existing windows are repositioned/resized, missing ones created,
/// and windows whose box was deleted or hidden are destroyed. Safe on startup,
/// after a panel edit, after a drag and after a native resize.
pub fn sync(app: &AppHandle) {
    let file = load_boxes();
    let mut keep: Vec<String> = Vec::new();

    if file.layer_enabled {
        for b in &file.boxes {
            // A box with no folder is a "quick box" that has not been mapped
            // yet — nothing to list, so no window.
            if b.id.is_empty() || !b.visible || b.folder.is_empty() {
                continue;
            }
            let label = label_for(&b.id);
            keep.push(label.clone());
            let (w, h) = size_of(b);
            match app.get_webview_window(&label) {
                Some(window) => {
                    // Skip a frame-set that matches what the window already has:
                    // an unconditional set_size on every sync sends a redundant
                    // WM_SIZE, and WebView2 relayouts the whole surface for it.
                    let scale = window.scale_factor().unwrap_or(1.0);
                    let mut need_size = true;
                    let mut need_pos = true;
                    let mut cur_h = h;
                    if let Ok(cur) = window.outer_size() {
                        let cw = cur.width as f64 / scale;
                        let ch = cur.height as f64 / scale;
                        cur_h = ch;
                        if (cw - w).abs() <= 1.0 && (ch - h).abs() <= 1.0 {
                            need_size = false;
                        }
                    }
                    if let Ok(curp) = window.outer_position() {
                        let cx = curp.x as f64 / scale;
                        let cy = curp.y as f64 / scale;
                        if (cx - b.x).abs() <= 1.0 && (cy - b.y).abs() <= 1.0 {
                            need_pos = false;
                        }
                    }
                    if need_size {
                        // A fold takes the window down by a few hundred px.
                        // The page animates its own height over ~240ms, so
                        // shrinking the window first clips that animation to a
                        // sliver — the fold reads as a jump, and the vacated
                        // pixels can survive as a square ghost beside the round
                        // corner. Let the page finish, then take the size.
                        if defer_shrink(&label, b.collapsed, cur_h, h) {
                            // Re-sync shortly after the transition ends.
                            schedule_followup_sync(app);
                        } else {
                            let _ = window.set_size(tauri::LogicalSize::new(w, h));
                        }
                    }
                    if need_pos {
                        let _ = window.set_position(tauri::LogicalPosition::new(b.x, b.y));
                    }
                }
                None => create(app, b, w, h),
            }
        }
    }

    for label in app.webview_windows().keys().cloned().collect::<Vec<_>>() {
        if label.starts_with("box-") && !keep.contains(&label) {
            if let Some(window) = app.get_webview_window(&label) {
                let _ = window.destroy();
            }
        }
    }

    crate::blog(&format!(
        "box windows: layer={} wanted={} open={}",
        file.layer_enabled,
        keep.len(),
        app.webview_windows()
            .keys()
            .filter(|l| l.starts_with("box-"))
            .count()
    ));
}

fn create(app: &AppHandle, b: &crate::desktop_boxes::DesktopBoxDto, w: f64, h: f64) {
    let label = label_for(&b.id);
    let url = format!("box.html?id={}", b.id);
    let built = tauri::webview::WebviewWindowBuilder::new(
        app,
        label.clone(),
        tauri::WebviewUrl::App(url.into()),
    )
    .title(format!("NextDesktop 盒子 {}", b.title))
    .inner_size(w, h)
    .min_inner_size(MIN_W, 60.0)
    // Frameless and transparent: the box's own glass panel is the window, so
    // the wallpaper and the icons inside its rectangle stay visible through the
    // gaps between tiles.
    .decorations(false)
    .transparent(true)
    .background_color(tauri::window::Color(0, 0, 0, 0))
    .shadow(false)
    // Resizing goes through the page's own handle (`startResize`), so the OS
    // must be allowed to resize a window that has no frame.
    .resizable(true)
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
            let _ = window.set_always_on_bottom(true);
            let _ = window.set_position(tauri::LogicalPosition::new(b.x, b.y));
            #[cfg(windows)]
            {
                // Last, and repeated once: `set_always_on_bottom` re-applies
                // tao's cached window styles and wiped `WS_EX_NOACTIVATE` when
                // it ran after this (measured ex 0x8000190 -> 0x40110).
                crate::platform::make_desktop_item(&window);
                let again = window.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(700));
                    crate::platform::make_desktop_item(&again);
                });
            }
            crate::blog(&format!("box window: created {label} ({w}x{h})"));
        }
        Err(e) => crate::blog(&format!("box window: create {label} failed: {e}")),
    }
}

/// Shows/hides every box window without touching the config — used when the
/// content layer is toggled from the desktop.
pub fn set_visible(app: &AppHandle, visible: bool) {
    for (label, window) in app.webview_windows() {
        if label.starts_with("box-") {
            let _ = if visible {
                window.show()
            } else {
                window.hide()
            };
        }
    }
}
