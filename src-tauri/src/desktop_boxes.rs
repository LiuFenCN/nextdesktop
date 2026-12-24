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
    /// Sub-classification: only list this file family ("image", "video", ...).
    /// Empty = the whole folder. Lives in the DTO so a boxes round-trip (drag,
    /// rename, theme save) does not drop it.
    #[serde(default)]
    pub filter: String,
    /// Merged labels (KuTea tabs). Empty = single-folder box.
    #[serde(default)]
    pub tabs: Vec<BoxTab>,
    /// Icon-grid cell size in px (Ctrl+wheel in a box walks the ladder the page
    /// defines). 0 = the page default; it lives in the DTO for the same reason
    /// `filter` does — a boxes round trip must not drop it.
    #[serde(default)]
    pub icon_size: u32,
    /// Locked: position, size and expanded state are fixed; move/resize and
    /// hover auto-collapse are disabled for this box.
    #[serde(default)]
    pub locked: bool,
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
            filter: String::new(),
            tabs: Vec::new(),
            icon_size: 0,
            locked: false,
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
    /// Collapse to a capsule when the pointer leaves, expand on hover.
    #[serde(default)]
    pub auto_collapse: bool,
}

impl Default for BoxThemeSettings {
    fn default() -> Self {
        Self {
            opacity: 0.72,
            blur: 18.0,
            show_title: true,
            auto_collapse: false,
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
    /// File-family filter for type-split tabs (all share one folder). Empty =
    /// the whole folder, which is what merged folder-tabs use.
    #[serde(default)]
    pub filter: String,
}

impl Default for BoxTab {
    fn default() -> Self {
        Self {
            title: String::new(),
            folder: String::new(),
            filter: String::new(),
        }
    }
}

/// Custom tidy rule (Coodesker-style): a desktop file is claimed by the rule
/// when it matches any listed suffix (comma separated, dot included) OR its
/// name contains any listed keyword (comma separated, case-insensitive). The
/// two lists are alternatives, so a rule can catch `.jpg,.png` *or* anything
/// named "screenshot". An empty rule claims nothing; `*` in `exts` claims all.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OrganizeRule {
    pub exts: String,
    #[serde(default)]
    pub keywords: String,
    pub box_id: String,
}

impl Default for OrganizeRule {
    fn default() -> Self {
        Self {
            exts: String::new(),
            keywords: String::new(),
            box_id: String::new(),
        }
    }
}

impl OrganizeRule {
    /// True when `name` (with lowercased `ext` like `.jpg`) satisfies this rule.
    fn matches(&self, name_lower: &str, ext: &str) -> bool {
        let ext_hit = self
            .exts
            .to_lowercase()
            .split(',')
            .map(|e| e.trim())
            .filter(|e| !e.is_empty())
            .any(|e| e == ext || e == "*");
        let kw_hit = self
            .keywords
            .to_lowercase()
            .split(',')
            .map(|k| k.trim())
            .filter(|k| !k.is_empty())
            .any(|k| name_lower.contains(k));
        ext_hit || kw_hit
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
    /// Desktop tidy rules (suffix/keyword -> box).
    #[serde(default)]
    pub organize_rules: Vec<OrganizeRule>,
    /// Coodesker-style realtime arrange: when on, the desktop is watched and
    /// matching files are tidied into their boxes automatically as they arrive.
    /// Off by default — moving the user's files without asking is opt-in.
    #[serde(default)]
    pub auto_organize: bool,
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
            auto_organize: false,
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
    // Same rule as the launchpad: a box title is unique among its siblings, so
    // a second "新盒子 …" from the same second cannot shadow the first.
    let mut title = name.clone();
    {
        let base = title.trim().to_string();
        let mut n = 2usize;
        while file
            .boxes
            .iter()
            .any(|b| b.title.eq_ignore_ascii_case(&title))
        {
            title = format!("{base} {n}");
            n += 1;
        }
    }
    let n = file.boxes.len();
    file.boxes.push(DesktopBoxDto {
        id: format!("box-{stamp}"),
        title: title.clone(),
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
        filter: String::new(),
        tabs: Vec::new(),
        icon_size: 0,
        locked: false,
    });
    file.layer_enabled = true;
    save_boxes(&file)?;
    if let Some(app) = crate::platform::current_app() {
        use tauri::Emitter;
        let _ = app.emit("boxes://changed", serde_json::json!({}));
    }
    Ok(name)
}

/// Box titles are unique, same rule as the launchpad.
///
/// `boxes_save` takes the whole list from the UI, so a rename or a new box
/// whose title collides has to be corrected here — otherwise two boxes end up
/// sharing one name and neither the grid nor the desktop can tell them apart.
pub fn unique_box_titles(file: &mut BoxesFile) -> bool {
    let all: Vec<String> = file.boxes.iter().map(|b| b.title.clone()).collect();
    let mut taken: Vec<String> = Vec::new();
    let mut changed = false;
    for b in file.boxes.iter_mut() {
        let base = b.title.trim();
        let base = if base.is_empty() { "盒子" } else { base };
        if !taken.iter().any(|t| t.eq_ignore_ascii_case(base)) {
            if b.title != base {
                b.title = base.to_string();
                changed = true;
            }
            taken.push(b.title.clone());
            continue;
        }
        let mut n = 2usize;
        loop {
            let cand = format!("{base} {n}");
            let free = !all.iter().any(|r| r.eq_ignore_ascii_case(&cand))
                && !taken.iter().any(|t| t.eq_ignore_ascii_case(&cand));
            if free {
                b.title = cand;
                changed = true;
                taken.push(b.title.clone());
                break;
            }
            n += 1;
        }
    }
    changed
}

/// Tell every surface that reads the box file (desktop layer, launchpad,
/// settings) that it changed. Called by the launchpad-side mutations below so a
/// box created there appears on the wallpaper immediately.
fn emit_boxes_changed() {
    if let Some(app) = crate::platform::current_app() {
        use tauri::Emitter;
        let _ = app.emit("boxes://changed", serde_json::json!({}));
    }
}

/// The label a box gets from its folder when the caller supplies no title.
fn folder_label(folder: &str) -> String {
    Path::new(folder)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "新盒子".to_string())
}

/// Create a folder box, or return the one that already maps this folder.
///
/// This is the launchpad's "new box" path: the launchpad and the desktop share
/// one box store, so a box created in either place is the same object.
pub fn create_box(folder: &str, title: &str) -> Result<DesktopBoxDto, String> {
    let folder = folder.trim().to_string();
    if !folder.is_empty() && !Path::new(&folder).exists() {
        return Err("文件夹不存在".into());
    }
    let mut file = load_boxes();
    if !folder.is_empty() {
        if let Some(existing) = file
            .boxes
            .iter()
            .find(|b| b.folder.eq_ignore_ascii_case(&folder))
        {
            return Ok(existing.clone());
        }
    }
    let title = if title.trim().is_empty() {
        folder_label(&folder)
    } else {
        title.trim().to_string()
    };
    let mut title = title;
    {
        let base = title.clone();
        let mut n = 2usize;
        while file
            .boxes
            .iter()
            .any(|b| b.title.eq_ignore_ascii_case(&title))
        {
            title = format!("{base} {n}");
            n += 1;
        }
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let n = file.boxes.len();
    let box_ = DesktopBoxDto {
        id: format!("box-{stamp}"),
        title,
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
        filter: String::new(),
        tabs: Vec::new(),
        icon_size: 0,
        locked: false,
    };
    file.boxes.push(box_.clone());
    file.layer_enabled = true;
    save_boxes(&file)?;
    emit_boxes_changed();
    Ok(box_)
}

fn box_index(file: &BoxesFile, id: &str) -> Result<usize, String> {
    file.boxes
        .iter()
        .position(|b| b.id == id)
        .ok_or_else(|| "盒子不存在".to_string())
}

pub fn rename_box(id: &str, title: &str) -> Result<DesktopBoxDto, String> {
    let wanted = title.trim();
    if wanted.is_empty() {
        return Err("名称不能为空".into());
    }
    let mut file = load_boxes();
    let i = box_index(&file, id)?;
    let mut next = wanted.to_string();
    {
        let base = next.clone();
        let mut n = 2usize;
        while file
            .boxes
            .iter()
            .enumerate()
            .any(|(j, b)| j != i && b.title.eq_ignore_ascii_case(&next))
        {
            next = format!("{base} {n}");
            n += 1;
        }
    }
    file.boxes[i].title = next;
    let out = file.boxes[i].clone();
    save_boxes(&file)?;
    emit_boxes_changed();
    Ok(out)
}

/// Delete a box. The folder it was mapping stays untouched on disk — a box is a
/// view, so removing it must never delete the user's files.
pub fn remove_box(id: &str) -> Result<DesktopBoxDto, String> {
    let mut file = load_boxes();
    let i = box_index(&file, id)?;
    let removed = file.boxes.remove(i);
    save_boxes(&file)?;
    emit_boxes_changed();
    Ok(removed)
}

pub fn add_box_tab(id: &str, folder: &str, title: &str) -> Result<DesktopBoxDto, String> {
    let folder = folder.trim().to_string();
    if folder.is_empty() || !Path::new(&folder).exists() {
        return Err("文件夹不存在".into());
    }
    let mut file = load_boxes();
    let i = box_index(&file, id)?;
    if file.boxes[i].tabs.iter().any(|t| t.folder.eq_ignore_ascii_case(&folder)) {
        return Ok(file.boxes[i].clone());
    }
    let title = if title.trim().is_empty() {
        folder_label(&folder)
    } else {
        title.trim().to_string()
    };
    file.boxes[i].tabs.push(BoxTab {
        title,
        folder,
        filter: String::new(),
    });
    let out = file.boxes[i].clone();
    save_boxes(&file)?;
    emit_boxes_changed();
    Ok(out)
}

pub fn remove_box_tab(id: &str, folder: &str) -> Result<DesktopBoxDto, String> {
    let folder = folder.trim().to_string();
    let mut file = load_boxes();
    let i = box_index(&file, id)?;
    file.boxes[i]
        .tabs
        .retain(|t| !t.folder.eq_ignore_ascii_case(&folder));
    // Never leave the active view pointing at a label that just went away: fall
    // back to the first remaining label, or to the box's own folder.
    if file.boxes[i].folder.eq_ignore_ascii_case(&folder) {
        let next = file.boxes[i]
            .tabs
            .first()
            .map(|t| (t.folder.clone(), t.filter.clone()));
        if let Some((f, flt)) = next {
            file.boxes[i].folder = f;
            file.boxes[i].filter = flt;
        }
    }
    let out = file.boxes[i].clone();
    save_boxes(&file)?;
    emit_boxes_changed();
    Ok(out)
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

/// Record the icon preference so the panel's switch agrees with the desktop.
/// NexDesk hides the icons at every launch, so without this the checkbox would
/// read "off" while the icons are visibly gone.
pub fn set_hide_icons_pref(v: bool) {
    let mut file = load_boxes();
    if file.hide_icons != v {
        file.hide_icons = v;
        let _ = save_boxes(&file);
    }
}

/// The boxes layer is on — the desktop's content is ours, not Explorer's.
pub fn layer_enabled() -> bool {
    load_boxes().layer_enabled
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
        filter: String::new(),
        tabs: Vec::new(),
        icon_size: 0,
        locked: false,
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
    for name in [
        "nexdesk-boxes.json",
        "nexdesk-config.json",
        "nexdesk-dock.json",
    ] {
        if let Some(parent) = boxes_path().parent() {
            let src = parent.join(name);
            if src.is_file() {
                let _ = std::fs::copy(&src, dir.join(name));
            }
        }
    }
    prune_backups();
    Ok(dir
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default())
}

fn prune_backups() {
    let root = backup_dir();
    let Ok(rd) = std::fs::read_dir(&root) else {
        return;
    };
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
    let Ok(rd) = std::fs::read_dir(&root) else {
        return vec![];
    };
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
    for name in [
        "nexdesk-boxes.json",
        "nexdesk-config.json",
        "nexdesk-dock.json",
    ] {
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
        filter: source.filter.clone(),
    });
    file.boxes.retain(|b| b.id != source_id);
    save_boxes(&file)?;
    notify_boxes_changed();
    Ok(())
}

pub fn box_split_tab(id: &str, folder: &str, filter: &str) -> Result<(), String> {
    let file = load_boxes();
    let Some(box_item) = file.boxes.iter().find(|b| b.id == id).cloned() else {
        return Err("盒子不存在".into());
    };
    let Some(pos) = box_item
        .tabs
        .iter()
        .position(|t| t.folder == folder && t.filter == filter)
    else {
        return Err("标签不存在".into());
    };
    if box_item.tabs.len() <= 1 {
        return Err("至少保留一个标签".into());
    }
    let tab = box_item.tabs[pos].clone();
    let mut new_file = file.clone();
    if let Some(t) = new_file.boxes.iter_mut().find(|b| b.id == id) {
        t.tabs.remove(pos);
        // If the active tab was the split one, fall back to the first tab.
        if t.folder == folder && t.filter == filter {
            if let Some(first) = t.tabs.first() {
                t.folder = first.folder.clone();
                t.filter = first.filter.clone();
            }
        }
    }
    let n = new_file.boxes.len();
    new_file.boxes.push(DesktopBoxDto {
        id: format!(
            "box-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        ),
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
        filter: tab.filter.clone(),
        tabs: Vec::new(),
        icon_size: box_item.icon_size,
        locked: false,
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
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if name.starts_with("desktop.ini") {
            continue;
        }
        let lower = name.to_lowercase();
        let ext = format!(".{}", lower.rsplit('.').next().unwrap_or(""));
        let Some(rule) = file.organize_rules.iter().find(|r| r.matches(&lower, &ext)) else {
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
            crate::blog(&format!(
                "organize: cannot move {name} into {:?}: {e}",
                target.folder
            ));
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
