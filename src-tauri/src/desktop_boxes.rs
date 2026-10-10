//! DeskBox-style desktop organization: interactive boxes on the wallpaper layer.
//!
//! Design (learned from DeskBox / Fences):
//! - Boxes are **views onto real folders** — we never move user files unless
//!   the user explicitly drags them between boxes or runs "Organize Desktop".
//! - The boxes UI lives inside the engine wallpaper window (same surface,
//!   no extra transparent WebView). Rust-side hit-testing toggles
//!   click-through so only box areas capture the mouse.
//! - Organize Desktop buckets files by type into subfolders (dry-run first).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Legacy in-repo config from early builds — migrated once on startup.
const LEGACY_BOXES_PATH: &str = "nexdesk-boxes.json";

static BOXES_PATH: OnceLock<PathBuf> = OnceLock::new();

pub fn init(app: &tauri::AppHandle) {
    use tauri::Manager;
    let dir = app
        .path()
        .app_config_dir()
        .unwrap_or_else(|_| std::env::temp_dir().join("nexdesk"));
    let _ = std::fs::create_dir_all(&dir);
    let target = dir.join("nexdesk-boxes.json");
    // One-time migration from the legacy repo-local file.
    if !target.exists() && Path::new(LEGACY_BOXES_PATH).exists() {
        if let Ok(data) = std::fs::read_to_string(LEGACY_BOXES_PATH) {
            let _ = std::fs::write(&target, data);
        }
    }
    let _ = BOXES_PATH.set(target);
}

