import { createContext } from "react";

/// Sub-classification: a box can show only one file family from its folder.
/// Empty = everything (the default, and what every existing box gets).
export type BoxFilter =
  | ""
  | "folder"
  | "image"
  | "video"
  | "audio"
  | "archive"
  | "doc"
  | "exe";

/// One label in a box's tab strip. Merged boxes use one tab per folder; a
/// type-split box uses one tab per file family over the SAME folder, so the
/// filter (not the folder) is what distinguishes those tabs.
export type BoxTab = { title: string; folder: string; filter?: BoxFilter };

export type DesktopBox = {
  id: string;
  title: string;
  folder: string;
  /// Only show this file family. Set by "按文件类型拆分".
  filter?: BoxFilter;
  x: number;
  y: number;
  w: number;
  h: number;
  layout: "icons" | "list";
  visible: boolean;
  sortBy: "name" | "type" | "size" | "modified";
  sortAsc: boolean;
  collapsed: boolean;
  accent: string;
  tabs?: BoxTab[];
  /** Icon-grid cell size in px. Ctrl+wheel walks `ICON_SIZES`. */
  iconSize?: number;
  /** Locked: position, size and expanded state fixed; move/resize/hover-collapse disabled. */
  locked?: boolean;
};

export type FileItem = {
  name: string;
  path: string;
  isDir: boolean;
  size: number;
  modifiedMs: number;
  /** Cached 256px cover if the backfill already made one; null otherwise. */
  thumb?: string | null;
};

export type Rect = { x: number; y: number; w: number; h: number };

/** The fields this layer paints. Each echo re-parses the boxes, so `tabs` has
 *  to be compared by content — reference equality would never hold. */
export function sameTabs(
  a: DesktopBox["tabs"],
  b: DesktopBox["tabs"],
): boolean {
  if (a === b) return true;
  if (!a || !b || a.length !== b.length) return false;
  return a.every(
    (t, i) =>
      t.title === b[i].title &&
      t.folder === b[i].folder &&
      (t.filter || "") === (b[i].filter || ""),
  );
}

/// The tab a box is currently showing: matched on folder AND filter, because a
/// type-split box keeps every tab on the same folder and differs only by filter.
export function isActiveTab(box: DesktopBox, t: BoxTab): boolean {
  return t.folder === box.folder && (t.filter || "") === (box.filter || "");
}

export function sameBox(a: DesktopBox, b: DesktopBox): boolean {
  return (
    a.id === b.id &&
    a.title === b.title &&
    a.folder === b.folder &&
    a.x === b.x &&
    a.y === b.y &&
    a.w === b.w &&
    a.h === b.h &&
    a.layout === b.layout &&
    a.collapsed === b.collapsed &&
    (a.locked ?? false) === (b.locked ?? false) &&
    a.sortBy === b.sortBy &&
    a.sortAsc === b.sortAsc &&
    a.accent === b.accent &&
    a.filter === b.filter &&
    a.visible === b.visible &&
    // Normalised, because a box that never zoomed has `undefined` locally and
    // `0` from Rust, and those are the same view.
    iconSizeOf(a) === iconSizeOf(b) &&
    sameTabs(a.tabs, b.tabs)
  );
}

/** Light-wallpaper theme: boxes flip to white glass + dark ink. */
export const BoxLightContext = createContext(false);

/** KuTea-style theme: glass opacity, backdrop blur, title bar toggle. */
export type BoxTheme = {
  opacity: number;
  blur: number;
  showTitle: boolean;
  autoCollapse: boolean;
};
export const DEFAULT_THEME: BoxTheme = {
  opacity: 0.72,
  blur: 18,
  showTitle: true,
  autoCollapse: false,
};
export const BoxThemeContext = createContext<BoxTheme>(DEFAULT_THEME);

