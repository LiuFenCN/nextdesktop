import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { CSSProperties, ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  FILTER_LABEL,
  ICON_SIZE_LABEL,
  accentOf,
  filterOf,
  iconSizeOf,
  nextIconSize,
  type BoxFilter,
  type BoxTheme,
  type CtxMenu,
  type DesktopBox,
  type FileItem,
} from "./model";

// ---------------------------------------------------------------------------
// Context menu
//
// This is a popup *inside* the wallpaper window, so it gets the exact same
// liquid-glass treatment as the desktop boxes (`nx-glass` + the box theme's
// opacity/blur). It used to be a flat `rgba(14,20,32,.97)` slab, which read as
// a different material sitting on top of the boxes.
//
// Two behaviours matter as much as the paint:
//  * the menu is positioned by measurement, so it flips above the cursor and
//    clamps to the viewport instead of being cut off at the bottom edge;
//  * while it is open the whole layer stays interactive (see
//    `boxes-layer.tsx`), because a menu at the cursor almost always extends
//    past its box and those pixels used to fall straight through to the
//    desktop — visible but unclickable.
// ---------------------------------------------------------------------------

export function ContextMenu(props: {
  state: NonNullable<CtxMenu>;
  boxes: DesktopBox[];
  theme: BoxTheme;
  close: () => void;
  patchBox: (id: string, patch: Partial<DesktopBox>) => void;
  onChange: (boxId: string) => void;
  onRenameRequest: (path: string) => void;
  onMergeRequest: (boxId: string) => void;
}) {
  const { state, boxes, theme, close, patchBox, onChange, onRenameRequest, onMergeRequest } =
    props;
  const box = boxes.find((b) => b.id === state.boxId);
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{ left: number; top: number; fromBottom: boolean }>({
    left: state.x,
    top: state.y,
    fromBottom: false,
  });

  // Measure after mount, then place. `offsetWidth/Height` rather than
  // `getBoundingClientRect`: the arrival animation starts at `scale(.962)`, so
  // a rect read would report a menu 4% smaller than it ends up and the clamp
  // would be off by that much.
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const width = el.offsetWidth;
    const height = el.offsetHeight;
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    const pad = 6;
    const left = Math.max(pad, Math.min(state.x, vw - width - pad));
    let top = state.y;
    let fromBottom = false;
    if (top + height > vh - pad) {
      // Flip above the cursor like a native menu; if it still does not fit,
      // clamp to the viewport (`.nx-menu` scrolls past `100vh`).
      top = state.y - height;
      fromBottom = true;
      if (top < pad) {
        top = pad;
        fromBottom = false;
      }
    }
    setPos({ left, top, fromBottom });
  }, [state.x, state.y, state.kind]);

  // Dismiss on any click that is not on the menu. Capture phase, because the
  // box under the cursor stops propagation in its own pointer-down handler —
  // bubbling would never see it and the menu would stay open over the layer.
  useEffect(() => {
    const onDown = (e: PointerEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) close();
    };
    window.addEventListener("pointerdown", onDown, true);
    return () => window.removeEventListener("pointerdown", onDown, true);
  }, [close]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        close();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [close]);

  const item = (
    icon: string,
    label: string,
    onClick: () => void,
    danger = false,
  ): ReactNode => (
    <button
      key={`${icon}${label}`}
      type="button"
      className={danger ? "nx-menu__item nx-menu__item--danger" : "nx-menu__item"}
      onClick={() => {
        onClick();
        close();
      }}
    >
      <span aria-hidden="true" style={{ width: 16, textAlign: "center", opacity: 0.9 }}>
        {icon}
      </span>
      <span style={{ flex: 1, minWidth: 0 }}>{label}</span>
    </button>
  );
  const sep = (key: string) => <div key={key} className="nx-menu__sep" />;

  if (!box) return null;
  const dir = box.folder;

  const rows: ReactNode[] = [];
  if (state.kind === "box") {
    rows.push(
      item("📂", "打开文件夹", () => void invoke("shell_open", { path: dir }).catch(() => undefined)),
      item("⧉", "合并其他盒子为标签…", () => onMergeRequest(box.id)),
      sep("s1"),
      item("▦", "图标视图", () => patchBox(box.id, { layout: "icons" })),
      item("☰", "列表视图", () => patchBox(box.id, { layout: "list" })),
      // The gesture is the fast way in; the row is here so it is discoverable.
      item(
        "🔍",
        `图标大小:${ICON_SIZE_LABEL[iconSizeOf(box)] ?? iconSizeOf(box)} · Ctrl+滚轮`,
        () => patchBox(box.id, { iconSize: nextIconSize(box.iconSize) }),
      ),
      sep("s2"),
      item("🔤", "按名称", () => patchBox(box.id, { sortBy: "name", sortAsc: true })),
      item("🏷", "按类型", () => patchBox(box.id, { sortBy: "type", sortAsc: true })),
      item("📏", "按大小", () => patchBox(box.id, { sortBy: "size", sortAsc: false })),
      item("🕐", "按时间", () => patchBox(box.id, { sortBy: "modified", sortAsc: false })),
      item(box.sortAsc ? "↓" : "↑", box.sortAsc ? "切换为降序" : "切换为升序", () =>
        patchBox(box.id, { sortAsc: !box.sortAsc }),
      ),
      sep("s3"),
      item("📁", "新建文件夹", () => {
        void invoke("folder_create", { parent: dir, name: "新建文件夹" })
          .then(() => onChange(box.id))
          .catch(() => undefined);
      }),
      item("✏️", "重命名盒子…", () => {
        const t = window.prompt("盒子名称", box.title);
        if (t && t.trim()) patchBox(box.id, { title: t.trim() });
      }),
      item("🗂", "按文件类型拆分子盒子", () => {
        // One child box per family present in this folder, each carrying a
        // `filter` so it only lists that family. Nothing is moved on disk: the
        // children are views over the same folder.
        void (async () => {
          const r = await invoke<{ items: FileItem[] }>("folder_list", { path: dir });
          const counts = new Map<string, number>();
          for (const it of r.items || []) {
            const k = filterOf(it);
            counts.set(k, (counts.get(k) ?? 0) + 1);
          }
          const order: Exclude<BoxFilter, "">[] = [
            "folder",
            "image",
            "video",
            "doc",
            "audio",
            "archive",
            "exe",
          ];
          const cur = await invoke<{ boxes: DesktopBox[] }>("boxes_get");
          const next = [...(cur.boxes || [])];
          let placed = 0;
          for (const kind of order) {
            const n = counts.get(kind) ?? 0;
            if (!n) continue;
            next.push({
              id: `box-${Date.now()}-${kind}`,
              title: `${box.title} · ${FILTER_LABEL[kind]}`,
              folder: box.folder,
              filter: kind,
              x: box.x,
              y: box.y + box.h + 18 + placed * 26,
              w: Math.min(box.w, 320),
              h: Math.min(box.h, 240),
              layout: "icons",
              visible: true,
              sortBy: "name",
              sortAsc: true,
              collapsed: false,
              accent: box.accent,
            });
            placed += 1;
          }
          if (!placed) return;
          await invoke("boxes_save", { boxes: { boxes: next, layerEnabled: true } });
          onChange(box.id);
        })().catch(() => undefined);
      }),
      item("🎨", "换个强调色", () => {
        const colors = ["#3b82f6", "#8b5cf6", "#22c55e", "#f59e0b", "#ef4444", "#06b6d4"];
        const idx = colors.indexOf(accentOf(box));
        patchBox(box.id, { accent: colors[(idx + 1) % colors.length] });
      }),
      sep("s4"),
      item(
        "🗑",
        "删除盒子",
        () => {
          void invoke<{ boxes: DesktopBox[] }>("boxes_get")
            .then((r) => {
              const next = (r.boxes || []).filter((b) => b.id !== box.id);
              return invoke("boxes_save", { boxes: { boxes: next, layerEnabled: true } });
            })
            .catch(() => undefined);
        },
        true,
      ),
    );
  } else if (state.kind === "item") {
    const p = state.path;
    rows.push(
      item(state.isDir ? "📂" : "🚀", state.isDir ? "进入" : "打开", () => {
        if (state.isDir) {
          patchBox(box.id, { folder: p });
        } else {
          void invoke("shell_open", { path: p }).catch(() => undefined);
        }
      }),
      item("🧭", "在资源管理器中显示", () =>
        void invoke("shell_reveal", { path: p }).catch(() => undefined),
      ),
      sep("s5"),
      item("✏️", "重命名", () => onRenameRequest(p)),
      item(
        "🗑",
        "删除",
        () => {
          void invoke("files_delete", { paths: [p] })
            .then(() => onChange(box.id))
            .catch(() => undefined);
        },
        true,
      ),
    );
  } else {
    rows.push(
      item("📁", "新建文件夹", () => {
        void invoke("folder_create", { parent: dir, name: "新建文件夹" })
          .then(() => onChange(box.id))
          .catch(() => undefined);
      }),
      item("🔄", "刷新", () => onChange(box.id)),
      item("📂", "打开文件夹", () => void invoke("shell_open", { path: dir }).catch(() => undefined)),
    );
  }

  return (
    <div
      ref={ref}
      className="nx-menu nx-glass"
      style={
        {
          left: pos.left,
          top: pos.top,
          "--g": theme.opacity,
          "--gb": `${theme.blur}px`,
          "--nx-menu-origin": pos.fromBottom ? "bottom left" : "top left",
          pointerEvents: "auto",
        } as CSSProperties
      }
      onPointerDown={(e) => e.stopPropagation()}
      onContextMenu={(e) => e.preventDefault()}
    >
      {rows}
    </div>
  );
}
