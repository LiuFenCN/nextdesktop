// Interactive desktop boxes layer — rendered inside the wallpaper window.
// Hit-test rects are reported to Rust; only box surfaces capture the mouse.
import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { LogicalSize } from "@tauri-apps/api/dpi";
import { listen } from "@tauri-apps/api/event";
import type React from "react";
import {
  BoxLightContext,
  BoxThemeContext,
  CAPSULE_H,
  DEFAULT_THEME,
  MIN_H,
  MIN_W,
  SAVE_DEBOUNCE,
  parentOf,
  sameBox,
  stepIconSize,
  type BoxFilter,
  type BoxTheme,
  type CtxMenu,
  type DesktopBox,
  type FileItem,
  type Rect,
} from "./boxes/model";
import { BoxView } from "./boxes/BoxView";
import { ContextMenu } from "./boxes/BoxContextMenu";

export type { DesktopBox, FileItem } from "./boxes/model";

// Stable empty reference: a box with no rows loaded yet must not get a fresh
// [] every render, or memo(BoxView) would re-render it on every drag frame.
const EMPTY_FILES: FileItem[] = [];

export function BoxesLayer({
  enabled,
  light,
  only,
  surface = true,
}: {
  enabled: boolean;
  light?: boolean;
  /** Paint one box only, inside its own per-box window (`box.html?id=…`). */
  only?: string;
  /**
   * `true` = the old full-screen layer that reports hit-test rects to Rust.
   * `false` = this page *is* one box's window: the rect is the window, so
   * nothing is reported and moves/resizes go through the native window.
   */
  surface?: boolean;
}) {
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
  // The box currently being moved/resized. Drives `live` (no size transition)
  // and is the only box whose geometry changes per frame.
  const [interactId, setInteractId] = useState<string | null>(null);
  // True while a tab is being dragged: reveals a full-screen drop catcher so a
  // tab released on empty desktop splits out into its own box.
  const [tabDragging, setTabDragging] = useState(false);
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
      // Cache the WHOLE folder, not one family: a type-split box switches its
      // filter per tab, and re-listing the disk on every tab click was slow and
      // needless. BoxView filters this cached list in memory (instant tabs).
      setFilesMap((prev) => ({ ...prev, [box.id]: (r.items || []).slice(0, 600) }));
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
    const un = w.listen("nextdesktop://boxes-refresh", () => {
      void load().then((list) => {
        for (const b of list) void refreshFiles(b);
      });
    });
    return () => {
      void un.then((fn) => fn());
    };
  }, [enabled, load, refreshFiles]);

  // Covers arrive in batches from the backfill thread. Patch them into the rows
  // we already hold — re-listing the folder per batch would walk the disk again
  // for eight pictures, and the only thing that changed is one string per row.
  useEffect(() => {
    const un = listen<{ src: string; thumb: string }[]>("thumbs://ready", (e) => {
      const byPath = new Map(e.payload.map((r) => [r.src, r.thumb]));
      setFilesMap((prev) => {
        let touched = false;
        const next: Record<string, FileItem[]> = {};
        for (const [id, items] of Object.entries(prev)) {
          next[id] = items.map((it) => {
            const cover = byPath.get(it.path);
            if (!cover || it.thumb) return it;
            touched = true;
            return { ...it, thumb: cover };
          });
        }
        return touched ? next : prev;
      });
    });
    return () => {
      void un.then((fn) => fn());
    };
  }, []);

  const persistNow = useCallback((next: DesktopBox[]) => {
    if (saveTimer.current) window.clearTimeout(saveTimer.current);
    saveTimer.current = null;
    void invoke("boxes_save", { boxes: { boxes: next, layerEnabled: true } }).catch(
      () => undefined,
    );
  }, []);

  const patchBox = useCallback(
    (id: string, patch: Partial<DesktopBox>, save = true) => {
      setBoxes((prev) => {
        const next = prev.map((b) => (b.id === id ? { ...b, ...patch } : b));
        if (save) {
          // A collapse/expand changes the window's frame right away; waiting on
          // the 300ms geometry debounce made the panel animate first and the
          // native window jump a beat later (the WebView2 surface realloc hitch).
          if ("collapsed" in patch) persistNow(next);
          else persist(next);
        }
        return next;
      });
    },
    [persist, persistNow],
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
              prev.showTitle === next.showTitle &&
              prev.autoCollapse === next.autoCollapse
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

  // The native resize ghost only persists the geometry; the window itself is
  // resized here, from the page. Doing it from Rust left WebView2 painting at
  // its old surface size, so the box came back half drawn.
  useEffect(() => {
    if (surface) return;
    const own = getCurrentWebviewWindow().label.startsWith("box-")
      ? getCurrentWebviewWindow().label.slice(4)
      : "";
    const un = listen<{ id: string; w: number; h: number }>("boxes://resized", (ev) => {
      const p = ev.payload;
      if (!p || p.id !== own) return;
      void getCurrentWindow()
        .setSize(new LogicalSize(p.w, p.h))
        .catch(() => undefined);
      patchBox(p.id, { w: p.w, h: p.h }, false);
    });
    return () => {
      void un.then((f) => f());
    };
  }, [surface, patchBox]);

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
    if (!surface) return;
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
      window.__nextdesktopBoxRects = rects;
      void invoke("boxes_report_rects", { rects }).catch(() => undefined);
    }, 120);
  }, [boxes, enabled, surface]);

  // Popups (context menu, tab picker) are anchored at the cursor and reach
  // outside every box rect, so the Rust hit test would hand those pixels to
  // the desktop and the menu would be visible but dead. While one is open the
  // whole layer stays interactive; the root pointer-down below dismisses it,
  // which is exactly what a modal menu should do.
  const menuOpen = ctx !== null || mergeTarget !== null;
  useEffect(() => {
    if (!surface) return;
    void invoke("boxes_set_menu_open", { on: menuOpen }).catch(() => undefined);
  }, [menuOpen, surface]);
  useEffect(() => {
    if (!surface) return;
    return () => {
      void invoke("boxes_set_menu_open", { on: false }).catch(() => undefined);
    };
  }, [surface]);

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

  const splitTab = useCallback(async (id: string, folder: string, filter: string) => {
    try {
      await invoke("box_split_tab", { id, folder, filter });
    } catch {
      /* ignore */
    }
  }, []);

  // Reorder tabs inside one box (drag a tab onto a sibling). Pure view change:
  // nothing on disk moves, so it is a local patch + debounced save.
  const reorderTab = useCallback(
    (id: string, from: number, to: number) => {
      setBoxes((prev) => {
        const next = prev.map((b) => {
          if (b.id !== id || !b.tabs) return b;
          if (from === to || from < 0 || to < 0 || from >= b.tabs.length || to >= b.tabs.length)
            return b;
          const tabs = [...b.tabs];
          const [moved] = tabs.splice(from, 1);
          tabs.splice(to, 0, moved);
          return { ...b, tabs };
        });
        persist(next);
        return next;
      });
    },
    [persist],
  );

  // Merge a tab dragged from one box into another: the source loses the tab
  // (falling back to its first remaining tab if it was the active view), the
  // target gains it. A target with no tabs yet gets one for its own current
  // view first, so the strip always represents what the box is showing.
  const moveTabToBox = useCallback(
    (targetId: string, sourceId: string, folder: string, filter: string) => {
      if (targetId === sourceId) return;
      const f = filter as BoxFilter;
      setBoxes((prev) => {
        const src = prev.find((b) => b.id === sourceId);
        const tab = src?.tabs?.find((t) => t.folder === folder && (t.filter || "") === f);
        if (!tab) return prev;
        const next = prev.map((b) => {
          if (b.id === sourceId) {
            const tabs = (b.tabs || []).filter(
              (t) => !(t.folder === folder && (t.filter || "") === f),
            );
            const wasActive = b.folder === folder && (b.filter || "") === f;
            if (tabs.length === 0) {
              return { ...b, tabs: undefined, ...(wasActive ? { filter: "" as BoxFilter } : {}) };
            }
            if (wasActive) {
              const first = tabs[0];
              return { ...b, tabs, folder: first.folder, filter: (first.filter || "") as BoxFilter };
            }
            return { ...b, tabs };
          }
          if (b.id === targetId) {
            const tabs = [...(b.tabs || [])];
            if (tabs.length === 0) {
              tabs.push({ title: b.title, folder: b.folder, filter: b.filter || "" });
            }
            if (!tabs.some((t) => t.folder === folder && (t.filter || "") === f)) {
              tabs.push({ title: tab.title, folder, filter: f });
            }
            return { ...b, tabs };
          }
          return b;
        });
        persist(next);
        return next;
      });
    },
    [persist],
  );

  const beginMove = useCallback(
    (e: React.PointerEvent, b: DesktopBox) => {
      void invoke("probe_note", { msg: `move-down surface=${surface} id=${b.id}` }).catch(() => undefined);
      if (e.button !== 0) return;
      if (b.locked) return;
      if (!surface) {
        // Per-box window: the window *is* the box, so a drag moves the window
        // and the position comes back through `onMoved`, not pointer deltas.
        // `startDragging()` cannot do it — the window is `WS_EX_NOACTIVATE` and
        // Windows refuses to run the caption move loop for one of those, so the
        // native command walks the window itself under the held button.
        void invoke("drag_native").catch(() => undefined);
        return;
      }
      e.preventDefault();
      e.stopPropagation();
      const startX = e.clientX;
      const startY = e.clientY;
      const origX = b.x;
      const origY = b.y;
      const w = b.w;
      const h = b.collapsed ? CAPSULE_H : b.h;
      setInteractId(b.id);
      void invoke("boxes_set_interactive_override", { on: true }).catch(() => undefined);
      dragRef.current = { id: b.id, x: origX, y: origY, w, h };
      // Coalesce pointermove (can fire >120Hz) into one patch per animation
      // frame; the final pointerup position is flushed synchronously so the box
      // lands exactly under the cursor.
      let raf = 0;
      let mx = startX;
      let my = startY;
      const flush = () => {
        raf = 0;
        const nx = Math.max(0, origX + (mx - startX));
        const ny = Math.max(0, origY + (my - startY));
        dragRef.current = { id: b.id, x: nx, y: ny, w, h };
        patchBox(b.id, { x: nx, y: ny }, false);
      };
      const onMove = (ev: PointerEvent) => {
        mx = ev.clientX;
        my = ev.clientY;
        if (!raf) raf = requestAnimationFrame(flush);
      };
      const onUp = (ev: PointerEvent) => {
        window.removeEventListener("pointermove", onMove);
        window.removeEventListener("pointerup", onUp);
        if (raf) cancelAnimationFrame(raf);
        mx = ev.clientX;
        my = ev.clientY;
        flush();
        setInteractId(null);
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
    [patchBox, persist, surface],
  );

  const beginResize = useCallback(
    (e: React.PointerEvent, b: DesktopBox) => {
      void invoke("probe_note", { msg: `resize-down surface=${surface} id=${b.id}` }).catch(() => undefined);
      if (e.button !== 0) return;
      if (b.locked) return;
      if (!surface) {
        // Native resize loop in Rust (same as the widget layer): the HWND is
        // resized directly on a Rust thread, so WebView2 relayouts through its
        // own WM_SIZE path and repaints the whole plate. A JS pointermove →
        // setSize loop paid an IPC round trip per frame and froze the window.
        e.preventDefault();
        e.stopPropagation();
        invoke("box_resize_native")
          .then(() => void invoke("probe_note", { msg: "box resize ok" }).catch(() => undefined))
          .catch((err) =>
            void invoke("probe_note", { msg: `box resize err: ${String(err)}` }).catch(() => undefined),
          );
        return;
      }
      e.preventDefault();
      e.stopPropagation();
      const startX = e.clientX;
      const startY = e.clientY;
      const origW = b.w;
      const origH = b.h;
      setInteractId(b.id);
      void invoke("boxes_set_interactive_override", { on: true }).catch(() => undefined);
      let raf = 0;
      let mx = startX;
      let my = startY;
      const flush = () => {
        raf = 0;
        patchBox(
          b.id,
          {
            w: Math.max(MIN_W, origW + (mx - startX)),
            h: Math.max(MIN_H, origH + (my - startY)),
          },
          false,
        );
      };
      const onMove = (ev: PointerEvent) => {
        mx = ev.clientX;
        my = ev.clientY;
        if (!raf) raf = requestAnimationFrame(flush);
      };
      const onUp = (ev: PointerEvent) => {
        window.removeEventListener("pointermove", onMove);
        window.removeEventListener("pointerup", onUp);
        if (raf) cancelAnimationFrame(raf);
        mx = ev.clientX;
        my = ev.clientY;
        flush();
        setInteractId(null);
        void invoke("boxes_set_interactive_override", { on: false }).catch(() => undefined);
        setBoxes((prev) => {
          persist(prev);
          return prev;
        });
      };
      window.addEventListener("pointermove", onMove);
      window.addEventListener("pointerup", onUp);
    },
    [patchBox, persist, surface],
  );

  // Keep the newest box list reachable from the window listeners without
  // re-subscribing on every save echo.
  const boxesRef = useRef<DesktopBox[]>([]);
  useEffect(() => {
    boxesRef.current = boxes;
  }, [boxes]);

  // Per-box window: a native drag/resize leaves the page, so the geometry
  // arrives as window events. Skip writes that match the config we already
  // hold — `box_windows::sync` resizes the window from Rust and would otherwise
  // bounce a save back every time the two round-trips touched.
  useEffect(() => {
    if (surface || !only) return;
    const win = getCurrentWindow();
    let moveTimer: number | null = null;
    let sizeTimer: number | null = null;
    let unMove: (() => void) | null = null;
    let unSize: (() => void) | null = null;

    void win
      .onMoved(({ payload }) => {
        if (moveTimer) window.clearTimeout(moveTimer);
        moveTimer = window.setTimeout(() => {
          void win
            .scaleFactor()
            .then((scale) => {
              const b = boxesRef.current.find((x) => x.id === only);
              const x = Math.round(payload.x / scale);
              const y = Math.round(payload.y / scale);
              if (b && Math.abs(b.x - x) < 2 && Math.abs(b.y - y) < 2) return;
              // Keep the local panel on the same spot as the HWND: without this
              // the panel kept the pre-drag x/y until the next reload, and the
              // first collapse (which re-syncs from config) jumped the box a
              // few pixels.
              patchBox(only, { x, y }, false);
              void invoke("box_move", { id: only, x, y }).catch(() => undefined);
            })
            .catch(() => undefined);
        }, 260);
      })
      .then((f) => {
        unMove = f;
      });

    void win
      .onResized(({ payload }) => {
        // Local panel follows the HWND size immediately — the debounce below
        // only guards the Rust save. Waiting for that 300ms timer before
        // patching state made the released box sit small for a beat.
        void win
          .scaleFactor()
          .then((scale) => {
            const w = Math.round(payload.width / scale);
            const h = Math.round(payload.height / scale);
            const b0 = boxesRef.current.find((x) => x.id === only);
            // Collapsed capsule reports its own height; saving it back would
            // overwrite the expanded height, so re-expanding came back short.
            patchBox(only, b0 && b0.collapsed ? { w } : { w, h }, false);
          })
          .catch(() => undefined);
        if (sizeTimer) window.clearTimeout(sizeTimer);
        sizeTimer = window.setTimeout(() => {
          void win
            .scaleFactor()
            .then((scale) => {
              const b = boxesRef.current.find((x) => x.id === only);
              const w = Math.round(payload.width / scale);
              const h = Math.round(payload.height / scale);
              if (b && (!b.collapsed && Math.abs(b.w - w) < 2 && Math.abs(b.h - h) < 2)) return;
              void invoke("box_resize", { id: only, w, h }).catch(() => undefined);
            })
            .catch(() => undefined);
        }, 300);
      })
      .then((f) => {
        unSize = f;
      });

    return () => {
      if (moveTimer) window.clearTimeout(moveTimer);
      if (sizeTimer) window.clearTimeout(sizeTimer);
      unMove?.();
      unSize?.();
    };
  }, [surface, only, patchBox]);

  if (!enabled) return null;

  const painted = only ? boxes.filter((b) => b.id === only) : boxes;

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
      onDragStart={() => {
        // The tab's own onDragStart (target phase) already set this before the
        // event bubbles here. File drags leave it null and keep old behaviour.
        if (window.__nextdesktopTabDrag) {
          setTabDragging(true);
          void invoke("boxes_set_interactive_override", { on: true }).catch(() => undefined);
        }
      }}
      onDragEnd={() => {
        window.__nextdesktopTabDrag = null;
        setTabDragging((was) => {
          if (was) {
            void invoke("boxes_set_interactive_override", { on: false }).catch(() => undefined);
          }
          return false;
        });
      }}
    >
      {/* Drag-out catcher: only present while a tab is in flight. Sits under the
          boxes (rendered first), so a tab released on empty desktop splits out
          into its own box, while a release on a box merges/reorders instead. */}
      {tabDragging && (
        <div
          style={{ position: "absolute", inset: 0, pointerEvents: "auto" }}
          onDragOver={(e) => {
            if (!window.__nextdesktopTabDrag) return;
            e.preventDefault();
            e.dataTransfer.dropEffect = "move";
          }}
          onDrop={(e) => {
            const src = window.__nextdesktopTabDrag;
            if (!src) return;
            e.preventDefault();
            void splitTab(src.boxId, src.folder, src.filter);
          }}
        />
      )}
      {painted.map((b) => {
        // Inside its own window the box's config x/y are meaningless: the
        // window *is* the rect, so the panel paints from (0,0).
        const shown = surface ? b : { ...b, x: 0, y: 0 };
        return (
        <BoxView
          key={b.id}
          box={shown}
          plate={!surface}
          files={filesMap[b.id] || EMPTY_FILES}
          live={interactId === b.id}
          selected={selected}
          renamingPath={renaming}
          dragOver={dragOver === b.id}
          onMergeRequest={(id) => setMergeTarget(id)}
          onSplitTab={(id, folder, filter) => void splitTab(id, folder, filter)}
          onReorderTab={reorderTab}
          onMergeTab={moveTabToBox}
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
          onRenameStart={(path) => {
            setRenaming(path);
            // In its own window the box is `WS_EX_NOACTIVATE`, so an inline
            // input would never see a keystroke. Borrow the keyboard for the
            // edit and hand it straight back (the window is lowered again).
            if (!surface) {
              void invoke("box_editing", { id: b.id, on: true }).catch(() => undefined);
            }
          }}
          onRenameCommit={(path, value) => {
            setRenaming(null);
            if (!surface) {
              void invoke("box_editing", { id: b.id, on: false }).catch(() => undefined);
            }
            if (!value.trim()) return;
            void invoke("file_rename", { path, newName: value.trim() })
              .then(() => refreshBox(b.id))
              .catch(() => undefined);
          }}
          onRenameCancel={() => {
            setRenaming(null);
            if (!surface) {
              void invoke("box_editing", { id: b.id, on: false }).catch(() => undefined);
            }
          }}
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
          onIconScale={(dir) => patchBox(b.id, { iconSize: stepIconSize(b.iconSize, dir) })}
          onDragOver={(e) => {
            setDragOver(b.id);
            setDragPos({ x: e.clientX, y: e.clientY });
          }}
          onDragLeave={() => setDragOver((cur) => (cur === b.id ? null : cur))}
          onDragCount={setDragCount}
          onDragPos={setDragPos}
        />
        );
      })}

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
              border: "1px solid rgba(var(--fg-rgb),.14)",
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
                    border: "1px solid rgba(var(--fg-rgb),.12)",
                    background: "rgba(var(--fg-rgb),.05)",
                    color: "var(--fg)",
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
          theme={theme}
          close={() => setCtx(null)}
          patchBox={patchBox}
          onChange={refreshBox}
          onRenameRequest={(path) => {
            setCtx(null);
            setRenaming(path);
            if (!surface && ctx && "boxId" in ctx) {
              void invoke("box_editing", { id: ctx.boxId, on: true }).catch(() => undefined);
            }
          }}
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
            background: "rgba(var(--accent-rgb), 0.92)",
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