export const TITLE_H = 36;
export const CAPSULE_W = 170;
export const CAPSULE_H = 36;
export const MIN_W = 220;
export const MIN_H = 150;
export const SAVE_DEBOUNCE = 300;
export const DEFAULT_ACCENT = "#3b82f6";

/**
 * Icon-grid sizes, in px, Explorer-style: Ctrl+wheel walks this ladder and the
 * chosen step is saved per box. 28 is what the grid shipped with, so every
 * existing box keeps its exact layout until the user zooms it. It stops at 56
 * because the shell icons behind it are extracted at 64px — one more step and
 * the folder in the box is blurrier than the folder on the desktop.
 */
export const ICON_SIZES = [20, 28, 40, 56];
export const DEFAULT_ICON_SIZE = 28;

/** The ladder value a box actually paints with (`0`/unset = the default). */
export function iconSizeOf(b: Pick<DesktopBox, "iconSize">): number {
  return ICON_SIZES.includes(b.iconSize ?? 0) ? (b.iconSize as number) : DEFAULT_ICON_SIZE;
}

/** `dir` is a wheel direction: up = bigger. Clamps at both ends, like Explorer. */
export function stepIconSize(cur: number | undefined, dir: number): number {
  const now = ICON_SIZES.includes(cur ?? 0) ? (cur as number) : DEFAULT_ICON_SIZE;
  const i = ICON_SIZES.indexOf(now);
  return ICON_SIZES[Math.min(ICON_SIZES.length - 1, Math.max(0, i + (dir > 0 ? 1 : -1)))];
}

/** Explorer's words for the same four steps, for anything that labels them. */
export const ICON_SIZE_LABEL: Record<number, string> = {
  20: "小",
  28: "中",
  40: "大",
  56: "特大",
};

/** Menu click: walk the ladder and wrap, so one row reaches every size. */
export function nextIconSize(cur: number | undefined): number {
  const now = ICON_SIZES.includes(cur ?? 0) ? (cur as number) : DEFAULT_ICON_SIZE;
  return ICON_SIZES[(ICON_SIZES.indexOf(now) + 1) % ICON_SIZES.length];
}

/** Everything the icon grid measures off the one size. */
export function iconGeom(px: number) {
  const thumbW = Math.round(px * 1.86);
  return {
    /** Landscape cover for pictures — 52x38 at the default step. */
    thumbW,
    thumbH: Math.round(px * 1.36),
    /** Grid track floor; `auto-fill` fits as many of these as the box allows. */
    track: thumbW + 20,
    font: Number((9.5 + px * 0.04).toFixed(1)),
  };
}

export const IMG_EXT = new Set(["png", "jpg", "jpeg", "webp", "gif", "bmp", "svg"]);
export const AUDIO_EXT = new Set(["mp3", "wav", "flac", "ogg", "m4a"]);
export const VIDEO_EXT = new Set(["mp4", "webm", "mov", "mkv", "avi"]);
export const ARCHIVE_EXT = new Set(["zip", "7z", "rar", "gz", "tar", "iso"]);
export const DOC_EXT = new Set(["pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt", "md", "csv"]);
export const EXE_EXT = new Set(["exe", "msi", "bat", "ps1", "lnk"]);

/// The family a file belongs to, as a filter key.
export function filterOf(it: FileItem): Exclude<BoxFilter, ""> {
  if (it.isDir) return "folder";
  const e = extOf(it.name);
  if (IMG_EXT.has(e)) return "image";
  if (VIDEO_EXT.has(e)) return "video";
  if (AUDIO_EXT.has(e)) return "audio";
  if (ARCHIVE_EXT.has(e)) return "archive";
  if (DOC_EXT.has(e)) return "doc";
  if (EXE_EXT.has(e)) return "exe";
  return "doc";
}

export const FILTER_LABEL: Record<Exclude<BoxFilter, "">, string> = {
  folder: "文件夹",
  image: "图片",
  video: "视频",
  audio: "音频",
  archive: "压缩包",
  doc: "文档",
  exe: "程序",
};

