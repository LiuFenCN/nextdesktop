// NexDesk Dock — macOS-style: floating glass capsule, magnification swell,
// running dots, hover labels, drag-drop pinning, folder stacks, live
// hover previews. Background is our own CSS: transparency without limits.
import { createRoot } from "react-dom/client";
import { useCallback, useEffect, useRef, useState } from "react";
import type React from "react";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";

type DockItem = { name: string; path: string; icon: string };
type RunApp = { hwnd: number; title: string; minimized: boolean; icon: string };
type Battery = { available: boolean; percent?: number; ac?: boolean };
type StackItem = { name: string; path: string; isDir: boolean; icon: string };

const ICON = 52;
const SWELL_SIGMA = 58; // px falloff
const SWELL_AMP = 0.5;

function IconImg({ p, size = ICON }: { p: string; size?: number }) {
  if (!p) {
    return (
      <div
        style={{
          width: size,
          height: size,
          display: "grid",
          placeItems: "center",
          fontSize: 24,
          color: "#cfe0ff",
        }}
      >
        ▪
      </div>
    );
  }
  return (
    <img
      src={convertFileSrc(p)}
      alt=""
      draggable={false}
      width={size}
      height={size}
      style={{
        display: "block",
        borderRadius: 12,
        boxShadow: "0 4px 10px rgba(0,0,0,0.35)",
      }}
    />
  );
}

