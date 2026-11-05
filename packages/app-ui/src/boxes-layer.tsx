// Interactive desktop boxes layer — rendered inside the wallpaper window.
// Hit-test rects are reported to Rust; only box surfaces capture the mouse.
import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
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
  matchesFilter,
  parentOf,
  sameBox,
  sortItems,
  stepIconSize,
  type BoxTheme,
  type CtxMenu,
  type DesktopBox,
  type FileItem,
  type Rect,
} from "./boxes/model";
import { BoxView } from "./boxes/BoxView";
import { ContextMenu } from "./boxes/BoxContextMenu";

export type { DesktopBox, FileItem } from "./boxes/model";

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
      // A sub-classified box only shows its own family; the filter is applied
      // here rather than in Rust so toggling it needs no round trip.
      const items = (r.items || []).filter((it) => matchesFilter(it, box.filter));
      setFilesMap((prev) => ({ ...prev, [box.id]: items.slice(0, 300) }));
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

  // Popups (context menu, tab picker) are anchored at the cursor and reach
  // outside every box rect, so the Rust hit test would hand those pixels to
  // the desktop and the menu would be visible but dead. While one is open the
  // whole layer stays interactive; the root pointer-down below dismisses it,
  // which is exactly what a modal menu should do.
  const menuOpen = ctx !== null || mergeTarget !== null;
  useEffect(() => {
    void invoke("boxes_set_menu_open", { on: menuOpen }).catch(() => undefined);
  }, [menuOpen]);
  useEffect(
    () => () => {
      void invoke("boxes_set_menu_open", { on: false }).catch(() => undefined);
    },
    [],
  );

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
          onIconScale={(dir) => patchBox(b.id, { iconSize: stepIconSize(b.iconSize, dir) })}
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
          theme={theme}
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