/// Does `it` belong in a box whose `filter` is `f`? An unset filter keeps
/// everything, so old boxes are untouched.
export function matchesFilter(it: FileItem, f: BoxFilter | undefined): boolean {
  if (!f) return true;
  return filterOf(it) === f;
}

export function accentOf(b: DesktopBox): string {
  return /^#[0-9a-fA-F]{6}$/.test(b.accent) ? b.accent : DEFAULT_ACCENT;
}

export function extOf(name: string): string {
  const i = name.lastIndexOf(".");
  return i >= 0 ? name.slice(i + 1).toLowerCase() : "";
}

export function fileEmoji(it: FileItem): string {
  if (it.isDir) return "📁";
  const e = extOf(it.name);
  if (IMG_EXT.has(e)) return "🖼️";
  if (VIDEO_EXT.has(e)) return "🎬";
  if (AUDIO_EXT.has(e)) return "🎵";
  if (ARCHIVE_EXT.has(e)) return "🗜️";
  if (DOC_EXT.has(e)) return "📄";
  if (EXE_EXT.has(e)) return "⚙️";
  return "📄";
}

export function typeLabel(it: FileItem): string {
  if (it.isDir) return "文件夹";
  const e = extOf(it.name);
  if (IMG_EXT.has(e)) return "图片";
  if (VIDEO_EXT.has(e)) return "视频";
  if (AUDIO_EXT.has(e)) return "音频";
  if (ARCHIVE_EXT.has(e)) return "压缩包";
  if (DOC_EXT.has(e)) return "文档";
  if (EXE_EXT.has(e)) return "程序";
  return e ? e.toUpperCase() : "文件";
}

export function formatSize(n: number): string {
  if (n <= 0) return "";
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  if (n < 1024 * 1024 * 1024) return `${(n / 1024 / 1024).toFixed(1)} MB`;
  return `${(n / 1024 / 1024 / 1024).toFixed(2)} GB`;
}

export function sortItems(items: FileItem[], box: DesktopBox): FileItem[] {
  const cmpName = (a: FileItem, b: FileItem) =>
    a.name.localeCompare(b.name, "zh", { numeric: true });
  const cmpKey = (a: FileItem, b: FileItem): number => {
    switch (box.sortBy) {
      case "type":
        return typeLabel(a).localeCompare(typeLabel(b), "zh") || cmpName(a, b);
      case "size":
        return a.size - b.size || cmpName(a, b);
      case "modified":
        return a.modifiedMs - b.modifiedMs || cmpName(a, b);
      default:
        return cmpName(a, b);
    }
  };
  // The direction belongs to the keys, not to the array: reversing the whole
  // result also reversed the folder-first partition, so 降序 put every folder
  // at the bottom of the box.
  const dir = box.sortAsc ? 1 : -1;
  return [...items].sort((a, b) => {
    if (a.isDir !== b.isDir) return a.isDir ? -1 : 1;
    return dir * cmpKey(a, b);
  });
}

export function parentOf(p: string): string {
  const norm = p.replace(/[\\/]+$/, "");
  const i = Math.max(norm.lastIndexOf("\\"), norm.lastIndexOf("/"));
  return i > 0 ? norm.slice(0, i) : norm;
}

// Same-window drag payload (HTML5 dnd custom types are unreliable on
// WebView2 across webviews; a window var is enough inside one webview).
declare global {
  interface Window {
    __nextdesktopDrag?: { paths: string[] } | null;
    __nextdesktopTabDrag?: { boxId: string; index: number; folder: string; filter: string } | null;
    __nextdesktopBoxRects?: Rect[];
  }
}

export type CtxMenu =
  | { kind: "box"; boxId: string; x: number; y: number }
  | { kind: "item"; boxId: string; path: string; isDir: boolean; x: number; y: number }
  | { kind: "blank"; boxId: string; x: number; y: number }
  | null;
