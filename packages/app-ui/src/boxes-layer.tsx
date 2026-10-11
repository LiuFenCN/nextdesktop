// Interactive desktop boxes layer — rendered inside the wallpaper window.
// Hit-test rects are reported to Rust; only box surfaces capture the mouse.
import { createContext, useCallback, useContext, useEffect, useRef, useState } from "react";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { listen } from "@tauri-apps/api/event";
import type { CSSProperties, ReactNode } from "react";
import type React from "react";

export type DesktopBox = {
  id: string;
  title: string;
  folder: string;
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
  tabs?: { title: string; folder: string }[];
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

type Rect = { x: number; y: number; w: number; h: number };

/** The fields this layer paints. Each echo re-parses the boxes, so `tabs` has
 *  to be compared by content — reference equality would never hold. */
function sameTabs(
  a: DesktopBox["tabs"],
  b: DesktopBox["tabs"],
): boolean {
  if (a === b) return true;
  if (!a || !b || a.length !== b.length) return false;
  return a.every((t, i) => t.title === b[i].title && t.folder === b[i].folder);
}

function sameBox(a: DesktopBox, b: DesktopBox): boolean {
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
    a.sortBy === b.sortBy &&
    a.sortAsc === b.sortAsc &&
    a.accent === b.accent &&
    a.visible === b.visible &&
    sameTabs(a.tabs, b.tabs)
  );
}

/** Light-wallpaper theme: boxes flip to white glass + dark ink. */
const BoxLightContext = createContext(false);

/** KuTea-style theme: glass opacity, backdrop blur, title bar toggle. */
type BoxTheme = { opacity: number; blur: number; showTitle: boolean };
const DEFAULT_THEME: BoxTheme = { opacity: 0.72, blur: 18, showTitle: true };
const BoxThemeContext = createContext<BoxTheme>(DEFAULT_THEME);

/** Real shell icons (same extractor the dock uses), cached per extension. */
const iconUrlCache = new Map<string, string>();
/** Extensions whose shell call failed — no cache entry, so this stops every
 *  remount from re-asking for an icon that will never come. */
const iconDead = new Set<string>();
/** Rows sharing an extension used to fire one `icon_for_lnk` each: 300 .docx
 *  files meant 300 identical IPCs on first paint. In-flight calls are shared. */
const iconInflight = new Map<string, Promise<string>>();

function shellIconUrl(key: string, samplePath: string): Promise<string> {
  const cached = iconUrlCache.get(key);
  if (cached !== undefined) return Promise.resolve(cached);
  if (iconDead.has(key)) return Promise.resolve("");
  const running = iconInflight.get(key);
  if (running) return running;
  const p = invoke<string>("icon_for_lnk", { path: samplePath })
    .then((r) => {
      if (!r) {
        iconDead.add(key);
        return "";
      }
      const u = convertFileSrc(r);
      iconUrlCache.set(key, u);
      return u;
    })
    .catch(() => {
      iconDead.add(key);
      return "";
    })
    .finally(() => {
      iconInflight.delete(key);
    });
  iconInflight.set(key, p);
  return p;
}

export function FileIcon({ name, isDir, path, size }: { name: string; isDir: boolean; path: string; size: number }) {
  const key = isDir ? "dir" : extOf(name) || "file";
  const [url, setUrl] = useState(() => iconUrlCache.get(key) || "");
  useEffect(() => {
    if (url) return;
    let cancelled = false;
    void shellIconUrl(key, path).then((u) => {
      if (!cancelled && u) setUrl(u);
    });
    return () => {
      cancelled = true;
    };
  }, [key, path, url]);
  if (url) {
    return (
      <img
        src={url}
        alt=""
        draggable={false}
        style={{ width: size, height: size, objectFit: "contain", display: "block" }}
      />
    );
  }
  return <span style={{ fontSize: size * 0.95, lineHeight: 1 }}>{fileEmoji({ name, isDir } as FileItem)}</span>;
}

const TITLE_H = 36;
const CAPSULE_W = 170;
const CAPSULE_H = 36;
const MIN_W = 220;
const MIN_H = 150;
const SAVE_DEBOUNCE = 300;
const DEFAULT_ACCENT = "#3b82f6";

const IMG_EXT = new Set(["png", "jpg", "jpeg", "webp", "gif", "bmp", "svg"]);
const AUDIO_EXT = new Set(["mp3", "wav", "flac", "ogg", "m4a"]);
const VIDEO_EXT = new Set(["mp4", "webm", "mov", "mkv", "avi"]);
const ARCHIVE_EXT = new Set(["zip", "7z", "rar", "gz", "tar", "iso"]);
const DOC_EXT = new Set(["pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt", "md", "csv"]);
const EXE_EXT = new Set(["exe", "msi", "bat", "ps1", "lnk"]);

function accentOf(b: DesktopBox): string {
  return /^#[0-9a-fA-F]{6}$/.test(b.accent) ? b.accent : DEFAULT_ACCENT;
}

function extOf(name: string): string {
  const i = name.lastIndexOf(".");
  return i >= 0 ? name.slice(i + 1).toLowerCase() : "";
}