fn boxes_path() -> PathBuf {
    BOXES_PATH
        .get()
        .cloned()
        .unwrap_or_else(|| PathBuf::from(LEGACY_BOXES_PATH))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DesktopBoxDto {
    pub id: String,
    pub title: String,
    pub folder: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub layout: String, // "icons" | "list"
    pub visible: bool,
    pub sort_by: String, // "name" | "type" | "size" | "modified"
    pub sort_asc: bool,
    /// Capsule mode: box collapsed into a small pill.
    pub collapsed: bool,
    /// Optional accent color, "" = default (#RRGGBB).
    pub accent: String,
    /// Merged labels (KuTea tabs). Empty = single-folder box.
    #[serde(default)]
    pub tabs: Vec<BoxTab>,
}

impl Default for DesktopBoxDto {
    fn default() -> Self {
        Self {
            id: String::new(),
            title: "盒子".into(),
            folder: String::new(),
            x: 40.0,
            y: 40.0,
            w: 320.0,
            h: 200.0,
            layout: "icons".into(),
            visible: true,
            sort_by: "name".into(),
            sort_asc: true,
            collapsed: false,
            accent: String::new(),
            tabs: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BoxThemeSettings {
    /// Glass darkness 0.0-1.0 (higher = more opaque).
    pub opacity: f64,
    /// backdrop-filter blur radius in px (0 = off).
    pub blur: f64,
    /// Show the box title bar.
    pub show_title: bool,
}

impl Default for BoxThemeSettings {
    fn default() -> Self {
        Self {
            opacity: 0.72,
            blur: 18.0,
            show_title: true,
        }
    }
}

/// One label inside a box (KuTea-style merge): a box with N tabs shows N
/// folder labels in its header; the active one drives `folder`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BoxTab {
    pub title: String,
    pub folder: String,
}

impl Default for BoxTab {
    fn default() -> Self {
        Self {
            title: String::new(),
            folder: String::new(),
        }
    }
}

/// Custom tidy rule: files matching any suffix (comma separated, dot
/// included) on the desktop get moved into the mapped box's folder.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OrganizeRule {
    pub exts: String,
    pub box_id: String,
}

impl Default for OrganizeRule {
    fn default() -> Self {
        Self {
            exts: String::new(),
            box_id: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BoxesFile {
    /// Master switch: is the interactive boxes layer active on the wallpaper?
    pub layer_enabled: bool,
    /// Box theme (KuTea-style): glass opacity / backdrop blur / title bar.
    #[serde(default)]
    pub settings: BoxThemeSettings,
    /// Desktop tidy rules (suffix -> box).
    #[serde(default)]
    pub organize_rules: Vec<OrganizeRule>,
    /// Hide native desktop icons while the layer is on (DeskBox workflow).
    /// Off = keep icons visible (they sit behind the engine window anyway
    /// until the layer is turned off).
    pub hide_icons: bool,
    pub boxes: Vec<DesktopBoxDto>,
}

impl Default for BoxesFile {
    fn default() -> Self {
        Self {
            layer_enabled: false,
            settings: BoxThemeSettings::default(),
            organize_rules: Vec::new(),
            hide_icons: true,
            boxes: Vec::new(),
        }
    }
}

pub fn load_boxes() -> BoxesFile {
    std::fs::read_to_string(boxes_path())
        .ok()
        // Tolerate UTF-8 BOM (Notepad / PowerShell writes) — serde_json
        // rejects \u{feff} as "expected value".
        .map(|s| s.trim_start_matches('\u{feff}').to_string())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Quick box from the desktop right-click menu: create a fresh folder on
/// the real desktop and immediately map a box onto it. No dialogs.
pub fn quick_create_box() -> Result<String, String> {
    let desktop = crate::shell_ops::known_desktop_dir();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let name = format!("新盒子 {}", (stamp / 1000) % 100000);
    let folder = crate::shell_ops::create_dir(&desktop, &name)?;
    let mut file = load_boxes();
    let n = file.boxes.len();
    file.boxes.push(DesktopBoxDto {
        id: format!("box-{stamp}"),
        title: name.clone(),
        folder,
        x: 60.0 + ((n as f64 * 48.0) % 400.0),
        y: 80.0 + ((n as f64 * 40.0) % 200.0),
        w: 320.0,
        h: 220.0,
        layout: "icons".into(),
        visible: true,
        sort_by: "name".into(),
        sort_asc: true,
        collapsed: false,
        accent: String::new(),
        tabs: Vec::new(),
    });
    file.layer_enabled = true;
    save_boxes(&file)?;
    if let Some(app) = crate::platform::current_app() {
        use tauri::Emitter;
        let _ = app.emit("boxes://changed", serde_json::json!({}));
    }
    Ok(name)
}

pub fn save_boxes(file: &BoxesFile) -> Result<(), String> {
    let s = serde_json::to_string_pretty(file).map_err(|e| e.to_string())?;
    if let Some(parent) = boxes_path().parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(boxes_path(), s).map_err(|e| e.to_string())?;
    // The folder-watch thread arms one handle per mapped directory; a box that
    // was just added/removed/renamed needs that set rebuilt right now.
    #[cfg(windows)]
    crate::box_watch::request_rebuild();
    Ok(())
}

/// Create a folder-mapped box (start menu / context menu entry).
pub fn create_mapped_box(folder: &str) -> Value {
    let mut file = load_boxes();
    let n = file.boxes.len();
    let title = std::path::Path::new(folder)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "映射盒子".into());
    let dto = DesktopBoxDto {
        id: format!("box-{:x}", std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis()).unwrap_or(0)),
        title,
        folder: folder.to_string(),
        x: 80.0 + (n % 6) as f64 * 40.0,
        y: 80.0 + (n % 5) as f64 * 36.0,
        w: 300.0,
        h: 320.0,
        layout: "icons".into(),
        visible: true,
        sort_by: "name".into(),
        sort_asc: true,
        collapsed: false,
        accent: String::new(),
        tabs: Vec::new(),
    };
    let v = serde_json::to_value(&dto).unwrap_or_else(|_| serde_json::json!({}));
    file.boxes.push(dto);
    let _ = save_boxes(&file);
    v
}

/// Pull stranded boxes back onto the desktop after a resolution or monitor
/// change. Box rects are absolute CSS px over the wallpaper window, so a
/// smaller desktop leaves the right/bottom ones off-screen and unclickable.
/// Returns the number moved.
pub fn clamp_to_desktop(width: f64, height: f64) -> usize {
    if width < 200.0 || height < 200.0 {
        return 0;
    }
    let mut file = load_boxes();
    let mut moved = 0usize;
    for b in file.boxes.iter_mut() {
        let nx = b.x.clamp(0.0, (width - b.w).max(0.0));
        let ny = b.y.clamp(0.0, (height - b.h).max(0.0));
        if (nx - b.x).abs() > 0.5 || (ny - b.y).abs() > 0.5 {
            b.x = nx;
            b.y = ny;
            moved += 1;
        }
    }
    if moved > 0 {
        let _ = save_boxes(&file);
    }
    moved
}

pub fn boxes_json() -> Value {
    serde_json::to_value(load_boxes()).unwrap_or_else(|_| json!({ "boxes": [] }))
}

pub fn set_layer_enabled(enabled: bool) -> Result<(), String> {
    let mut file = load_boxes();
    file.layer_enabled = enabled;
    crate::blog(&format!(
        "set_layer_enabled({}): persisting boxes={}",
        enabled,
        file.boxes.len()
    ));
    save_boxes(&file)
}

/// Preference: hide native desktop icons while the boxes layer is on.
pub fn hide_icons_pref() -> bool {
    load_boxes().hide_icons
}

/// Ensure one box bound to the real desktop folder exists.
///
/// With the boxes layer on, desktop icons are hidden behind the engine
/// wallpaper window (DeskBox workflow): files stay reachable through this
/// box instead. Returns true when a new box was added.
pub fn ensure_desktop_box() -> bool {
    let desktop = crate::shell_ops::known_desktop_dir();
    let mut file = load_boxes();
    if file.boxes.iter().any(|b| b.folder == desktop) {
        return false;
    }
    let idx = file.boxes.len();
    file.boxes.push(DesktopBoxDto {
        id: format!("box-desktop-{}", chrono::Utc::now().timestamp_millis()),
        title: "桌面".into(),
        folder: desktop,
        x: 60.0 + ((idx * 48) % 420) as f64,
        y: 460.0,
        w: 380.0,
        h: 280.0,
        layout: "icons".into(),
        visible: true,
        sort_by: "name".into(),
        sort_asc: true,
        collapsed: false,
        accent: "#f59e0b".into(),
        tabs: Vec::new(),
    });
    let _ = save_boxes(&file);
    true
}

/// Preview: what "Organize Desktop" would do (no file moves).
pub fn organize_preview(desktop_dir: &str) -> Value {
    let d = Path::new(desktop_dir);
    if !d.is_dir() {
        return json!({ "ok": false, "error": format!("不是目录: {desktop_dir}") });
    }
    let mut buckets: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    let mut skipped = 0usize;
    if let Ok(rd) = std::fs::read_dir(d) {
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_file() {
                continue;
            }
            // skip hidden/system
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if name.starts_with('.') {
                skipped += 1;
                continue;
            }
            let cat = category_of(&name);
            buckets.entry(cat).or_default().push(name);
        }
    }
    let mut summary = Vec::new();
    for (cat, files) in buckets {
        summary.push(json!({ "category": cat, "count": files.len(), "sample": files.into_iter().take(8).collect::<Vec<_>>() }));
    }
    json!({
        "ok": true,
        "desktop": desktop_dir,
        "skipped": skipped,
        "categories": summary,
    })
}

pub(crate) fn category_of(name: &str) -> String {
    let ext = Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif" | "svg" | "heic" => "图片".into(),
        "mp4" | "webm" | "mov" | "mkv" | "avi" => "视频".into(),
        "mp3" | "wav" | "flac" | "ogg" | "m4a" => "音频".into(),
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" | "csv" => {
            "文档".into()
        }
        "zip" | "7z" | "rar" | "gz" | "tar" | "iso" => "压缩包".into(),
        "exe" | "msi" | "bat" | "ps1" | "lnk" => "快捷方式".into(),
        _ => "其他".into(),
    }
}

/// Execute organize: move desktop files into category subfolders under `dest_root`.
pub fn organize_desktop(desktop_dir: &str, dest_root: &str, mode: &str) -> Value {
    let d = Path::new(desktop_dir);
    let dest = Path::new(dest_root);
    if !d.is_dir() {
        return json!({ "ok": false, "error": format!("不是目录: {desktop_dir}") });
    }
    if dest_root.trim().is_empty() {
        return json!({ "ok": false, "error": "请先设置整理目标目录" });
    }
    let _ = std::fs::create_dir_all(dest);

    let dry = mode == "preview";
    let mut moved = 0usize;
    let mut errors = Vec::new();
    let mut by_cat: std::collections::BTreeMap<String, usize> = Default::default();

    let files: Vec<PathBuf> = match std::fs::read_dir(d) {
        Ok(rd) => rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && !p
                        .file_name()
                        .map(|n| n.to_string_lossy().starts_with('.'))
                        .unwrap_or(false)
            })
            .collect(),
        Err(e) => return json!({ "ok": false, "error": e.to_string() }),
    };

    for p in files {
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let cat = category_of(&name);
        let cat_dir = dest.join(&cat);
        if !dry {
            if let Err(e) = std::fs::create_dir_all(&cat_dir) {
                errors.push(format!("{name}: {e}"));
                continue;
            }
            let mut target = cat_dir.join(&name);
            if target.exists() {
                let stem = Path::new(&name)
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or("file".into());
                let ext = Path::new(&name)
                    .extension()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                target = cat_dir.join(format!("{stem}_1.{ext}"));
            }
            if let Err(e) = std::fs::rename(&p, &target) {
                if let Err(e2) = std::fs::copy(&p, &target).and_then(|_| std::fs::remove_file(&p)) {
                    errors.push(format!("{name}: {e} / {e2}"));
                    continue;
                }
            }
        }
        *by_cat.entry(cat).or_insert(0) += 1;
        moved += 1;
    }

    json!({
        "ok": true,
        "mode": mode,
        "moved": moved,
        "byCategory": by_cat,
        "errors": errors,
    })
}

