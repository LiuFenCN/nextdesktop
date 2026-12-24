//! 壁纸上的悬浮控件条（HUD）——一个独立的小窗口，底部居中。
//!
//! 为什么不是画在壁纸图层里：壁纸窗口是 `SHELLDLL_DefView` 的子窗口，并且
//! 整块 `set_ignore_cursor_events(true)`（桌面需要右键菜单、图标和穿透点击）。
//! 把控件画在那里等于画在一块永远收不到鼠标的画布上——上一版“控件没法用”
//! 的根因。这里按 Rainmeter / 小组件的做法给控件自己开一个小窗口：只占底部
//! 中间那一小块，透明、无边框、不进任务栏、不抢焦点（`NOACTIVATE`），
//! 尺寸随内容变化（动作面板展开时向上长）。

use tauri::{AppHandle, Manager};

/// 窗口 label。前端在 `hud.html` 里。
pub const LABEL: &str = "hud";

/// 距工作区底边（任务栏上沿）的留白，逻辑像素。
const MARGIN: f64 = 26.0;

fn should_show(app: &AppHandle) -> bool {
    let state = app.state::<crate::AppState>();
    let kind = state
        .wallpaper
        .lock()
        .map(|w| w.current.kind.clone())
        .unwrap_or_default();
    kind == "program" || kind == "video"
}

/// 让 HUD 窗口跟上当前壁纸类型：程序/动态壁纸显示，其它类型隐藏。
/// 必须在主线程调用（创建窗口会死锁在工作线程上）。
pub fn sync(app: &AppHandle) {
    let want = should_show(app);
    match (want, app.get_webview_window(LABEL)) {
        (true, Some(win)) => {
            place(app, &win);
            let _ = win.show();
        }
        (true, None) => {
            if let Err(e) = create(app) {
                crate::blog(&format!("hud: create failed — {e}"));
            }
        }
        (false, Some(win)) => {
            let _ = win.hide();
        }
        (false, None) => {}
    }
}

fn create(app: &AppHandle) -> Result<(), String> {
    let built = tauri::webview::WebviewWindowBuilder::new(
        app,
        LABEL,
        tauri::WebviewUrl::App("hud.html".into()),
    )
    .title("NextDesktop HUD")
    .inner_size(560.0, 88.0)
    .decorations(false)
    .transparent(true)
    .background_color(tauri::window::Color(0, 0, 0, 0))
    .shadow(false)
    .resizable(false)
    .skip_taskbar(true)
    .focused(false)
    .visible(false)
    .build()
    .map_err(|e| e.to_string())?;

    #[cfg(windows)]
    {
        crate::platform::make_webview_transparent(&built);
        crate::platform::hide_from_taskbar(&built);
    }
    // 桌面层：在所有普通窗口之下、壁纸之上，和小组件同一条带。
    let _ = built.set_always_on_bottom(true);
    place(app, &built);
    #[cfg(windows)]
    {
        // 点击不抢焦点 → 不会把 HUD 提到正在用的应用前面。样式要在
        // `set_always_on_bottom` 之后再加，tao 会用它缓存的样式覆盖。
        crate::platform::make_desktop_item(&built);
        // 但动作面板的搜索框需要键盘。
        crate::platform::allow_activate(&built);
    }
    let _ = built.show();
    // tao 会在建窗后的一小段时间里把缓存的 ex-style 再刷一遍（小组件为此也
    // 在 700ms 后重加了 NOACTIVATE）。这里反过来：把可激活再补一次，否则动作
    // 面板的搜索框拿不到键盘。
    #[cfg(windows)]
    {
        let again = built.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(800));
            crate::platform::allow_activate(&again);
        });
    }
    crate::blog("hud: window created");
    Ok(())
}

/// 逻辑尺寸 → 物理；窗口位置永远居中贴住工作区底部。
fn place(app: &AppHandle, win: &tauri::WebviewWindow) {
    let scale = app
        .primary_monitor()
        .ok()
        .flatten()
        .map(|m| m.scale_factor())
        .unwrap_or(1.0)
        .max(0.5);
    let size = match win.outer_size() {
        Ok(s) => s,
        Err(_) => return,
    };
    #[cfg(windows)]
    let (wx, wy, ww, wh) = {
        let m = crate::platform::monitors::primary();
        (m.work_x, m.work_y, m.work_width.max(1), m.work_height.max(1))
    };
    #[cfg(not(windows))]
    let (wx, wy, ww, wh) = (0, 0, 1920, 1040);

    let x = wx + (ww - size.width as i32) / 2;
    let y = wy + wh - size.height as i32 - (MARGIN * scale).round() as i32;
    let _ = win.set_position(tauri::PhysicalPosition::new(x, y));
}

/// 前端按内容量出来的 CSS 尺寸；窗口跟着变，再重新贴底居中。
pub fn resize(app: &AppHandle, w_css: f64, h_css: f64) -> Result<(), String> {
    let Some(win) = app.get_webview_window(LABEL) else {
        return Ok(());
    };
    let scale = app
        .primary_monitor()
        .ok()
        .flatten()
        .map(|m| m.scale_factor())
        .unwrap_or(1.0)
        .max(0.5);
    // 留 1px 余量，避免 CSS 取整把右/下边缘截掉。
    let w = (w_css.clamp(120.0, 1200.0) * scale).round() as u32 + 1;
    let h = (h_css.clamp(36.0, 900.0) * scale).round() as u32 + 1;
    let _ = win.set_size(tauri::PhysicalSize::new(w, h));
    place(app, &win);
    Ok(())
}