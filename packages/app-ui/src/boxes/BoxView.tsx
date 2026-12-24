import { memo, useContext, useEffect, useMemo, useRef, useState } from "react";
import type { CSSProperties } from "react";
import type React from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { FileIcon } from "./FileIcon";
import {
  CAPSULE_H,
  TITLE_H,
  IMG_EXT,
  BoxLightContext,
  BoxThemeContext,
  accentOf,
  extOf,
  iconGeom,
  iconSizeOf,
  isActiveTab,
  matchesFilter,
  sortItems,
  typeLabel,
  formatSize,
  type CtxMenu,
  type DesktopBox,
  type FileItem,
} from "./model";
import { plateGradient, plateRim, plateShadowInner } from "../plate";

// ---------------------------------------------------------------------------
// Single box
// ---------------------------------------------------------------------------

type BoxViewProps = {
  box: DesktopBox;
  /** Raw folder rows; sorted inside the box so an unchanged box never re-sorts. */
  files: FileItem[];
  selected: Set<string>;
  renamingPath: string | null;
  dragOver: boolean;
  /** True while this box is being moved/resized — kills the size transition. */
  live: boolean;
  /**
   * This box is its own window (`box-<id>`): nothing behind it to blur, so it
   * paints the dock's plate (`plate.ts`) and uses its opacity slider as a
   * multiplier on the dock's alpha.
   */
  plate?: boolean;
  onMergeRequest: (id: string) => void;
  onSplitTab: (id: string, folder: string, filter: string) => void;
  onReorderTab: (id: string, from: number, to: number) => void;
  onMergeTab: (targetId: string, sourceId: string, folder: string, filter: string) => void;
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
  /** Ctrl+wheel in the icon grid: +1 bigger, -1 smaller. */
  onIconScale: (dir: number) => void;
  onDragOver: (e: React.DragEvent) => void;
  onDragLeave: () => void;
  onDragCount: (n: number) => void;
  onDragPos: (p: { x: number; y: number }) => void;
};