/// List files inside a box folder (for desktop box widgets).
pub fn box_files(folder: &str, limit: usize) -> Value {
    let d = Path::new(folder);
    if !d.is_dir() {
        return json!({ "ok": false, "error": format!("不是目录: {folder}") });
    }
    let mut items = Vec::new();
    if let Ok(rd) = std::fs::read_dir(d) {
        for e in rd.flatten().take(limit) {
            let p = e.path();
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            items.push(json!({
                "name": name,
                "path": p.to_string_lossy(),
                "isDir": p.is_dir(),
            }));
        }
    }
    json!({ "ok": true, "folder": folder, "items": items })
}


// ---------------------------------------------------------------------------
// Desktop layout backups (KuTea 备份桌面 style): snapshot the boxes + config
// JSONs, keep the newest 7, one-click apply.
// ---------------------------------------------------------------------------

pub fn backup_dir() -> PathBuf {
    boxes_path()
        .parent()
        .map(|p| p.join("backups"))
        .unwrap_or_else(|| std::env::temp_dir().join("nexdesk-backups"))
}

const BACKUP_KEEP: usize = 7;

pub fn backup_create() -> Result<String, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let dir = backup_dir().join(format!("b_{stamp}"));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    for name in ["nexdesk-boxes.json", "nexdesk-config.json", "nexdesk-dock.json"] {
        if let Some(parent) = boxes_path().parent() {
            let src = parent.join(name);
            if src.is_file() {
                let _ = std::fs::copy(&src, dir.join(name));
            }
        }
    }
    prune_backups();
    Ok(dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())
}