function fileEmoji(it: FileItem): string {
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

function typeLabel(it: FileItem): string {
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

function formatSize(n: number): string {
  if (n <= 0) return "";
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  if (n < 1024 * 1024 * 1024) return `${(n / 1024 / 1024).toFixed(1)} MB`;
  return `${(n / 1024 / 1024 / 1024).toFixed(2)} GB`;
}

function sortItems(items: FileItem[], box: DesktopBox): FileItem[] {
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

function parentOf(p: string): string {
  const norm = p.replace(/[\\/]+$/, "");
  const i = Math.max(norm.lastIndexOf("\\"), norm.lastIndexOf("/"));
  return i > 0 ? norm.slice(0, i) : norm;
}

// Same-window drag payload (HTML5 dnd custom types are unreliable on
// WebView2 across webviews; a window var is enough inside one webview).
declare global {
  interface Window {
    __nexdeskDrag?: { paths: string[] } | null;
    __nexdeskBoxRects?: Rect[];
  }
}

type CtxMenu =
  | { kind: "box"; boxId: string; x: number; y: number }
  | { kind: "item"; boxId: string; path: string; isDir: boolean; x: number; y: number }
  | { kind: "blank"; boxId: string; x: number; y: number }
  | null;

// ---------------------------------------------------------------------------
// BoxesLayer
// ---------------------------------------------------------------------------

export function BoxesLayer({ enabled, light }: { enabled: boolean; light?: boolean }) {
  const [boxes, setBoxes] = useState<DesktopBox[]>([]);
  const [theme, setTheme] = useState<BoxTheme>(DEFAULT_THEME);
  const [filesMap, setFilesMap] = useState<Record<string, FileItem[]>>({});
  const [cwd, setCwd] = useState<Record<string, string>>({});
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [ctx, setCtx] = useState<CtxMenu>(null);
  const [renaming, setRenaming] = useState<string | null>(null);
  const [dragOver, setDragOver] = useState<string | null>(null);
  const [dragCount, setDragCount] = useState(0);
  const [dragPos, setDragPos] = useState<{ x: number; y: number } | null>(null);
  const [mergeTarget, setMergeTarget] = useState<string | null>(null);
  const saveTimer = useRef<number | null>(null);
  const rectsTimer = useRef<number | null>(null);
  const dragRef = useRef<{ id: string; x: number; y: number; w: number; h: number } | null>(null);

  const load = useCallback(async (): Promise<DesktopBox[]> => {
    try {
      const r = await invoke<{
        boxes: DesktopBox[];
        settings?: Partial<BoxTheme>;
      }>("boxes_get");
      const list = (r.boxes || []).filter((b) => b.visible !== false);
      setBoxes(list);
      if (r.settings) setTheme({ ...DEFAULT_THEME, ...r.settings });
      return list;
    } catch {
      /* first run */
      return [];
    }
  }, []);

  const persist = useCallback((next: DesktopBox[]) => {
    if (saveTimer.current) window.clearTimeout(saveTimer.current);
    saveTimer.current = window.setTimeout(() => {
      void invoke("boxes_save", { boxes: { boxes: next, layerEnabled: true } }).catch(
        () => undefined,
      );
    }, SAVE_DEBOUNCE);
  }, []);

  const refreshFiles = useCallback(async (box: DesktopBox) => {
    const dir = box.folder;
    if (!dir) return;
    try {
      const r = await invoke<{ items: FileItem[] }>("folder_list", { path: dir });
      setFilesMap((prev) => ({ ...prev, [box.id]: (r.items || []).slice(0, 300) }));
      setCwd((prev) => ({ ...prev, [box.id]: dir }));
    } catch {
      setFilesMap((prev) => ({ ...prev, [box.id]: [] }));
    }
  }, []);

  // External changes refresh the layer live: 盒子操作 from the start menu, and
  // any write into a mapped folder (Rust's box_watch turns the kernel
  // notification into this same event), so the file lists have to be re-read
  // too — that is the work the old 5s interval used to do on a timer.
  useEffect(() => {
    if (!enabled) return;
    const w = getCurrentWebviewWindow();
    const un = w.listen("nexdesk://boxes-refresh", () => {
      void load().then((list) => {
        for (const b of list) void refreshFiles(b);
      });
    });
    return () => {
      void un.then((fn) => fn());
    };
  }, [enabled, load, refreshFiles]);

  const patchBox = useCallback(
    (id: string, patch: Partial<DesktopBox>, save = true) => {
      setBoxes((prev) => {
        const next = prev.map((b) => (b.id === id ? { ...b, ...patch } : b));
        if (save) persist(next);
        return next;
      });
    },
    [persist],
  );

  useEffect(() => {
    void load();
    const un = listen("boxes://changed", () => {
      void invoke<{ boxes: DesktopBox[]; settings?: Partial<BoxTheme> }>("boxes_get")
        .then((r) => {
          // 面板调透明度/模糊/标题栏走 boxes_theme_set，它也只发这个事件；
          // 不重读 settings 的话主题要等到下一次目录变更才生效。
          if (r.settings) {
            const next = { ...DEFAULT_THEME, ...r.settings };
            setTheme((prev) =>
              prev.opacity === next.opacity &&
              prev.blur === next.blur &&
              prev.showTitle === next.showTitle
                ? prev
                : next,
            );
          }
          const list = (r.boxes || []).filter((b) => b.visible !== false);
          const drag = dragRef.current;
          setBoxes((prev) => {
            // Keep the local collapsed flag: an in-flight boxes_save echo
            // would otherwise roll a just-double-clicked expand/collapse back
            // ("折叠后展不开"). The same applies to anything the debounced save
            // has not written yet — while it is pending, this layer is ahead of
            // the file, so the echo must not drag the view mode back.
            const pending = saveTimer.current !== null;
            const localById = new Map(prev.map((b) => [b.id, b] as const));
            const merged = list.map((b) => {
              const local = localById.get(b.id);
              if (!local) return b;
              return pending
                ? {
                    ...b,
                    collapsed: local.collapsed,
                    layout: local.layout,
                    sortBy: local.sortBy,
                    sortAsc: local.sortAsc,
                  }
                : { ...b, collapsed: local.collapsed };
            });
            const out = !drag
              ? merged
              : // Keep live geometry for the box being dragged.
                merged.map((b) =>
                  b.id === drag.id ? { ...b, x: drag.x, y: drag.y, w: drag.w, h: drag.h } : b,
                );
            // Nothing actually changed: hand back the old array. Replacing every
            // box object identity re-renders each body — 300 rows twice for a
            // single view-mode click, once locally and once on this echo.
            if (
              out.length === prev.length &&
              out.every((b, i) => sameBox(b, prev[i]))
            ) {
              return prev;
            }
            return out;
          });
        })
        .catch(() => undefined);
    });
    return () => {
      void un.then((f) => f());
    };
  }, [load]);

  // Re-list whenever a box points at a folder we have not actually loaded:
  // 进入子目录 / 切标签 / 首次加载都走这里。Keying on `filesMap[id] === undefined`
  // left the old folder's items on screen after a navigate, because the map
  // entry already existed — `cwd` is the folder each entry belongs to.
  const folderKey = boxes.map((b) => `${b.id}:${b.folder}`).join("|");
  useEffect(() => {
    if (!enabled) return;
    for (const b of boxes) {
      if (b.folder && cwd[b.id] !== b.folder) void refreshFiles(b);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [folderKey, enabled]);

  // Report hit-test rects to the Rust polling layer (debounced) and expose
  // them for the weather renderer so rain splashes on box tops too.
  useEffect(() => {
    if (rectsTimer.current) window.clearTimeout(rectsTimer.current);
    rectsTimer.current = window.setTimeout(() => {
      const rects: Rect[] = enabled
        ? boxes
            .filter((b) => b.folder)
            .map((b) => ({
              x: b.x,
              y: b.y,
              w: b.w,
              h: b.collapsed ? CAPSULE_H : b.h,
            }))
        : [];
      window.__nexdeskBoxRects = rects;
      void invoke("boxes_report_rects", { rects }).catch(() => undefined);
    }, 120);
  }, [boxes, enabled]);

  const navigate = useCallback(
    (b: DesktopBox, dir: string) => {
      patchBox(b.id, { folder: dir });
    },
    [patchBox],
  );

  const addBoxWithFolder = useCallback(async (folder: string, title: string) => {
    try {
      const file = await invoke<{ boxes: DesktopBox[] }>("boxes_get");
      const n = file.boxes.length;
      await invoke("boxes_save", {
        boxes: {
          boxes: [
            ...file.boxes,
            {
              id: `box-${Date.now()}`,
              title,
              folder,
              x: 60 + ((n * 48) % 400),
              y: 80 + ((n * 40) % 200),
              w: 320,
              h: 220,
              layout: "icons",
              visible: true,
              sortBy: "name",
              sortAsc: true,
              collapsed: false,
              accent: "",
            },
          ],
          layerEnabled: true,
        },
      });
      // boxes_save emits boxes://changed — the layer reloads itself.
    } catch {
      /* best-effort */
    }
  }, []);

  // Quick box: no dialogs — a fresh folder on the desktop, mapped instantly.
  const createQuickBox = useCallback(async () => {
    try {
      const desktop = await invoke<string>("desktop_dir");
      const t = new Date();
      const name = `新盒子 ${String(t.getHours()).padStart(2, "0")}:${String(
        t.getMinutes(),
      ).padStart(2, "0")}:${String(t.getSeconds()).padStart(2, "0")}`;
      await invoke("folder_create", { parent: desktop, name });
      const root = desktop.replace(/[\\/]+$/, "");
      await addBoxWithFolder(`${root}\\${name}`, name);
    } catch {
      /* ignore */
    }
  }, [addBoxWithFolder]);

  // Mapped box: pick an existing folder.
  const createMappedBox = useCallback(async () => {
    try {
      const { open } = await import("@tauri-apps/plugin-dialog");
      const dir = await open({ directory: true });
      if (typeof dir !== "string" || !dir) return;
      const title = dir.split(/[\\/]/).filter(Boolean).pop() || "新盒子";
      await addBoxWithFolder(dir, title);
    } catch {
      /* cancelled */
    }
  }, [addBoxWithFolder]);

  const refreshBox = useCallback(
    (boxId: string) => {
      setBoxes((cur) => {
        const b = cur.find((x) => x.id === boxId);
        if (b) void refreshFiles(b);
        return cur;
      });
    },
    [refreshFiles],
  );

  const moveInto = useCallback(
    (destBox: DesktopBox, paths: string[]) => {
      if (paths.length === 0) {
        // External drop (Explorer) — files were written by the shell; refresh.
        void refreshFiles(destBox);
        return;
      }
      const dest = destBox.folder;
      if (!dest) return;
      void invoke("files_move", { paths, destDir: dest })
        .then(() => {
          setBoxes((cur) => {
            for (const b of cur) {
              if (b.folder === dest) void refreshFiles(b);
            }
            return cur;
          });
        })
        .catch(() => undefined);
    },
    [refreshFiles],
  );

  const mergeAsTab = useCallback(async (targetId: string, sourceId: string) => {
    try {
      await invoke("box_merge_as_tab", { targetId, sourceId });
      setMergeTarget(null);
    } catch {
      /* ignore */
    }
  }, []);

  const splitTab = useCallback(async (id: string, folder: string) => {
    try {
      await invoke("box_split_tab", { id, folder });
    } catch {
      /* ignore */
    }
  }, []);

  const beginMove = useCallback(
    (e: React.PointerEvent, b: DesktopBox) => {
      if (e.button !== 0) return;
      e.preventDefault();
      e.stopPropagation();
      const startX = e.clientX;
      const startY = e.clientY;
      const origX = b.x;
      const origY = b.y;
      const w = b.w;
      const h = b.collapsed ? CAPSULE_H : b.h;
      void invoke("boxes_set_interactive_override", { on: true }).catch(() => undefined);
      dragRef.current = { id: b.id, x: origX, y: origY, w, h };
      const onMove = (ev: PointerEvent) => {
        const nx = Math.max(0, origX + (ev.clientX - startX));
        const ny = Math.max(0, origY + (ev.clientY - startY));
        dragRef.current = { id: b.id, x: nx, y: ny, w, h };
        patchBox(b.id, { x: nx, y: ny }, false);
      };
      const onUp = () => {
        window.removeEventListener("pointermove", onMove);
        window.removeEventListener("pointerup", onUp);
        void invoke("boxes_set_interactive_override", { on: false }).catch(() => undefined);
        dragRef.current = null;
        setBoxes((prev) => {
          persist(prev);
          return prev;
        });
      };
      window.addEventListener("pointermove", onMove);
      window.addEventListener("pointerup", onUp);
    },
    [patchBox, persist],
  );

  const beginResize = useCallback(
    (e: React.PointerEvent, b: DesktopBox) => {
      if (e.button !== 0) return;
      e.preventDefault();
      e.stopPropagation();
      const startX = e.clientX;
      const startY = e.clientY;
      const origW = b.w;
      const origH = b.h;
      void invoke("boxes_set_interactive_override", { on: true }).catch(() => undefined);
      const onMove = (ev: PointerEvent) => {
        patchBox(
          b.id,
          {
            w: Math.max(MIN_W, origW + (ev.clientX - startX)),
            h: Math.max(MIN_H, origH + (ev.clientY - startY)),
          },
          false,
        );
      };
      const onUp = () => {
        window.removeEventListener("pointermove", onMove);
        window.removeEventListener("pointerup", onUp);
        void invoke("boxes_set_interactive_override", { on: false }).catch(() => undefined);
        setBoxes((prev) => {
          persist(prev);
          return prev;
        });
      };
      window.addEventListener("pointermove", onMove);
      window.addEventListener("pointerup", onUp);
    },
    [patchBox, persist],
  );

  if (!enabled) return null;

  return (
    <BoxThemeContext.Provider value={theme}>
    <BoxLightContext.Provider value={light === true}>
    <div
      style={{
        position: "absolute",
        inset: 0,
        pointerEvents: "none",
        fontFamily: '"Segoe UI","PingFang SC","Microsoft YaHei",system-ui,sans-serif',
      }}
      onPointerDown={() => {
        setSelected(new Set());
        setCtx(null);
        setRenaming(null);
      }}
    >
      {boxes.map((b) => (
        <BoxView
          key={b.id}
          box={b}
          items={sortItems(filesMap[b.id] || [], b)}
          selected={selected}
          renamingPath={renaming}
          dragOver={dragOver === b.id}
          onMergeRequest={(id) => setMergeTarget(id)}
          onSplitTab={(id, folder) => void splitTab(id, folder)}
          onPatch={patchBox}
          onHeaderPointerDown={(e) => beginMove(e, b)}
          onResizePointerDown={(e) => beginResize(e, b)}
          onNavigate={(dir) => navigate(b, dir)}
          onGoUp={() => {
            const parent = parentOf(b.folder);
            if (parent && parent !== b.folder) navigate(b, parent);
          }}
          onOpenItem={(it) => void invoke("shell_open", { path: it.path }).catch(() => undefined)}
          onSelect={(paths, additive) =>
            setSelected((prev) => {
              if (!additive) return new Set(paths);
              const next = new Set(prev);
              for (const p of paths) {
                if (next.has(p)) next.delete(p);
                else next.add(p);
              }
              return next;
            })
          }
          onContextMenu={setCtx}
          onRenameStart={(path) => setRenaming(path)}
          onRenameCommit={(path, value) => {
            setRenaming(null);
            if (!value.trim()) return;
            void invoke("file_rename", { path, newName: value.trim() })
              .then(() => refreshBox(b.id))
              .catch(() => undefined);
          }}
          onRenameCancel={() => setRenaming(null)}
          onDelete={(paths) => {
            void invoke("files_delete", { paths })
              .then(() => refreshBox(b.id))
              .catch(() => undefined);
            setSelected(new Set());
          }}
          onNewFolder={() => {
            void invoke("folder_create", { parent: b.folder, name: "新建文件夹" })
              .then(() => refreshBox(b.id))
              .catch(() => undefined);
          }}
          onDropFiles={(paths) => moveInto(b, paths)}
          onDragOver={(e) => {
            setDragOver(b.id);
            setDragPos({ x: e.clientX, y: e.clientY });
          }}
          onDragLeave={() => setDragOver((cur) => (cur === b.id ? null : cur))}
          onDragCount={setDragCount}
          onDragPos={setDragPos}
        />
      ))}

      {mergeTarget && (
        <div
          style={{
            position: "fixed",
            inset: 0,
            zIndex: 70,
            display: "flex",
            alignItems: "center",
            justifyContent: "center",
            pointerEvents: "auto",
            background: "rgba(0,0,0,.35)",
          }}
          onPointerDown={() => setMergeTarget(null)}
        >
          <div
            style={{
              background: "rgba(14,20,32,.97)",
              border: "1px solid rgba(255,255,255,.14)",
              borderRadius: 12,
              padding: 10,
              minWidth: 240,
              maxHeight: "60%",
              overflowY: "auto",
            }}
            onPointerDown={(e) => e.stopPropagation()}
          >
            <div style={{ fontSize: 12, opacity: 0.7, marginBottom: 8 }}>
              把哪个盒子合并为标签?
            </div>
            {boxes
              .filter((b) => b.id !== mergeTarget)
              .map((b) => (
                <button
                  key={b.id}
                  onClick={() => void mergeAsTab(mergeTarget, b.id)}
                  style={{
                    display: "block",
                    width: "100%",
                    textAlign: "left",
                    padding: "7px 10px",
                    marginBottom: 4,
                    borderRadius: 8,
                    border: "1px solid rgba(255,255,255,.12)",
                    background: "rgba(255,255,255,.05)",
                    color: "#e8eef7",
                    cursor: "pointer",
                    fontSize: 12,
                  }}
                >
                  {b.title}
                </button>
              ))}
          </div>
        </div>
      )}

      {ctx && (
        <ContextMenu
          state={ctx}
          boxes={boxes}
          close={() => setCtx(null)}
          patchBox={patchBox}
          onChange={refreshBox}
          onRenameRequest={(path) => setRenaming(path)}
          onMergeRequest={(boxId) => setMergeTarget(boxId)}
        />
      )}

      {dragCount > 0 && dragPos && (
        <div
          style={{
            position: "fixed",
            left: dragPos.x + 14,
            top: dragPos.y + 12,
            padding: "3px 10px",
            borderRadius: 999,
            background: "rgba(59,130,246,0.92)",
            color: "#fff",
            fontSize: 11,
            pointerEvents: "none",
            boxShadow: "0 6px 18px rgba(0,0,0,0.4)",
            zIndex: 50,
          }}
        >
          {dragCount > 1 ? `${dragCount} 项` : "移动到盒子"}
        </div>
      )}
    </div>
    </BoxLightContext.Provider>
    </BoxThemeContext.Provider>
  );
}

// ---------------------------------------------------------------------------
// Single box
// ---------------------------------------------------------------------------

type BoxViewProps = {
  box: DesktopBox;
  items: FileItem[];
  selected: Set<string>;
  renamingPath: string | null;
  dragOver: boolean;
  onMergeRequest: (id: string) => void;
  onSplitTab: (id: string, folder: string) => void;
  onPatch: (id: string, patch: Partial<DesktopBox>) => void;
  onHeaderPointerDown: (e: React.PointerEvent) => void;
  onResizePointerDown: (e: React.PointerEvent) => void;
  onNavigate: (dir: string) => void;
  onGoUp: () => void;
  onOpenItem: (it: FileItem) => void;
  onSelect: (paths: string[], additive: boolean) => void;
  onContextMenu: (menu: CtxMenu) => void;
  onRenameStart: (path: string) => void;
  onRenameCommit: (path: string, value: string) => void;
  onRenameCancel: () => void;
  onDelete: (paths: string[]) => void;
  onNewFolder: () => void;
  onDropFiles: (paths: string[]) => void;
  onDragOver: (e: React.DragEvent) => void;
  onDragLeave: () => void;
  onDragCount: (n: number) => void;
  onDragPos: (p: { x: number; y: number }) => void;
};

function BoxView(props: BoxViewProps) {
  const {
    box,
    items,
    selected,
    renamingPath,
    dragOver,
    onMergeRequest,
    onSplitTab,
    onPatch,
    onHeaderPointerDown,
    onResizePointerDown,
    onNavigate,
    onGoUp,
    onOpenItem,
    onSelect,
    onContextMenu,
    onRenameStart,
    onRenameCommit,
    onRenameCancel,
    onNewFolder,
    onDropFiles,
    onDragOver,
    onDragLeave,
    onDragCount,
    onDragPos,
  } = props;
  const accent = accentOf(box);
  const light = useContext(BoxLightContext);
  const theme = useContext(BoxThemeContext);
  const glassAlpha = (v: number) => Math.min(0.98, v * theme.opacity + 0.04);
  const collapsed = box.collapsed;
  // Collapse only shrinks the height — the width stays put so boxes don't
  // jump horizontally when toggled.
  const w = box.w;
  const h = collapsed ? CAPSULE_H : box.h;
  const isIcons = box.layout === "icons";
  const cTitle = light ? "#223354" : "#eef4ff";
  const cSub = light ? "#5a6b8f" : "#cfe0ff";
  const cBody = light ? "#2a3b5e" : "#e6eefc";

  const openPath = (it: FileItem) => {
    if (it.isDir) onNavigate(it.path);
    else onOpenItem(it);
  };

  const itemHandlers = (it: FileItem) => ({
    draggable: true,
    onDragStart: (e: React.DragEvent) => {
      const paths = selected.has(it.path) && selected.size > 1 ? [...selected] : [it.path];
      window.__nexdeskDrag = { paths };
      e.dataTransfer.setData("text/plain", paths.join("\n"));
      e.dataTransfer.effectAllowed = "move";
      onDragCount(paths.length);
    },
    onDragEnd: () => {
      window.__nexdeskDrag = null;
      onDragCount(0);
    },
    onPointerDown: (e: React.PointerEvent) => {
      e.stopPropagation();
      onSelect([it.path], e.ctrlKey || e.shiftKey);
    },
    onDoubleClick: () => openPath(it),
    onContextMenu: (e: React.MouseEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (!selected.has(it.path)) onSelect([it.path], false);
      onContextMenu({
        kind: "item",
        boxId: box.id,
        path: it.path,
        isDir: it.isDir,
        x: e.clientX,
        y: e.clientY,
      });
    },
  });

  const containerStyle: CSSProperties = {
    position: "absolute",
    left: box.x,
    top: box.y,
    width: w,
    height: h,
    borderRadius: 14,
    background: light
      ? `linear-gradient(150deg, rgba(255,255,255,${glassAlpha(0.66)}) 0%, rgba(248,250,253,${glassAlpha(0.54)}) 55%, rgba(238,243,250,${glassAlpha(0.5)}) 100%)`
      : `linear-gradient(150deg, rgba(16,24,38,${glassAlpha(0.58)}) 0%, rgba(12,18,30,${glassAlpha(0.66)}) 50%, rgba(8,14,24,${glassAlpha(0.72)}) 100%)`,
    border: `1px solid ${light ? "rgba(255,255,255,0.65)" : "rgba(255,255,255,0.20)"}`,
    outline: `1px solid ${accent}33`,
    backdropFilter:
      theme.blur > 0 ? `blur(${theme.blur}px) saturate(1.25)` : undefined,
    boxShadow: dragOver
      ? `0 0 0 2px ${accent}, inset 0 1px 0 rgba(255,255,255,0.25), 0 14px 40px rgba(0,0,0,0.45)`
      : "inset 0 1px 0 rgba(255,255,255,0.22), 0 10px 32px rgba(0,0,0,0.35)",
    display: "flex",
    flexDirection: "column",
    overflow: "hidden",
    pointerEvents: "auto",
    userSelect: "none",
    transition:
      "width .3s cubic-bezier(.2,.9,.3,1), height .3s cubic-bezier(.2,.9,.3,1), border-radius .3s cubic-bezier(.2,.9,.3,1), box-shadow .15s ease, background .2s ease",
  };

  if (collapsed) {
    return (
      <div
        style={containerStyle}
        onPointerDown={(e) => {
          e.stopPropagation();
          onHeaderPointerDown(e);
        }}
        onPointerEnter={() => {
          // KuTea-style: resting on a collapsed capsule expands it (300ms
          // dwell so a drive-by cursor doesn't pop everything open).
          const t = window.setTimeout(() => onPatch(box.id, { collapsed: false }), 300);
          const clear = () => window.clearTimeout(t);
          window.addEventListener("pointerdown", clear, { once: true });
        }}
        onDoubleClick={() => onPatch(box.id, { collapsed: false })}
        onContextMenu={(e) => {
          e.preventDefault();
          e.stopPropagation();
          onContextMenu({ kind: "box", boxId: box.id, x: e.clientX, y: e.clientY });
        }}
      >
        <div
          style={{
            display: "flex",
            alignItems: "center",
            gap: 8,
            padding: "0 14px",
            height: CAPSULE_H,
            cursor: "grab",
          }}
        >
          <span
            style={{
              width: 8,
              height: 8,
              borderRadius: 99,
              background: accent,
              boxShadow: `0 0 8px ${accent}`,
              flexShrink: 0,
            }}
          />
          <span
            style={{
              fontSize: 12,
              fontWeight: 600,
              color: cTitle,
              overflow: "hidden",
              textOverflow: "ellipsis",
              whiteSpace: "nowrap",
            }}
          >
            {box.title}
          </span>
          <span style={{ marginLeft: "auto", fontSize: 10, opacity: 0.6, color: cSub }}>
            {items.length}
          </span>
        </div>
      </div>
    );
  }

  const renderName = (it: FileItem, listMode: boolean) => {
    if (renamingPath === it.path) {
      return (
        <RenameInput
          initial={it.name}
          onCommit={(v) => onRenameCommit(it.path, v)}
          onCancel={onRenameCancel}
        />
      );
    }
    return (
      <span
        style={{
          overflow: "hidden",
          textOverflow: "ellipsis",
          whiteSpace: "nowrap",
          pointerEvents: "none",
          // An inline span can't truncate; ellipsis only paints once the box
          // has a bounded width. In the icon grid the cell is a grid item, so it
          // needs `block`+`width:100%` to actually fill (and clip) that fixed
          // track; in list mode the name is a flex child, and a flex item won't
          // shrink below its content without `minWidth:0` — without it a long
          // name pushes the size/type columns off the edge.
          ...(listMode
            ? { display: "inline-block", flex: 1, minWidth: 0 }
            : { display: "block", width: "100%" }),
        }}
      >
        {it.name}
      </span>
    );
  };

  return (
    <div
      style={containerStyle}
      onPointerDown={(e) => e.stopPropagation()}
      onDragOver={(e) => {
        e.preventDefault();
        e.dataTransfer.dropEffect = "move";
        onDragOver(e);
        onDragPos({ x: e.clientX, y: e.clientY });
      }}
      onDragLeave={onDragLeave}
      onDrop={(e) => {
        e.preventDefault();
        onDragLeave();
        onDragCount(0);
        if (window.__nexdeskDrag?.paths?.length) {
          onDropFiles(window.__nexdeskDrag.paths);
          window.__nexdeskDrag = null;
          return;
        }
        // External Explorer drop: the shell already wrote the files; the
        // periodic refresh picks them up — trigger one early.
        onDropFiles([]);
      }}
    >
      {/* Merged tabs row (KuTea labels) */}
      {box.tabs && box.tabs.length > 0 && (
        <div
          style={{
            display: "flex",
            gap: 4,
            flexWrap: "wrap",
            padding: "6px 8px 0",
            flexShrink: 0,
          }}
          onPointerDown={(e) => e.stopPropagation()}
        >
          {box.tabs.map((t) => {
            const active = t.folder === box.folder;
            return (
              <span
                key={t.folder}
                style={{ display: "inline-flex", alignItems: "center", gap: 4 }}
              >
                <button
                  onClick={() => onPatch(box.id, { folder: t.folder })}
                  title={t.folder}
                  style={{
                    padding: "2px 9px",
                    borderRadius: 999,
                    fontSize: 10.5,
                    cursor: "pointer",
                    border: `1px solid ${active ? "rgba(255,255,255,.4)" : "rgba(255,255,255,.14)"}`,
                    background: active ? "rgba(255,255,255,.16)" : "rgba(255,255,255,.05)",
                    color: cTitle,
                  }}
                >
                  {t.title}
                </button>
                <button
                  title="拆分成独立盒子"
                  onClick={() => onSplitTab(box.id, t.folder)}
                  style={{
                    ...titleBtn,
                    width: 18,
                    height: 18,
                    fontSize: 10,
                    opacity: 0.7,
                  }}
                >
                  ⇱
                </button>
              </span>
            );
          })}
        </div>
      )}

      {/* Title bar */}
      <div
        onPointerDown={onHeaderPointerDown}
        onDoubleClick={() => onPatch(box.id, { collapsed: true })}
        onContextMenu={(e) => {
          e.preventDefault();
          e.stopPropagation();
          onContextMenu({ kind: "box", boxId: box.id, x: e.clientX, y: e.clientY });
        }}
        style={{
          display: theme.showTitle ? "flex" : "none",
          height: TITLE_H,
          flexShrink: 0,
          alignItems: "center",
          gap: 8,
          padding: "0 10px",
          cursor: "grab",
          background: `linear-gradient(180deg, ${accent}2e, transparent)`,
          borderBottom: "1px solid rgba(255,255,255,0.08)",
        }}
      >
        <span
          style={{
            width: 8,
            height: 8,
            borderRadius: 99,
            background: accent,
            boxShadow: `0 0 8px ${accent}`,
            flexShrink: 0,
          }}
        />
        <span
          style={{
            fontSize: 12.5,
            fontWeight: 600,
            color: cTitle,
            overflow: "hidden",
            textOverflow: "ellipsis",
            whiteSpace: "nowrap",
          }}
        >
          {box.title}
        </span>
        <span style={{ marginLeft: "auto", fontSize: 10, opacity: 0.55, color: cSub }}>
          {items.length} 项
        </span>
        <button
          title={box.layout === "icons" ? "切换为列表" : "切换为图标"}
          onPointerDown={(e) => e.stopPropagation()}
          onClick={() => onPatch(box.id, { layout: box.layout === "icons" ? "list" : "icons" })}
          style={titleBtn}
        >
          {box.layout === "icons" ? "☰" : "▦"}
        </button>
        <button
          title="折叠成胶囊"
          onPointerDown={(e) => e.stopPropagation()}
          onClick={() => onPatch(box.id, { collapsed: true })}
          style={titleBtn}
        >
          ▢
        </button>
      </div>

      {/* Nav bar */}
      <div
        style={{
          display: theme.showTitle ? "flex" : "none",
          alignItems: "center",
          gap: 4,
          padding: "4px 8px",
          borderBottom: "1px solid rgba(255,255,255,0.06)",
          fontSize: 11,
          color: cSub,
        }}
      >
        <button
          title="上一级"
          onClick={onGoUp}
          style={{ ...navBtn, opacity: 1 }}
        >
          ↑
        </button>
        <span
          style={{
            flex: 1,
            overflow: "hidden",
            textOverflow: "ellipsis",
            whiteSpace: "nowrap",
            opacity: 0.75,
            direction: "rtl",
            textAlign: "left",
          }}
          title={box.folder}
        >
          {box.folder}
        </span>
      </div>

      {/* Body */}
      <div
        className={light ? "scroll-light" : undefined}
        style={{
          flex: 1,
          minHeight: 0,
          overflowY: "auto",
          overflowX: "hidden",
          padding: isIcons ? 8 : "2px 4px",
          display: isIcons ? "grid" : "block",
          gridTemplateColumns: "repeat(auto-fill, minmax(72px, 1fr))",
          gap: isIcons ? 4 : 0,
          alignContent: "start",
        }}
        onPointerDown={(e) => {
          e.stopPropagation();
          onSelect([], false);
        }}
        onContextMenu={(e) => {
          e.preventDefault();
          e.stopPropagation();
          onContextMenu({ kind: "blank", boxId: box.id, x: e.clientX, y: e.clientY });
        }}
      >
        {items.length === 0 && (
          <div
            style={{
              padding: 14,
              fontSize: 11.5,
              opacity: 0.5,
              color: cSub,
              gridColumn: "1 / -1",
            }}
          >
            空文件夹 — 从桌面或资源管理器拖入文件
          </div>
        )}
        {items.map((it) => {
          const isSel = selected.has(it.path);
          const selStyle: CSSProperties = isSel
            ? { background: `${accent}40`, outline: `1px solid ${accent}88` }
            : {};
          if (isIcons) {
            return (
              <div
                key={it.path}
                {...itemHandlers(it)}
                title={it.path}
                style={{
                  textAlign: "center",
                  padding: 6,
                  borderRadius: 8,
                  fontSize: 10.5,
                  color: cBody,
                  cursor: "default",
                  // Grid items default to min-width:auto, which for a nowrap
                  // label is the whole string — that blows the 72px track out
                  // and overlaps neighbours. 0 lets the fixed track win so the
                  // label clips instead.
                  minWidth: 0,
                  ...selStyle,
                }}
              >
                {IMG_EXT.has(extOf(it.name)) && !it.isDir ? (
                  <img
                    // The cached cover is 256px wide; the original can be an 8K
                    // frame. `loading=lazy` keeps a 300-item folder from decoding
                    // everything below the fold the moment the view flips.
                    src={convertFileSrc(it.thumb || it.path)}
                    alt=""
                    loading="lazy"
                    decoding="async"
                    draggable={false}
                    style={{
                      width: 52,
                      height: 38,
                      objectFit: "cover",
                      borderRadius: 6,
                      display: "block",
                      margin: "0 auto 4px",
                      pointerEvents: "none",
                    }}
                  />
                ) : (
                  <div style={{ display: "flex", justifyContent: "center", height: 38, alignItems: "center" }}>
                    <FileIcon name={it.name} isDir={it.isDir} path={it.path} size={28} />
                  </div>
                )}
                {renderName(it, false)}
              </div>
            );
          }
          return (
            <div
              key={it.path}
              {...itemHandlers(it)}
              title={it.path}
              style={{
                display: "flex",
                alignItems: "center",
                gap: 8,
                padding: "4px 8px",
                borderRadius: 6,
                fontSize: 11.5,
                color: cBody,
                cursor: "default",
                ...selStyle,
              }}
            >
              <span style={{ flexShrink: 0, display: "inline-flex", alignItems: "center" }}>
                <FileIcon name={it.name} isDir={it.isDir} path={it.path} size={16} />
              </span>
              {renderName(it, true)}
              <span style={{ fontSize: 10, opacity: 0.5, flexShrink: 0 }}>
                {it.isDir ? "" : formatSize(it.size)}
              </span>
              <span style={{ fontSize: 10, opacity: 0.5, flexShrink: 0, width: 44 }}>
                {typeLabel(it)}
              </span>
            </div>
          );
        })}
      </div>

      {/* Resize handle */}
      <div
        onPointerDown={onResizePointerDown}
        style={{
          position: "absolute",
          right: 0,
          bottom: 0,
          width: 18,
          height: 18,
          cursor: "nwse-resize",
          pointerEvents: "auto",
        }}
      >
        <svg width="18" height="18" viewBox="0 0 18 18">
          <path
            d="M16 8 L8 16 M16 12 L12 16"
            stroke="rgba(255,255,255,0.45)"
            strokeWidth="1.6"
            strokeLinecap="round"
          />
        </svg>
      </div>
    </div>
  );
}

function RenameInput(props: {
  initial: string;
  onCommit: (v: string) => void;
  onCancel: () => void;
}) {
  const { initial, onCommit, onCancel } = props;
  const [value, setValue] = useState(initial);
  const ref = useRef<HTMLInputElement | null>(null);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.focus();
    const dot = initial.lastIndexOf(".");
    el.setSelectionRange(0, dot > 0 ? dot : initial.length);
  }, [initial]);
  return (
    <input
      ref={ref}
      value={value}
      onChange={(e) => setValue(e.target.value)}
      onPointerDown={(e) => e.stopPropagation()}
      onDoubleClick={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === "Enter") onCommit(value.trim() || initial);
        if (e.key === "Escape") onCancel();
      }}
      onBlur={() => onCommit(value.trim() || initial)}
      style={{
        width: "100%",
        fontSize: 10.5,
        padding: "1px 4px",
        borderRadius: 4,
        border: "1px solid rgba(59,130,246,0.85)",
        background: "rgba(0,0,0,0.55)",
        color: "#eef4ff",
        outline: "none",
      }}
    />
  );
}

// ---------------------------------------------------------------------------
// Context menu
// ---------------------------------------------------------------------------

function ContextMenu(props: {
  state: NonNullable<CtxMenu>;
  boxes: DesktopBox[];
  close: () => void;
  patchBox: (id: string, patch: Partial<DesktopBox>) => void;
  onChange: (boxId: string) => void;
  onRenameRequest: (path: string) => void;
  onMergeRequest: (boxId: string) => void;
}) {
  const { state, boxes, close, patchBox, onChange, onRenameRequest, onMergeRequest } = props;
  const box = boxes.find((b) => b.id === state.boxId);

  const item = (label: string, onClick: () => void): ReactNode => (
    <button
      key={label}
      onClick={() => {
        onClick();
        close();
      }}
      style={ctxBtn}
      onPointerEnter={(e) => (e.currentTarget.style.background = "rgba(255,255,255,0.1)")}
      onPointerLeave={(e) => (e.currentTarget.style.background = "transparent")}
    >
      {label}
    </button>
  );
  const sep = (
    <div key="sep" style={{ height: 1, background: "rgba(255,255,255,0.12)", margin: "4px 2px" }} />
  );

  if (!box) return null;
  const dir = box.folder;

  const rows: ReactNode[] = [];
  if (state.kind === "box") {
    rows.push(
      item("📂 打开文件夹", () => void invoke("shell_open", { path: dir }).catch(() => undefined)),
      item("⧉ 合并其他盒子为标签…", () => onMergeRequest(box.id)),
      sep,
      item("▦ 图标视图", () => patchBox(box.id, { layout: "icons" })),
      item("☰ 列表视图", () => patchBox(box.id, { layout: "list" })),
      sep,
      item("🔤 按名称", () => patchBox(box.id, { sortBy: "name", sortAsc: true })),
      item("🏷 按类型", () => patchBox(box.id, { sortBy: "type", sortAsc: true })),
      item("📏 按大小", () => patchBox(box.id, { sortBy: "size", sortAsc: false })),
      item("🕐 按时间", () => patchBox(box.id, { sortBy: "modified", sortAsc: false })),
      item(box.sortAsc ? "↓ 切换为降序" : "↑ 切换为升序", () =>
        patchBox(box.id, { sortAsc: !box.sortAsc }),
      ),
      sep,
      item("📁 新建文件夹", () => {
        void invoke("folder_create", { parent: dir, name: "新建文件夹" })
          .then(() => onChange(box.id))
          .catch(() => undefined);
      }),
      item("✏️ 重命名盒子…", () => {
        const t = window.prompt("盒子名称", box.title);
        if (t && t.trim()) patchBox(box.id, { title: t.trim() });
      }),
      item("🎨 换个强调色", () => {
        const colors = ["#3b82f6", "#8b5cf6", "#22c55e", "#f59e0b", "#ef4444", "#06b6d4"];
        const idx = colors.indexOf(accentOf(box));
        patchBox(box.id, { accent: colors[(idx + 1) % colors.length] });
      }),
      item("🗑 删除盒子", () => {
        void invoke<{ boxes: DesktopBox[] }>("boxes_get")
          .then((r) => {
            const next = (r.boxes || []).filter((b) => b.id !== box.id);
            return invoke("boxes_save", { boxes: { boxes: next, layerEnabled: true } });
          })
          .catch(() => undefined);
      }),
    );
  } else if (state.kind === "item") {
    const p = state.path;
    rows.push(
      item(state.isDir ? "📂 进入" : "🚀 打开", () => {
        if (state.isDir) {
          patchBox(box.id, { folder: p });
        } else {
          void invoke("shell_open", { path: p }).catch(() => undefined);
        }
      }),
      item("🧭 在资源管理器中显示", () =>
        void invoke("shell_reveal", { path: p }).catch(() => undefined),
      ),
      sep,
      item("✏️ 重命名", () => onRenameRequest(p)),
      item("🗑 删除", () => {
        void invoke("files_delete", { paths: [p] })
          .then(() => onChange(box.id))
          .catch(() => undefined);
      }),
    );
  } else {
    rows.push(
      item("📁 新建文件夹", () => {
        void invoke("folder_create", { parent: dir, name: "新建文件夹" })
          .then(() => onChange(box.id))
          .catch(() => undefined);
      }),
      item("🔄 刷新", () => onChange(box.id)),
      item("📂 打开文件夹", () => void invoke("shell_open", { path: dir }).catch(() => undefined)),
    );
  }

  return (
    <div
      style={{
        position: "fixed",
        left: Math.min(state.x, window.innerWidth - 230),
        top: Math.min(state.y, window.innerHeight - 400),
        zIndex: 60,
        background: "rgba(14,20,32,0.97)",
        border: "1px solid rgba(255,255,255,0.14)",
        borderRadius: 10,
        padding: 6,
        minWidth: 216,
        boxShadow: "0 14px 38px rgba(0,0,0,0.55)",
        pointerEvents: "auto",
        display: "flex",
        flexDirection: "column",
      }}
      onPointerDown={(e) => e.stopPropagation()}
      onContextMenu={(e) => e.preventDefault()}
    >
      {rows}
    </div>
  );
}

const titleBtn: CSSProperties = {
  border: "none",
  background: "rgba(255,255,255,0.08)",
  color: "#e8eef7",
  width: 22,
  height: 22,
  borderRadius: 6,
  cursor: "pointer",
  fontSize: 12,
  lineHeight: 1,
  flexShrink: 0,
};

const navBtn: CSSProperties = {
  border: "1px solid rgba(255,255,255,0.12)",
  background: "rgba(255,255,255,0.06)",
  color: "#e8eef7",
  width: 22,
  height: 20,
  borderRadius: 6,
  cursor: "pointer",
  fontSize: 12,
  lineHeight: 1,
  flexShrink: 0,
};

const ctxBtn: CSSProperties = {
  display: "block",
  width: "100%",
  textAlign: "left",
  border: "none",
  background: "transparent",
  color: "#e8eef7",
  padding: "6px 10px",
  borderRadius: 6,
  cursor: "pointer",
  fontSize: 12,
  whiteSpace: "nowrap",
};