function Dock() {
  const [items, setItems] = useState<DockItem[]>([]);
  const [running, setRunning] = useState<RunApp[]>([]);
  const [hover, setHover] = useState<string | null>(null);
  const [clock, setClock] = useState("");
  const [battery, setBattery] = useState<Battery>({ available: false });
  const [expanded, setExpanded] = useState(false);
  const capsuleRef = useRef<HTMLDivElement | null>(null);
  // Folder stack flyout (dock item -> grid of its contents above the dock).
  const [stack, setStack] = useState<{ path: string; name: string; items: StackItem[] } | null>(null);
  // Live single-window preview popup (hover a running icon for ~350ms).
  const [winPreview, setWinPreview] = useState<{ hwnd: number; title: string; x: number } | null>(null);
  const previewTimer = useRef<number | null>(null);

  const loadPinned = useCallback(async () => {
    try {
      const r = await invoke<{ items: DockItem[] }>("dock_get");
      setItems(r.items || []);
    } catch {
      /* first run */
    }
  }, []);

  const loadRunning = useCallback(async () => {
    try {
      const r = await invoke<RunApp[]>("running_apps");
      setRunning(r || []);
    } catch {
      /* ignore */
    }
  }, []);

  const loadBattery = useCallback(async () => {
    try {
      setBattery(await invoke<Battery>("battery_status"));
    } catch {
      /* ignore */
    }
  }, []);

  const placePreviews = useCallback((apps: RunApp[]) => {
    const dpr = window.devicePixelRatio || 1;
    const slots = apps
      .filter((a) => !a.minimized)
      .slice(0, 6)
      .map((a) => {
        const el = document.getElementById(`runslot-${a.hwnd}`);
        if (!el) return null;
        const r = el.getBoundingClientRect();
        return {
          hwnd: a.hwnd,
          x: Math.round(r.left * dpr),
          y: Math.round(r.top * dpr),
          w: Math.round(r.width * dpr),
          h: Math.round(r.height * dpr),
        };
      })
      .filter(Boolean) as { hwnd: number; x: number; y: number; w: number; h: number }[];
    void invoke("show_window_previews", { slots }).catch(() => undefined);
  }, []);

  const expandTray = useCallback(
    (apps: RunApp[]) => {
      setExpanded(true);
      window.setTimeout(() => placePreviews(apps), 200);
    },
    [placePreviews],
  );

  const collapseTray = useCallback(() => {
    setExpanded(false);
    void invoke("hide_window_previews").catch(() => undefined);
  }, []);

  /** Report content size so the native window hugs the capsule (dynamic width).
   * Same-value skips on BOTH sides make this loop-safe without debouncing. */
  const lastSize = useRef<{ w: number; h: number } | null>(null);
  const reportSize = useCallback(() => {
    const el = capsuleRef.current;
    if (!el) return;
    const dpr = window.devicePixelRatio || 1;
    const r = el.getBoundingClientRect();
    const w = Math.round(r.width * dpr);
    const h = Math.round(r.height * dpr);
    const last = lastSize.current;
    if (last && last.w === w && last.h === h) return;
    lastSize.current = { w, h };
    void invoke("dock_set_size", { width: w, height: h }).catch(() => undefined);
  }, []);

  useEffect(() => {
    reportSize();
    const ro = new ResizeObserver(() => reportSize());
    if (capsuleRef.current) ro.observe(capsuleRef.current);
    return () => ro.disconnect();
  }, [reportSize, items, running]);

  useEffect(() => {
    void loadPinned();
    void loadRunning();
    void loadBattery();
    const t1 = window.setInterval(() => void loadRunning(), 2000);
    const t2 = window.setInterval(() => void loadBattery(), 30000);
    const clockTick = () => {
      const d = new Date();
      setClock(
        `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`,
      );
    };
    clockTick();
    const t3 = window.setInterval(clockTick, 15000);
    if (expanded) {
      window.setTimeout(() => placePreviews(running.filter((a) => !a.minimized).slice(0, 6)), 80);
    }
    return () => {
      window.clearInterval(t1);
      window.clearInterval(t2);
      window.clearInterval(t3);
    };
  }, [loadPinned, loadRunning, loadBattery, expanded, running, placePreviews]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && expanded) collapseTray();
      if (e.key === "Escape" && stack) setStack(null);
    };
    window.addEventListener("keydown", onKey);
    // External drag&drop: files/folders dropped onto the dock get pinned.
    const un = getCurrentWebviewWindow().onDragDropEvent((e) => {
      if (e.payload.type === "drop") {
        const paths = (e.payload.paths || []).filter(Boolean);
        if (paths.length) {
          void invoke("dock_add", { paths })
            .then(() => loadPinned())
            .catch(() => undefined);
        }
      }
    });
    return () => {
      window.removeEventListener("keydown", onKey);
      void un.then((f) => f());
    };
  }, [expanded, collapseTray, stack, loadPinned]);

  const openStack = useCallback(async (it: DockItem) => {
    try {
      const r = await invoke<StackItem[]>("folder_items", { path: it.path, limit: 40 });
      if ((r || []).length > 0) {
        setStack({ path: it.path, name: it.name, items: r });
      } else {
        void invoke("shell_open", { path: it.path }).catch(() => undefined);
      }
    } catch {
      void invoke("shell_open", { path: it.path }).catch(() => undefined);
    }
  }, []);

  // Hover a running icon for a moment -> live preview popup above it.
  const scheduleWinPreview = useCallback((r: RunApp, cx: number) => {
    if (previewTimer.current) window.clearTimeout(previewTimer.current);
    previewTimer.current = window.setTimeout(() => {
      setWinPreview({ hwnd: r.hwnd, title: r.title, x: cx });
      window.setTimeout(() => {
        const el = document.getElementById(`winpreview-${r.hwnd}`);
        const dpr = window.devicePixelRatio || 1;
        if (el) {
          const rect = el.getBoundingClientRect();
          void invoke("show_window_previews", {
            slots: [
              {
                hwnd: r.hwnd,
                x: Math.round(rect.left * dpr),
                y: Math.round(rect.top * dpr),
                w: Math.round(rect.width * dpr),
                h: Math.round(rect.height * dpr),
              },
            ],
          }).catch(() => undefined);
        }
      }, 80);
    }, 350);
  }, []);

  const cancelWinPreview = useCallback(() => {
    if (previewTimer.current) window.clearTimeout(previewTimer.current);
    setWinPreview(null);
    void invoke("hide_window_previews").catch(() => undefined);
  }, []);

  const addApps = async () => {
    try {
      const mod = await import("@tauri-apps/plugin-dialog");
      const picked = await mod.open({
        multiple: true,
        filters: [{ name: "应用", extensions: ["exe", "lnk", "bat", "cmd", "url"] }],
      });
      const paths = Array.isArray(picked) ? picked : picked ? [picked] : [];
      if (paths.length) {
        await invoke("dock_add", { paths });
        await loadPinned();
      }
    } catch (e) {
      console.error(e);
    }
  };

  /** macOS-style magnification from mouse position over the strip. */
  const dot: React.CSSProperties = {
    position: "absolute",
    bottom: -7,
    left: "50%",
    transform: "translateX(-50%)",
    width: 4.5,
    height: 4.5,
    borderRadius: 99,
    background: "rgba(255,255,255,0.85)",
    boxShadow: "0 0 4px rgba(127,178,255,0.8)",
  };

  const label: React.CSSProperties = {
    position: "absolute",
    top: -34,
    left: "50%",
    transform: "translateX(-50%)",
    fontSize: 12,
    color: "#eef4ff",
    background: "rgba(20,26,38,0.92)",
    border: "1px solid rgba(255,255,255,0.14)",
    borderRadius: 8,
    padding: "3px 9px",
    whiteSpace: "nowrap",
    pointerEvents: "none",
    zIndex: 5,
  };

  const runningNotMin = running.filter((a) => !a.minimized);

  return (
    <div
      style={{
        width: "100%",
        height: "100%",
        display: "flex",
        flexDirection: "column",
        justifyContent: "flex-end",
        background: "transparent",
        overflow: "visible",
      }}
    >
      {expanded && (
        <div
          style={{
            width: "fit-content",
            height: 180,
            borderRadius: 16,
            background: "rgba(16,24,38,0.9)",
            border: "1px solid rgba(255,255,255,0.16)",
            display: "flex",
            alignItems: "center",
            gap: 10,
            padding: "10px 16px",
            overflowX: "auto",
            boxShadow: "0 10px 40px rgba(0,0,0,0.45)",
          }}
        >
          {runningNotMin.slice(0, 6).map((a) => (
            <div
              key={`slot-${a.hwnd}`}
              id={`runslot-${a.hwnd}`}
              onClick={() => {
                void invoke("focus_window", { hwnd: a.hwnd }).catch(() => undefined);
                collapseTray();
              }}
              title={`${a.title} — 点击切换`}
              style={{
                flexShrink: 0,
                width: 210,
                height: 130,
                borderRadius: 12,
                border: "1px solid rgba(127,178,255,0.45)",
                background: "rgba(0,0,0,0.35)",
                cursor: "pointer",
                overflow: "hidden",
                position: "relative",
              }}
            >
              {/* DWM composites the live picture over this slot rect. */}
              <div
                style={{
                  position: "absolute",
                  left: 0,
                  bottom: 0,
                  right: 0,
                  fontSize: 11,
                  color: "#e8eef7",
                  background: "rgba(0,0,0,0.55)",
                  padding: "2px 8px",
                  whiteSpace: "nowrap",
                  overflow: "hidden",
                  textOverflow: "ellipsis",
                  zIndex: 2,
                  pointerEvents: "none",
                }}
              >
                {a.title}
              </div>
            </div>
          ))}
          {runningNotMin.length === 0 && (
            <span style={{ fontSize: 12, opacity: 0.6, color: "#cfe0ff" }}>
              无预览可显示(最小化窗口点图标恢复)
            </span>
          )}
        </div>
      )}

      {winPreview && (
        <div
          id={`winpreview-${winPreview.hwnd}`}
          style={{
            position: "absolute",
            bottom: 96,
            left: winPreview.x,
            transform: "translateX(-50%)",
            width: 250,
            height: 170,
            borderRadius: 12,
            border: "1px solid rgba(127,178,255,0.5)",
            background: "rgba(12,17,27,0.9)",
            boxShadow: "0 16px 48px rgba(0,0,0,0.55)",
            overflow: "hidden",
            zIndex: 20,
          }}
        >
          <div
            style={{
              fontSize: 11.5,
              color: "#eef4ff",
              background: "rgba(30,40,60,0.85)",
              padding: "4px 10px",
              whiteSpace: "nowrap",
              overflow: "hidden",
              textOverflow: "ellipsis",
            }}
          >
            {winPreview.title}
          </div>
          {/* DWM composites the live window picture below the caption. */}
        </div>
      )}

      {stack && (
        <div
          style={{
            position: "absolute",
            bottom: 96,
            left: "50%",
            transform: "translateX(-50%)",
            width: 420,
            maxHeight: 300,
            borderRadius: 16,
            border: "1px solid rgba(255,255,255,0.2)",
            background: "rgba(16,22,34,0.92)",
            boxShadow: "0 18px 56px rgba(0,0,0,0.5)",
            padding: 12,
            overflowY: "auto",
            zIndex: 20,
          }}
        >
          <div
            style={{
              fontSize: 13,
              fontWeight: 600,
              color: "#eef4ff",
              marginBottom: 8,
            }}
          >
            {stack.name}
          </div>
          <div
            style={{
              display: "grid",
              gridTemplateColumns: "repeat(4, 1fr)",
              gap: 8,
            }}
          >
            {stack.items.map((s) => (
              <button
                key={s.path}
                title={s.path}
                onClick={() => {
                  if (s.isDir) {
                    void invoke("shell_open", { path: s.path }).catch(() => undefined);
                  } else {
                    void invoke("shell_open", { path: s.path }).catch(() => undefined);
                  }
                  setStack(null);
                }}
                style={{
                  border: "none",
                  background: "transparent",
                  color: "#dbe7fb",
                  cursor: "pointer",
                  padding: 6,
                  borderRadius: 8,
                  display: "flex",
                  flexDirection: "column",
                  alignItems: "center",
                  gap: 4,
                }}
              >
                <IconImg p={s.icon} size={40} />
                <span
                  style={{
                    fontSize: 10.5,
                    whiteSpace: "nowrap",
                    overflow: "hidden",
                    textOverflow: "ellipsis",
                    maxWidth: "100%",
                  }}
                >
                  {s.name}
                </span>
              </button>
            ))}
          </div>
        </div>
      )}

      {/* The capsule — the system acrylic (DWM SystemBackdrop) does the
          frosting; this layer stays nearly transparent. */}
      <div
        ref={capsuleRef}
        onMouseLeave={() => setHover(null)}
        style={{
          margin: "0 10px 4px",
          height: 84,
          borderRadius: 22,
          background:
            "linear-gradient(180deg, rgba(18,26,40,0.55), rgba(10,15,24,0.62))",
          border: "1px solid rgba(255,255,255,0.22)",
          boxShadow: "0 12px 40px rgba(0,0,0,0.30)",
          display: "flex",
          alignItems: "flex-end",
          gap: 6,
          padding: "0 14px 8px",
          overflow: "visible",
        }}
      >
        {/* Pinned */}
        {items.map((it, i) => (
          <button
            key={it.path}
            id={`pin-${i}`}
            title={`${it.name} — 右键移除`}
            onClick={() => {
              // Folders open their stack; files launch.
              const isDir = !/\.[a-z0-9]+$/i.test(it.path) || /\\$|\/$/.test(it.path);
              if (isDir) {
                void openStack(it);
              } else {
                void invoke("shell_open", { path: it.path }).catch(() => undefined);
              }
            }}
            onContextMenu={(e) => {
              e.preventDefault();
              void invoke("dock_remove", { index: i })
                .then(() => loadPinned())
                .catch(() => undefined);
            }}
            onMouseEnter={() => setHover(`p${i}`)}
            onMouseLeave={() => setHover(null)}
            style={{
              flexShrink: 0,
              border: "none",
              background: "transparent",
              cursor: "pointer",
              padding: 0,
              position: "relative",
              transform: hover === `p${i}` ? "scale(1.16) translateY(-6px)" : "scale(1)",
              transition: "transform 0.16s ease",
            }}
          >
            <IconImg p={it.icon} />
            {hover === `p${i}` && <span style={label}>{it.name}</span>}
          </button>
        ))}
        <button
          id="pin-add"
          title="添加应用到 Dock"
          onClick={() => void addApps()}
          onMouseEnter={() => setHover("add")}
          onMouseLeave={() => setHover(null)}
          style={{
            flexShrink: 0,
            border: "1.5px dashed rgba(255,255,255,0.35)",
            background: "rgba(255,255,255,0.06)",
            color: "#cfe0ff",
            borderRadius: 12,
            width: ICON,
            height: ICON,
            fontSize: 22,
            cursor: "pointer",
            position: "relative",
            transform: hover === "add" ? "scale(1.16) translateY(-6px)" : "scale(1)",
              transition: "transform 0.16s ease",
          }}
        >
          +
          {hover === "add" && <span style={label}>添加应用</span>}
        </button>

        {/* Separator */}
        <div
          style={{
            width: 1,
            height: 46,
            background: "rgba(255,255,255,0.2)",
            margin: "0 6px",
            flexShrink: 0,
            alignSelf: "center",
          }}
        />

        {/* Running windows */}
        {running.map((r, i) => (
          <button
            key={r.hwnd}
            id={`run-${r.hwnd}`}
            title={`${r.title} — 点击预览 · 右键关闭`}
            onClick={() => {
              if (expanded) collapseTray();
              else expandTray(running);
            }}
            onContextMenu={(e) => {
              e.preventDefault();
              void invoke("close_window", { hwnd: r.hwnd })
                .then(() => loadRunning())
                .catch(() => undefined);
            }}
            onMouseEnter={() => {
              setHover(`r${r.hwnd}`);
              const el = document.getElementById(`run-${r.hwnd}`);
              const cx = el ? el.getBoundingClientRect().left + el.offsetWidth / 2 : 0;
              scheduleWinPreview(r, cx);
            }}
            onMouseLeave={() => {
              setHover(null);
              cancelWinPreview();
            }}
            style={{
              flexShrink: 0,
              border: "none",
              background: "transparent",
              cursor: "pointer",
              padding: 0,
              position: "relative",
              opacity: r.minimized ? 0.55 : 1,
              transform: hover === `r${r.hwnd}` ? "scale(1.16) translateY(-6px)" : "scale(1)",
              transition: "transform 0.16s ease",
            }}
          >
            <IconImg p={r.icon} size={ICON - 6} />
            <span style={dot} />
            {hover === `r${r.hwnd}` && <span style={label}>{r.title}</span>}
          </button>
        ))}

        {/* System area: battery + clock */}
        <div
          style={{
            marginLeft: "auto",
            flexShrink: 0,
            display: "flex",
            alignItems: "center",
            gap: 10,
            padding: "0 6px 6px 14px",
            color: "#e8eef7",
            alignSelf: "center",
          }}
        >
          {battery.available && (
            <span style={{ fontSize: 13, display: "flex", alignItems: "center", gap: 4 }}>
              {battery.ac ? "🔌" : "🔋"}
              {battery.percent !== undefined ? `${battery.percent}%` : ""}
            </span>
          )}
          <div style={{ textAlign: "center", lineHeight: 1.15 }}>
            <div style={{ fontSize: 16, fontWeight: 600 }}>{clock}</div>
            <div style={{ fontSize: 10, opacity: 0.75 }}>
              {new Date().toLocaleDateString("zh-CN", { month: "numeric", day: "numeric" })}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}

createRoot(document.getElementById("root")!).render(<Dock />);