fn prune_backups() {
    let root = backup_dir();
    let Ok(rd) = std::fs::read_dir(&root) else { return };
    let mut dirs: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            Some((meta.modified().ok()?, e.path()))
        })
        .collect();
    dirs.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in dirs.iter().skip(BACKUP_KEEP) {
        let _ = std::fs::remove_dir_all(path);
    }
}

pub fn backup_list() -> Vec<serde_json::Value> {
    let root = backup_dir();
    let Ok(rd) = std::fs::read_dir(&root) else { return vec![] };
    let mut out: Vec<(u64, String)> = rd
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let secs = name.strip_prefix("b_")?.parse::<u64>().ok()?;
            Some((secs, name))
        })
        .collect();
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out.into_iter()
        .map(|(secs, id)| {
            serde_json::json!({
                "id": id,
                "time": secs,
            })
        })
        .collect()
}

pub fn backup_apply(id: &str) -> Result<(), String> {
    if !id.chars().all(|c| c.is_ascii_digit() || c == '_') {
        return Err("非法备份 ID".into());
    }
    let dir = backup_dir().join(id);
    if !dir.is_dir() {
        return Err("备份不存在".into());
    }
    let parent = boxes_path()
        .parent()
        .map(|p| p.to_path_buf())
        .ok_or("配置目录未知")?;
    for name in ["nexdesk-boxes.json", "nexdesk-config.json", "nexdesk-dock.json"] {
        let src = dir.join(name);
        if src.is_file() {
            std::fs::copy(&src, parent.join(name)).map_err(|e| e.to_string())?;
        }
    }
    // Boxes layer reloads via boxes://changed.
    if let Some(app) = crate::platform::current_app() {
        use tauri::Emitter;
        let _ = app.emit("boxes://changed", serde_json::json!({}));
    }
    Ok(())
}

