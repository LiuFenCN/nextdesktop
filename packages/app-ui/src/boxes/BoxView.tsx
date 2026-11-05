import { useContext, useEffect, useRef, useState } from "react";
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
  typeLabel,
  formatSize,
  type CtxMenu,
  type DesktopBox,
  type FileItem,
} from "./model";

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
  /** Ctrl+wheel in the icon grid: +1 bigger, -1 smaller. */
  onIconScale: (dir: number) => void;
  onDragOver: (e: React.DragEvent) => void;
  onDragLeave: () => void;
  onDragCount: (n: number) => void;
  onDragPos: (p: { x: number; y: number }) => void;
};

export function BoxView(props: BoxViewProps) {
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
    onIconScale,
    onDragOver,
    onDragLeave,
    onDragCount,
    onDragPos,
  } = props;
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
  const hairline = light ? "rgba(20,30,45,0.13)" : "rgba(255,255,255,0.08)";
  const hairlineFaint = light ? "rgba(20,30,45,0.09)" : "rgba(255,255,255,0.06)";

  // Ctrl+wheel = zoom the icons, the one gesture every file list has ever had.
  // Registered natively because React's synthetic `onWheel` is a passive
  // listener, and a zoom that cannot `preventDefault` still hands the gesture
  // to WebView2 as a page zoom — which scales the whole box, not the grid.
  const bodyRef = useRef<HTMLDivElement | null>(null);
  const scaleRef = useRef(onIconScale);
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
    // The material itself lives in `glass.css` (`.nx-glass`), shared with the
    // context menu and the settings shell: same tint gradient, same rim, same
    // sheen, same shadow. Only the numbers vary, and they come from the box
    // theme so one slider moves every surface together.
    outline: `1px solid ${accent}33`,
    boxShadow: dragOver
      ? `0 0 0 2px ${accent}, inset 0 1px 0 rgba(255,255,255,0.25), 0 14px 40px rgba(0,0,0,0.45)`
      : undefined,
    display: "flex",
    flexDirection: "column",
    overflow: "hidden",
    pointerEvents: "auto",
    userSelect: "none",
    transition:
      "width var(--dur-slow, 320ms) var(--ease-mac, cubic-bezier(.32,.72,0,1)), height var(--dur-slow, 320ms) var(--ease-mac, cubic-bezier(.32,.72,0,1)), border-radius var(--dur-slow, 320ms) var(--ease-mac, cubic-bezier(.32,.72,0,1)), box-shadow var(--dur, 220ms) var(--ease-mac-out, cubic-bezier(.16,1,.3,1)), background var(--dur, 220ms) ease",
    ["--g" as string]: theme.opacity,
    ["--gb" as string]: `${theme.blur}px`,
  } as CSSProperties;
  const glassClass = light ? "nx-glass nx-glass--light" : "nx-glass";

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
      className={glassClass}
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
                    border: `1px solid ${active ? (light ? "rgba(20,30,45,.35)" : "rgba(255,255,255,.4)") : hairlineFaint}`,
                    background: active
                      ? (light ? "rgba(255,255,255,.72)" : "rgba(255,255,255,.16)")
                      : (light ? "rgba(255,255,255,.34)" : "rgba(255,255,255,.05)"),
                    color: cTitle,
                  }}
                >
                  {t.title}
                </button>
                <button
                  title="拆分成独立盒子"
                  onClick={() => onSplitTab(box.id, t.folder)}
                  style={{
                    ...titleBtn(light),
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
          borderBottom: `1px solid ${hairline}`,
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
          style={titleBtn(light)}
        >
          {box.layout === "icons" ? "☰" : "▦"}
        </button>
        <button
          title="折叠成胶囊"
          onPointerDown={(e) => e.stopPropagation()}
          onClick={() => onPatch(box.id, { collapsed: true })}
          style={titleBtn(light)}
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
          borderBottom: `1px solid ${hairlineFaint}`,
          fontSize: 11,
          color: cSub,
        }}
      >
        <button
          title="上一级"
          onClick={onGoUp}
          style={{ ...navBtn(light), opacity: 1 }}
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
            stroke={light ? "rgba(20,30,45,0.4)" : "rgba(255,255,255,0.45)"}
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

const titleBtn = (light: boolean): CSSProperties => ({
  border: "none",
  background: light ? "rgba(20,30,45,0.10)" : "rgba(255,255,255,0.08)",
  color: light ? "#223354" : "#e8eef7",
  width: 22,
  height: 22,
  borderRadius: 6,
  cursor: "pointer",
  fontSize: 12,
  lineHeight: 1,
  flexShrink: 0,
});

const navBtn = (light: boolean): CSSProperties => ({
  border: `1px solid ${light ? "rgba(20,30,45,0.18)" : "rgba(255,255,255,0.12)"}`,
  background: light ? "rgba(255,255,255,0.55)" : "rgba(255,255,255,0.06)",
  color: light ? "#223354" : "#e8eef7",
  width: 22,
  height: 20,
  borderRadius: 6,
  cursor: "pointer",
  fontSize: 12,
  lineHeight: 1,
  flexShrink: 0,
});