function BoxViewImpl(props: BoxViewProps) {
  const {
    box,
    files,
    selected,
    renamingPath,
    dragOver,
    live,
    plate = false,
    onMergeRequest,
    onSplitTab,
    onReorderTab,
    onMergeTab,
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
    onIconScale,
    onDragOver,
    onDragLeave,
    onDragCount,
    onDragPos,
  } = props;
  // Sorting is keyed on the rows + sort mode + filter only, so dragging the
  // frame (which changes box.x/y/w/h every pointermove) never re-sorts rows.
  // Type tabs share one cached folder listing; switching tabs just re-filters
  // it in memory instead of hitting the disk again.
  const items = useMemo(
    () => sortItems(files.filter((it) => matchesFilter(it, box.filter)), box).slice(0, 300),
    [files, box.filter, box.sortBy, box.sortAsc],
  );
  const accent = accentOf(box);
  const light = useContext(BoxLightContext);
  const theme = useContext(BoxThemeContext);
  const collapsed = box.collapsed;
  const iconPx = iconSizeOf(box);
  const geom = iconGeom(iconPx);
  // Collapse only shrinks the height — the width stays put so boxes don't
  // jump horizontally when toggled.
  const w = box.w;
  const h = collapsed ? CAPSULE_H : box.h;
  const isIcons = box.layout === "icons";
  const cTitle = light ? "#223354" : "#eef4ff";
  const cSub = light ? "#5a6b8f" : "#cfe0ff";
  const cBody = light ? "#2a3b5e" : "#e6eefc";
  // White hairlines vanish on white glass, so the separators swap sides with
  // the tone along with the ink.
  const hairline = light ? "rgba(20,30,45,0.13)" : "rgba(var(--fg-rgb),0.08)";
  const hairlineFaint = light ? "rgba(20,30,45,0.09)" : "rgba(var(--fg-rgb),0.06)";

  // Ctrl+wheel = zoom the icons, the one gesture every file list has ever had.
  // Registered natively because React's synthetic `onWheel` is a passive
  // listener, and a zoom that cannot `preventDefault` still hands the gesture
  // to WebView2 as a page zoom — which scales the whole box, not the grid.
  const bodyRef = useRef<HTMLDivElement | null>(null);
  const scaleRef = useRef(onIconScale);
  const collapseTimer = useRef<number | null>(null);
  const expandTimer = useRef<number | null>(null);
  const settleTimer = useRef<number | null>(null);
  const hoverRef = useRef(false);
  // True for a beat after a collapsed capsule opens: hold the grid on the
  // placeholder so the 300-tile relayout doesn't compete with the window's
  // enlargement repaint. Cleared once the surface has settled.
  const [opening, setOpening] = useState(false);
  const prevCollapsed = useRef(collapsed);
  const clearHoverTimers = () => {
    if (collapseTimer.current !== null) {
      window.clearTimeout(collapseTimer.current);
      collapseTimer.current = null;
    }
    if (expandTimer.current !== null) {
      window.clearTimeout(expandTimer.current);
      expandTimer.current = null;
    }
  };
  useEffect(() => clearHoverTimers, []);
  useEffect(() => {
    const wasCollapsed = prevCollapsed.current;
    prevCollapsed.current = collapsed;
    if (wasCollapsed && !collapsed) {
      setOpening(true);
      const t = window.setTimeout(() => setOpening(false), 180);
      return () => window.clearTimeout(t);
    }
  }, [collapsed]);
  const locked = box.locked === true;

  // Turning auto-collapse on while boxes are already expanded: a box the
  // pointer is not resting on has no `pointerleave` to start its timer, so it
  // would stay open until a manual collapse/expand cycle. Kick one off here.
  useEffect(() => {
    if (!theme.autoCollapse || locked || collapsed || hoverRef.current) return;
    settleTimer.current = window.setTimeout(
      () => onPatch(box.id, { collapsed: true }),
      350,
    );
    return () => {
      if (settleTimer.current !== null) {
        window.clearTimeout(settleTimer.current);
        settleTimer.current = null;
      }
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [theme.autoCollapse, locked, collapsed]);
  useEffect(() => {
    scaleRef.current = onIconScale;
  });
  useEffect(() => {
    const el = bodyRef.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      if (!e.ctrlKey) return;
      e.preventDefault();
      e.stopPropagation();
      scaleRef.current(e.deltaY < 0 ? 1 : -1);
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
    // The body only exists while the box is expanded and in icon view, so
    // those are the two moments the listener has to be (re)attached.
  }, [collapsed, isIcons]);

  const openPath = (it: FileItem) => {
    if (it.isDir) onNavigate(it.path);
    else onOpenItem(it);
  };

  const itemHandlers = (it: FileItem) => ({
    draggable: true,
    onDragStart: (e: React.DragEvent) => {
      const paths = selected.has(it.path) && selected.size > 1 ? [...selected] : [it.path];
      window.__nextdesktopDrag = { paths };
      e.dataTransfer.setData("text/plain", paths.join("\n"));
      e.dataTransfer.effectAllowed = "move";
      onDragCount(paths.length);
    },
    onDragEnd: () => {
      window.__nextdesktopDrag = null;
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

  // One radius for both the plate and its clip. The capsule is half its own
  // height; an open box is the shared 10px plate radius, scaled by the theme
  // token so the box corners match the dock, menus and settings shell.
  const boxRadius = collapsed
    ? `calc(${CAPSULE_H}px / 2 * var(--radius-scale, 1))`
    : "calc(10px * var(--radius-scale, 1))";
  const containerStyle: CSSProperties = {
    position: "absolute",
    left: box.x,
    top: box.y,
    width: w,
    height: h,
    // Radius is set per state, not transitioned: animating border-radius made
    // the corners sweep square ↔ rounded through the whole fold animation.
    // Both states come from the same token as the rest of the chrome, so the
    // fold no longer changes the corner *size* — a capsule is exactly half of
    // its own height, and an open box is the shared 10px plate radius.
    borderRadius: boxRadius,
    // `border-radius` + `overflow:hidden` alone is not enough in WebView2: any
    // child that forces its own composited layer (blur, backdrop-filter,
    // transform, will-change) escapes the rounded clip and paints into the
    // corner as a faint square. clip-path clips the composited tree itself, so
    // the corners stay round no matter what a row inside does.
    clipPath: `inset(0 round ${boxRadius})`,
    // The material itself lives in `glass.css` (`.nx-glass`), shared with the
    // context menu and the settings shell: same tint gradient, same rim, same
    // sheen, same shadow. Only the numbers vary, and they come from the box
    // theme so one slider moves every surface together.
    outline: "none",
    boxShadow: dragOver
      ? `0 0 0 2px ${accent}, inset 0 1px 0 rgba(var(--fg-rgb),0.25), 0 14px 40px rgba(0,0,0,0.45)`
      : undefined,
    display: "flex",
    flexDirection: "column",
    overflow: "hidden",
    pointerEvents: "auto",
    userSelect: "none",
    // While dragging the frame, width/height must NOT animate: a 320ms ease on
    // every pointermove makes the box rubber-band behind the cursor. The size
    // transition only runs for programmatic changes (collapse/expand, zoom).
    // Width never changes on a fold, so it is out of the transition list;
    // border-radius is set instantly per state (see above).
    transition: live
      ? "box-shadow var(--dur, 220ms) var(--ease-mac-out, cubic-bezier(.16,1,.3,1)), background var(--dur, 220ms) ease"
      : "height 240ms cubic-bezier(.32,.72,0,1), box-shadow var(--dur, 220ms) var(--ease-mac-out, cubic-bezier(.16,1,.3,1)), background var(--dur, 220ms) ease",
    ["--g" as string]: theme.opacity,
    ["--gb" as string]: `${theme.blur}px`,
  } as CSSProperties;
  // In a window of its own the plate *is* the material, so the box theme's
  // opacity becomes a multiplier on the dock's alpha (0.72 = exactly the dock,
  // the shipped default) instead of a separate rgba value.
  if (plate) {
    containerStyle.background = plateGradient(
      Math.min(1.35, Math.max(0.6, theme.opacity / 0.72)),
    );
    containerStyle.backdropFilter = "none";
    containerStyle.WebkitBackdropFilter = "none";
    containerStyle.borderColor = plateRim();
    // Inset-only depth: an outer shadow can't leave this window, and the part
    // the window clips leaves straight edges beside the rounded corners.
    containerStyle.boxShadow = dragOver
      ? `0 0 0 2px ${accent}, ${plateShadowInner()}`
      : plateShadowInner();
  } else if (light) {
    // Light glass in its own window: a drop shadow is clipped by the window
    // rect just the same, so it also stays inside the shape.
    containerStyle.boxShadow = dragOver
      ? `0 0 0 2px ${accent}, inset 0 0 0 1px rgba(var(--fg-rgb),0.55), inset 0 1px 0 rgba(var(--fg-rgb),0.35)`
      : "inset 0 0 0 1px rgba(var(--fg-rgb), 0.55), inset 0 1px 0 rgba(var(--fg-rgb), 0.35)";
  }
  const glassClass = light
    ? "nx-glass nx-glass--box nx-glass--light nx-box"
    : // Dark tone: paint the dock's plate (`--g` scales its alpha), so the box
      // and the dock are one material rather than two.
      "nx-glass nx-glass--box nx-plate nx-box";

  if (collapsed) {
    return (
      <div
        className={glassClass}
        style={containerStyle}
        onPointerDown={(e) => {
          e.stopPropagation();
          onHeaderPointerDown(e);
        }}
        onPointerEnter={() => {
          hoverRef.current = true;
          // KuTea-style: resting on a collapsed capsule expands it (300ms
          // dwell so a drive-by cursor doesn't pop everything open). A locked
          // box keeps its capsule state; the hover-expand only runs under the
          // global auto-collapse switch.
          if (!theme.autoCollapse || locked) return;
          expandTimer.current = window.setTimeout(
            () => onPatch(box.id, { collapsed: false }),
            300,
          );
          const clear = () => {
            if (expandTimer.current !== null) {
              window.clearTimeout(expandTimer.current);
              expandTimer.current = null;
            }
          };
          window.addEventListener("pointerdown", clear, { once: true });
        }}
        onPointerLeave={() => {
          hoverRef.current = false;
          if (expandTimer.current !== null) {
            window.clearTimeout(expandTimer.current);
            expandTimer.current = null;
          }
        }}
        onDoubleClick={() => {
          if (!locked) onPatch(box.id, { collapsed: false });
        }}
        onContextMenu={(e) => {
          e.preventDefault();
          e.stopPropagation();
          onContextMenu({ kind: "box", boxId: box.id, x: e.clientX, y: e.clientY });
        }}
      >
        <div
          style={{
            position: "relative",
            display: "flex",
            alignItems: "center",
            justifyContent: "center",
            padding: "0 14px",
            height: CAPSULE_H,
            cursor: "grab",
          }}
        >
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
          <span
            className="nx-box__tools"
            style={{
              position: "absolute",
              right: 8,
              top: 0,
              height: "100%",
              display: "flex",
              alignItems: "center",
              paddingLeft: 12,
              fontSize: 10,
              color: cSub,
            }}
          >
            {locked && <span style={{ marginRight: 6, fontSize: 10 }}>🔒</span>}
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
          pointerEvents: "none",
          // List mode: the name is a flex child and won't shrink below its
          // content without minWidth:0, else it pushes the size/type columns
          // off the edge. Icon mode: Coodesker wraps the label to two lines
          // rather than cutting it to one ellipsized line.
          ...(listMode
            ? { display: "inline-block", flex: 1, minWidth: 0, whiteSpace: "nowrap" }
            : {
                display: "-webkit-box",
                WebkitLineClamp: 2,
                WebkitBoxOrient: "vertical",
                whiteSpace: "normal",
                wordBreak: "break-all",
                lineHeight: 1.3,
                width: "100%",
              }),
        }}
      >
        {it.name}
      </span>
    );
  };

  return (
    <div
      className={glassClass}
      style={containerStyle}
      onPointerDown={(e) => e.stopPropagation()}
      onPointerEnter={() => {
        hoverRef.current = true;
        if (collapseTimer.current !== null) {
          window.clearTimeout(collapseTimer.current);
          collapseTimer.current = null;
        }
      }}
      onPointerLeave={() => {
        hoverRef.current = false;
        // Auto-collapse: leave an expanded box for a beat, then fold it back to
        // a capsule. Locked boxes hold their expanded state regardless.
        if (theme.autoCollapse && !locked) {
          collapseTimer.current = window.setTimeout(
            () => onPatch(box.id, { collapsed: true }),
            350,
          );
        }
      }}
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
        const tab = window.__nextdesktopTabDrag;
        if (tab && tab.boxId !== box.id) {
          // A tab dragged in from another box merges into this one.
          onMergeTab(box.id, tab.boxId, tab.folder, tab.filter);
          window.__nextdesktopTabDrag = null;
          return;
        }
        if (window.__nextdesktopDrag?.paths?.length) {
          onDropFiles(window.__nextdesktopDrag.paths);
          window.__nextdesktopDrag = null;
          return;
        }
        // External Explorer drop: the shell already wrote the files; the
        // periodic refresh picks them up — trigger one early.
        onDropFiles([]);
      }}
    >
      {/* Title bar — Coodesker: centered name, chrome only on hover. */}
      <div
        onPointerDown={onHeaderPointerDown}
        onDoubleClick={() => {
          if (!locked) onPatch(box.id, { collapsed: true });
        }}
        onContextMenu={(e) => {
          e.preventDefault();
          e.stopPropagation();
          onContextMenu({ kind: "box", boxId: box.id, x: e.clientX, y: e.clientY });
        }}
        title={box.folder}
        style={{
          display: theme.showTitle ? "block" : "none",
          position: "relative",
          height: TITLE_H,
          flexShrink: 0,
          cursor: "grab",
          borderBottom: `1px solid ${hairlineFaint}`,
        }}
      >
        <span
          style={{
            position: "absolute",
            inset: 0,
            display: "flex",
            alignItems: "center",
            justifyContent: "center",
            padding: "0 12px",
            fontSize: 12.5,
            fontWeight: 600,
            color: cTitle,
            overflow: "hidden",
            textOverflow: "ellipsis",
            whiteSpace: "nowrap",
            pointerEvents: "none",
          }}
        >
          {box.title}
        </span>
        <span
          className="nx-box__tools"
          style={{
            position: "absolute",
            right: 6,
            top: 0,
            height: "100%",
            display: "flex",
            alignItems: "center",
            gap: 2,
            paddingLeft: 14,
          }}
        >
          <span style={{ fontSize: 10, color: cSub, opacity: 0.85, marginRight: 2 }}>
            {items.length}
          </span>
          <button
            title="上一级"
            className="nx-box__iconbtn"
            style={{ color: cTitle }}
            onPointerDown={(e) => e.stopPropagation()}
            onClick={onGoUp}
          >
            ↑
          </button>
          <button
            title={box.layout === "icons" ? "切换为列表" : "切换为图标"}
            className="nx-box__iconbtn"
            style={{ color: cTitle }}
            onPointerDown={(e) => e.stopPropagation()}
            onClick={() => onPatch(box.id, { layout: box.layout === "icons" ? "list" : "icons" })}
          >
            {box.layout === "icons" ? "☰" : "▦"}
          </button>
          <button
            title={locked ? "解锁：允许移动、缩放与折叠" : "锁定：固定位置、尺寸与展开状态"}
            className="nx-box__iconbtn"
            style={{ color: locked ? accent : cTitle }}
            onPointerDown={(e) => e.stopPropagation()}
            onClick={() => onPatch(box.id, { locked: !locked })}
          >
            {locked ? "🔒" : "🔓"}
          </button>
          <button
            title={locked ? "已锁定" : "折叠成胶囊"}
            className="nx-box__iconbtn"
            style={{ color: cTitle, opacity: locked ? 0.35 : 1 }}
            onPointerDown={(e) => e.stopPropagation()}
            onClick={() => {
              if (!locked) onPatch(box.id, { collapsed: true });
            }}
          >
            ▢
          </button>
        </span>
      </div>

      {/* Category tabs — Coodesker: plain text spread evenly, active underline. */}
      {box.tabs && box.tabs.length > 0 && (
        <div
          style={{
            display: "flex",
            alignItems: "stretch",
            flexShrink: 0,
            padding: "0 6px",
            color: cTitle,
            borderBottom: `1px solid ${hairline}`,
          }}
          onPointerDown={(e) => e.stopPropagation()}
        >
          {box.tabs.map((t, ti) => {
            const active = isActiveTab(box, t);
            return (
              <span
                key={`${t.folder}\u0000${t.filter || ""}`}
                className="nx-box__tab"
                data-active={active ? "true" : "false"}
                style={{ opacity: active ? 1 : 0.62 }}
                draggable
                onDragStart={(e) => {
                  e.dataTransfer.effectAllowed = "move";
                  e.dataTransfer.setData(
                    "application/x-nextdesktop-tab",
                    JSON.stringify({ boxId: box.id, index: ti, folder: t.folder, filter: t.filter || "" }),
                  );
                  window.__nextdesktopTabDrag = { boxId: box.id, index: ti, folder: t.folder, filter: t.filter || "" };
                }}
                onDragEnd={() => {
                  window.__nextdesktopTabDrag = null;
                }}
                onDragOver={(e) => {
                  if (!window.__nextdesktopTabDrag) return;
                  e.preventDefault();
                  e.stopPropagation();
                  e.dataTransfer.dropEffect = "move";
                }}
                onDrop={(e) => {
                  const src = window.__nextdesktopTabDrag;
                  if (!src || src.boxId !== box.id || src.index === ti) return;
                  e.preventDefault();
                  e.stopPropagation();
                  onReorderTab(box.id, src.index, ti);
                }}
              >
                <button
                  className="nx-box__tabbtn"
                  onClick={() => onPatch(box.id, { folder: t.folder, filter: t.filter || "" })}
                  title={t.filter ? `${t.folder} · ${t.title}` : t.folder}
                >
                  <span className="nx-box__tab-label">{t.title}</span>
                </button>
                <button
                  title="拆分成独立盒子"
                  className="nx-box__iconbtn nx-box__split"
                  style={{ color: cTitle }}
                  onClick={() => onSplitTab(box.id, t.folder, t.filter || "")}
                >
                  ⇱
                </button>
              </span>
            );
          })}
        </div>
      )}

      {/* Body */}
      <div
        ref={bodyRef}
        className={light ? "scroll-light" : undefined}
        style={{
          flex: 1,
          minHeight: 0,
          overflowY: "auto",
          overflowX: "hidden",
          padding: isIcons ? 8 : "2px 4px",
          display: isIcons ? "grid" : "block",
          gridTemplateColumns: `repeat(auto-fill, minmax(${geom.track}px, 1fr))`,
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
        {(live || opening) && !collapsed ? (
          // Freeze the grid while the frame is being dragged/resized. Every
          // WM_SIZE relayouts the CSS grid; with up to 300 tiles (each an <img>
          // or an icon) that is the whole cost of the resize, and it ran at
          // 60 Hz. A plain plate for the duration makes the drag follow the
          // cursor instantly, and the real content is back on pointerup.
          <div
            style={{
              gridColumn: "1 / -1",
              padding: 18,
              fontSize: 11.5,
              opacity: 0.45,
              color: cSub,
            }}
          >
            调整大小…
          </div>
        ) : (
          <>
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
                  fontSize: geom.font,
                  color: cBody,
                  cursor: "default",
                  // Grid items default to min-width:auto, which for a nowrap
                  // label is the whole string — that blows the fixed track out
                  // and overlaps neighbours. 0 lets the track win so the label
                  // clips instead.
                  minWidth: 0,
                  ...selStyle,
                }}
              >
                {it.thumb && IMG_EXT.has(extOf(it.name)) && !it.isDir ? (
                  <img
                    // The cached 256px cover, and nothing else. Falling back to
                    // `it.path` looked harmless and was not: a folder of phone
                    // panoramas meant thirty full-resolution decodes to fill a
                    // 52x38 slot, which is what made the box preview crawl.
                    // `folder_list` queues the missing covers, so this row
                    // fills itself in a moment; the settings grid already
                    // waits the same way.
                    src={convertFileSrc(it.thumb)}
                    alt=""
                    loading="lazy"
                    decoding="async"
                    draggable={false}
                    style={{
                      width: geom.thumbW,
                      height: geom.thumbH,
                      objectFit: "cover",
                      borderRadius: 6,
                      display: "block",
                      margin: "0 auto 4px",
                      pointerEvents: "none",
                    }}
                  />
                ) : (
                  <div
                    style={{
                      display: "flex",
                      justifyContent: "center",
                      height: geom.thumbH,
                      alignItems: "center",
                    }}
                  >
                    <FileIcon name={it.name} isDir={it.isDir} path={it.path} size={iconPx} />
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
          </>
        )}
      </div>

      {/* Resize handle — hidden on a locked box: its size is fixed. */}
      {!locked && (
      <div
        className="nx-box__resize"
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
            stroke={light ? "rgba(20,30,45,0.4)" : "rgba(var(--fg-rgb),0.45)"}
            strokeWidth="1.6"
            strokeLinecap="round"
          />
        </svg>
      </div>
      )}
    </div>
  );
}

// Only data props decide a re-render. Every handler is an inline closure over
// `box` (compared here) and stable useCallback/setState functions, so skipping
// their identity is safe — and it lets an untouched box bail out entirely while
// a neighbour is being dragged (the old code re-rendered all 300-row grids on
// every pointermove).
function sameBoxViewProps(p: BoxViewProps, n: BoxViewProps): boolean {
  return (
    p.box === n.box &&
    p.files === n.files &&
    p.selected === n.selected &&
    p.renamingPath === n.renamingPath &&
    p.dragOver === n.dragOver &&
    p.live === n.live
  );
}

export const BoxView = memo(BoxViewImpl, sameBoxViewProps);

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
        border: "1px solid rgba(var(--accent-rgb), 0.85)",
        background: "rgba(0,0,0,0.55)",
        color: "#eef4ff",
        outline: "none",
      }}
    />
  );
}