pub fn backup_delete(id: &str) -> Result<(), String> {
    if !id.chars().all(|c| c.is_ascii_digit() || c == '_') {
        return Err("非法备份 ID".into());
    }
    let dir = backup_dir().join(id);
    if dir.is_dir() {
        std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Daily auto-backup: once per calendar day at launch, keep 7.
pub fn backup_daily() {
    let today = {
        let d = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|v| v.as_secs() / 86400)
            .unwrap_or(0);
        d
    };
    let marker = backup_dir().join("last_daily");
    if let Ok(txt) = std::fs::read_to_string(&marker) {
        if txt.trim() == today.to_string() {
            return;
        }
    }
    if backup_create().is_ok() {
        let _ = std::fs::create_dir_all(backup_dir());
        let _ = std::fs::write(marker, today.to_string());
        crate::blog("backup: daily snapshot created");
    }
}


// ---------------------------------------------------------------------------
// Tabs: merge another box into this one as a label; split a label out.
// ---------------------------------------------------------------------------

pub fn box_merge_as_tab(target_id: &str, source_id: &str) -> Result<(), String> {
    if target_id == source_id {
        return Err("不能合并到自己".into());
    }
    let mut file = load_boxes();
    let source = file
        .boxes
        .iter()
        .find(|b| b.id == source_id)
        .cloned()
        .ok_or("源盒子不存在")?;
    let Some(target) = file.boxes.iter_mut().find(|b| b.id == target_id) else {
        return Err("目标盒子不存在".into());
    };
    target.tabs.push(BoxTab {
        title: source.title.clone(),
        folder: source.folder.clone(),
    });
    file.boxes.retain(|b| b.id != source_id);
    save_boxes(&file)?;
    notify_boxes_changed();
    Ok(())
}

pub fn box_split_tab(id: &str, folder: &str) -> Result<(), String> {
    let file = load_boxes();
    let Some(box_item) = file.boxes.iter().find(|b| b.id == id).cloned() else {
        return Err("盒子不存在".into());
    };
    let Some(pos) = box_item.tabs.iter().position(|t| t.folder == folder) else {
        return Err("标签不存在".into());
    };
    if box_item.tabs.len() <= 1 {
        return Err("至少保留一个标签".into());
    }
    let tab = box_item.tabs[pos].clone();
    let mut new_file = file.clone();
    if let Some(t) = new_file.boxes.iter_mut().find(|b| b.id == id) {
        t.tabs.remove(pos);
        // If the active folder was the split one, fall back to the first tab.
        if t.folder == folder {
            if let Some(first) = t.tabs.first() {
                t.folder = first.folder.clone();
            }
        }
    }
    let n = new_file.boxes.len();
    new_file.boxes.push(DesktopBoxDto {
        id: format!("box-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)),
        title: tab.title.clone(),
        folder: tab.folder.clone(),
        x: box_item.x + 40.0,
        y: box_item.y + 40.0,
        w: box_item.w,
        h: box_item.h,
        layout: box_item.layout.clone(),
        visible: true,
        sort_by: box_item.sort_by.clone(),
        sort_asc: true,
        collapsed: false,
        accent: box_item.accent.clone(),
        tabs: Vec::new(),
    });
    let _ = n;
    save_boxes(&new_file)?;
    notify_boxes_changed();
    Ok(())
}

fn notify_boxes_changed() {
    if let Some(app) = crate::platform::current_app() {
        use tauri::Emitter;
        let _ = app.emit("boxes://changed", serde_json::json!({}));
    }
}

// ---------------------------------------------------------------------------
// Custom tidy: move desktop files matching rule suffixes into boxes.
// ---------------------------------------------------------------------------

/// Returns `(moved, left_on_desktop, failed)`. `failed` is kept separate from
/// `left_on_desktop` on purpose: a file that matched a rule and then could not
/// be moved is an error the user must see, not the same thing as a file no rule
/// claimed. `organize_desktop` already reports per-file errors; this used to
/// fold all three outcomes into one counter.
pub fn organize_by_rules() -> Result<(usize, usize, usize), String> {
    let file = load_boxes();
    if file.organize_rules.is_empty() {
        return Ok((0, 0, 0));
    }
    let desktop = crate::shell_ops::known_desktop_dir();
    let rd = std::fs::read_dir(&desktop).map_err(|e| e.to_string())?;
    let mut moved = 0usize;
    let mut skipped = 0usize;
    let mut failed = 0usize;
    for entry in rd.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        if name.starts_with("desktop.ini") {
            continue;
        }
        let lower = name.to_lowercase();
        let ext = format!(
            ".{}",
            lower.rsplit('.').next().unwrap_or("")
        );
        let Some(rule) = file
            .organize_rules
            .iter()
            .find(|r| {
                r.exts
                    .to_lowercase()
                    .split(',')
                    .map(|e| e.trim().to_string())
                    .filter(|e| !e.is_empty())
                    .any(|e| e == ext || e == "*")
            })
        else {
            skipped += 1;
            continue;
        };
        let Some(target) = file.boxes.iter().find(|b| b.id == rule.box_id) else {
            crate::blog(&format!(
                "organize: rule {:?} points at box {} which no longer exists — {} left alone",
                rule.exts, rule.box_id, name
            ));
            failed += 1;
            continue;
        };
        if target.folder.is_empty() {
            crate::blog(&format!(
                "organize: box {} has no folder, rule {:?} cannot move {} — set its directory first",
                target.id, rule.exts, name
            ));
            failed += 1;
            continue;
        }
        let mut dest = std::path::PathBuf::from(&target.folder);
        dest.push(&name);
        // Don't overwrite: add a numeric suffix when it exists.
        let mut bump = 1;
        while dest.exists() {
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            let extension = path
                .extension()
                .map(|s| format!(".{}", s.to_string_lossy()))
                .unwrap_or_default();
            dest = std::path::PathBuf::from(&target.folder)
                .join(format!("{stem} ({bump}){extension}"));
            bump += 1;
        }
        if let Err(e) = std::fs::rename(&path, &dest) {
            crate::blog(&format!("organize: cannot move {name} into {:?}: {e}", target.folder));
            failed += 1;
        } else {
            moved += 1;
        }
    }
    if moved > 0 {
        notify_boxes_changed();
    }
    Ok((moved, skipped, failed))
}
