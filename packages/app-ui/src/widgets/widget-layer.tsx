// Interactive desktop-widget layer — rendered inside the wallpaper window,
// above the wallpaper and below the boxes. Same trick as `boxes-layer`:
// rects go to Rust and only widget pixels capture the mouse.
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type React from "react";
import {
  DEFAULT_THEME,
  RECTS_DEBOUNCE,
  SAVE_DEBOUNCE,
  WidgetLightContext,
  WidgetThemeContext,
  WIDGET_STYLES,
  accentOf,
  isInteractiveTarget,
  kindMeta,
  snapRect,
  styleOf,
  type DesktopWidget,
  type Rect,
  type WidgetTheme,
  type WidgetsPayload,
} from "./model";
import { WidgetPanel, type BodyProps } from "./Panel";
import { ClockWidget } from "./ClockWidget";
import { WeatherWidget } from "./WeatherWidget";
import { SysMonWidget } from "./SysMonWidget";
import { CalendarWidget } from "./CalendarWidget";
import { NoteWidget } from "./NoteWidget";
import { MediaWidget } from "./MediaWidget";
import { CountdownWidget } from "./CountdownWidget";
import { LauncherWidget } from "./LauncherWidget";
import "./widgets.css";

type Ctx = { id: string; x: number; y: number } | null;

function bodyFor(widget: DesktopWidget, props: BodyProps) {
  switch (widget.kind) {
    case "clock":
      return <ClockWidget {...props} />;
    case "weather":
      return <WeatherWidget {...props} />;
    case "sysmon":
      return <SysMonWidget {...props} />;
    case "calendar":
      return <CalendarWidget {...props} />;
    case "note":
      return <NoteWidget {...props} />;
    case "media":
      return <MediaWidget {...props} />;
    case "countdown":
      return <CountdownWidget {...props} />;
    case "launcher":
      return <LauncherWidget {...props} />;
    default:
      return (
        <div className="nw-empty">
          <span className="nw-empty-glyph">▣</span>
          <div>
            <div className="nw-empty-title">未知组件类型</div>
            <div className="nw-empty-hint">{widget.kind}</div>
          </div>
        </div>
      );
  }
}

export function WidgetsLayer({ enabled, light }: { enabled: boolean; light?: boolean }) {
  const [widgets, setWidgets] = useState<DesktopWidget[]>([]);
  const [theme, setTheme] = useState<WidgetTheme>(DEFAULT_THEME);
  const [ctx, setCtx] = useState<Ctx>(null);
  const [liveId, setLiveId] = useState<string | null>(null);
  const saveTimer = useRef<number | null>(null);
  const rectsTimer = useRef<number | null>(null);
  const dragRef = useRef<{ id: string; x: number; y: number; w: number; h: number } | null>(
    null,
  );
  const widgetsRef = useRef<DesktopWidget[]>(widgets);
  const themeRef = useRef(theme);
  widgetsRef.current = widgets;
  themeRef.current = theme;

  const load = useCallback(async () => {
    try {
      const r = await invoke<WidgetsPayload>("widgets_get");
      // Keep hidden widgets in state: a save from this layer writes the whole
      // list, so filtering here would silently delete what the panel hid.
      setWidgets(r.widgets ?? []);
      if (r.settings) setTheme({ ...DEFAULT_THEME, ...r.settings });
    } catch {
      /* first run */
    }
  }, []);

  const persist = useCallback((next: DesktopWidget[]) => {
    if (saveTimer.current) window.clearTimeout(saveTimer.current);
    saveTimer.current = window.setTimeout(() => {
      saveTimer.current = null;
      void invoke("widgets_save", {
        widgets: { widgets: next, layerEnabled: true },
      }).catch(() => undefined);
    }, SAVE_DEBOUNCE);
  }, []);

  const patchWidget = useCallback(
    (id: string, patch: Partial<DesktopWidget>, save = true) => {
      setWidgets((prev) => {
        const next = prev.map((w) => (w.id === id ? { ...w, ...patch } : w));
        if (save) persist(next);
        return next;
      });
    },
    [persist],
  );

  useEffect(() => {
    void load();
    const un = listen("widgets://changed", () => {
      // An echo while a panel is being dragged must not rewind its geometry.
      if (dragRef.current) return;
      if (saveTimer.current) {
        window.clearTimeout(saveTimer.current);
        saveTimer.current = null;
      }
      void load();
    });
    const unState = listen<{ layerEnabled?: boolean }>("widgets://state", (e) => {
      if (e.payload?.layerEnabled === true) void load();
    });
    const unDisplay = listen("nextdesktop://display", () => void load());
    return () => {
      void un.then((f) => f());
      void unState.then((f) => f());
      void unDisplay.then((f) => f());
    };
  }, [load]);

  // Hit-test rects. A click-through widget is painted but deliberately absent:
  // that is what "鼠标穿透" means for the user.
  useEffect(() => {
    if (rectsTimer.current) window.clearTimeout(rectsTimer.current);
    rectsTimer.current = window.setTimeout(() => {
      const rects: Rect[] = enabled
        ? widgets
            .filter((w) => w.visible !== false && !w.clickThrough)
            .map((w) => ({ x: w.x, y: w.y, w: w.w, h: w.h }))
        : [];
      window.__nextdesktopWidgetRects = rects;
      void invoke("widgets_report_rects", { rects }).catch(() => undefined);
    }, RECTS_DEBOUNCE);
  }, [widgets, enabled]);

  useEffect(
    () => () => {
      window.__nextdesktopWidgetRects = [];
      void invoke("widgets_report_rects", { rects: [] }).catch(() => undefined);
      void invoke("boxes_set_interactive_override", { on: false }).catch(() => undefined);
    },
    [],
  );

  // Popups reach outside every panel rect, so the whole layer stays
  // interactive while one is up (same rule as the boxes context menu).
  const menuOpen = ctx !== null;
  useEffect(() => {
    void invoke("boxes_set_menu_open", { on: menuOpen }).catch(() => undefined);
  }, [menuOpen]);
  useEffect(
    () => () => {
      void invoke("boxes_set_menu_open", { on: false }).catch(() => undefined);
    },
    [],
  );

  const beginMove = useCallback(
    (e: React.PointerEvent, w: DesktopWidget) => {
      if (e.button !== 0 || w.locked || ctx) return;
      if (isInteractiveTarget(e.target)) return;
      e.preventDefault();
      e.stopPropagation();
      setCtx(null);
      setLiveId(w.id);
      void invoke("boxes_set_interactive_override", { on: true }).catch(() => undefined);
      const sx = e.clientX;
      const sy = e.clientY;
      const ox = w.x;
      const oy = w.y;
      dragRef.current = { id: w.id, x: ox, y: oy, w: w.w, h: w.h };
      let raf = 0;
      let mx = sx;
      let my = sy;
      const flush = () => {
        raf = 0;
        const nx = Math.max(0, ox + (mx - sx));
        const ny = Math.max(0, oy + (my - sy));
        dragRef.current = { id: w.id, x: nx, y: ny, w: w.w, h: w.h };
        patchWidget(w.id, { x: nx, y: ny }, false);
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
        let fx = Math.max(0, ox + (mx - sx));
        let fy = Math.max(0, oy + (my - sy));
        if (themeRef.current.snap) {
          const others = widgetsRef.current
            .filter((b) => b.id !== w.id && b.visible !== false)
            .map((b) => ({ x: b.x, y: b.y, w: b.w, h: b.h }));
          const snapped = snapRect(fx, fy, w.w, w.h, others, {
            w: window.innerWidth,
            h: window.innerHeight,
          });
          fx = snapped.x;
          fy = snapped.y;
        }
        setWidgets((prev) => {
          const next = prev.map((b) => (b.id === w.id ? { ...b, x: fx, y: fy } : b));
          persist(next);
          return next;
        });
        setLiveId(null);
        dragRef.current = null;
        void invoke("boxes_set_interactive_override", { on: false }).catch(() => undefined);
      };
      window.addEventListener("pointermove", onMove);
      window.addEventListener("pointerup", onUp);
    },
    [ctx, patchWidget, persist],
  );

  const beginResize = useCallback(
    (e: React.PointerEvent, w: DesktopWidget) => {
      if (e.button !== 0 || w.locked) return;
      e.preventDefault();
      e.stopPropagation();
      const meta = kindMeta(w.kind);
      const sx = e.clientX;
      const sy = e.clientY;
      const ow = w.w;
      const oh = w.h;
      setLiveId(w.id);
      void invoke("boxes_set_interactive_override", { on: true }).catch(() => undefined);
      let raf = 0;
      let mx = sx;
      let my = sy;
      const flush = () => {
        raf = 0;
        const nw = Math.max(meta.minW, ow + (mx - sx));
        const nh = Math.max(meta.minH, oh + (my - sy));
        patchWidget(w.id, { w: nw, h: nh }, false);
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
        const nw = Math.max(meta.minW, ow + (ev.clientX - sx));
        const nh = Math.max(meta.minH, oh + (ev.clientY - sy));
        setWidgets((prev) => {
          const next = prev.map((b) => (b.id === w.id ? { ...b, w: nw, h: nh } : b));
          persist(next);
          return next;
        });
        setLiveId(null);
        dragRef.current = null;
        void invoke("boxes_set_interactive_override", { on: false }).catch(() => undefined);
      };
      window.addEventListener("pointermove", onMove);
      window.addEventListener("pointerup", onUp);
    },
    [patchWidget, persist],
  );

  const menuWidget = useMemo(
    () => (ctx ? widgets.find((w) => w.id === ctx.id) ?? null : null),
    [ctx, widgets],
  );

  const act = (fn: () => void) => {
    fn();
    setCtx(null);
  };

  if (!enabled) return null;

  const visible = widgets.filter((w) => w.visible !== false);

  return (
    <WidgetThemeContext.Provider value={theme}>
      <WidgetLightContext.Provider value={light === true}>
        <div className="nw-layer">
          {visible.map((w) => {
            const onOptions = (patch: Record<string, unknown>) =>
              patchWidget(w.id, { options: { ...(w.options ?? {}), ...patch } });
            return (
              <WidgetPanel
                key={w.id}
                widget={w}
                theme={theme}
                light={light === true}
                live={liveId === w.id}
                onDragStart={(e) => beginMove(e, w)}
                onResizeStart={(e) => beginResize(e, w)}
                onMenu={(e) => {
                  e.preventDefault();
                  e.stopPropagation();
                  setCtx({ id: w.id, x: e.clientX, y: e.clientY });
                }}
              >
                {bodyFor(w, { widget: w, light: light === true, onOptions })}
              </WidgetPanel>
            );
          })}

          {ctx && menuWidget ? (
            <>
              <div
                className="nw-menu-catcher"
                onPointerDown={() => setCtx(null)}
                onContextMenu={(e) => {
                  e.preventDefault();
                  setCtx(null);
                }}
              />
              <div
                className="nw-menu"
                data-light={light ? "1" : "0"}
                style={{
                  left: Math.min(ctx.x, window.innerWidth - 210),
                  top: Math.min(ctx.y, window.innerHeight - 440),
                  // Accent bar matches the panel the menu belongs to.
                  ["--accent" as string]: accentOf(menuWidget),
                }}
                onPointerDown={(e) => e.stopPropagation()}
              >
                <div className="nw-menu-head">{kindMeta(menuWidget.kind).label}</div>
                <button
                  className="nw-menu-item"
                  onClick={() => act(() => patchWidget(menuWidget.id, { locked: !menuWidget.locked }))}
                >
                  {menuWidget.locked ? "解除固定" : "固定在桌面"}
                </button>
                <button
                  className="nw-menu-item"
                  onClick={() =>
                    act(() => patchWidget(menuWidget.id, { clickThrough: !menuWidget.clickThrough }))
                  }
                >
                  {menuWidget.clickThrough ? "恢复鼠标交互" : "鼠标穿透"}
                </button>
                <div className="nw-menu-sep" />
                <div className="nw-menu-head">造型</div>
                {WIDGET_STYLES.map((s) => (
                  <button
                    key={s.id}
                    className={`nw-menu-item${
                      styleOf(menuWidget).id === s.id ? " on" : ""
                    }`}
                    title={s.hint}
                    onClick={() =>
                      act(() => patchWidget(menuWidget.id, { style: s.id }))
                    }
                  >
                    {styleOf(menuWidget).id === s.id ? `• ${s.label}` : s.label}
                  </button>
                ))}
                <div className="nw-menu-sep" />
                <div className="nw-menu-head">不透明度</div>
                {[
                  { v: 0, label: "跟随主题" },
                  { v: 0.55, label: "半透明" },
                  { v: 0.8, label: "偏实" },
                  { v: 0.95, label: "不透明" },
                ].map((o) => (
                  <button
                    key={o.label}
                    className={`nw-menu-item${Math.abs((menuWidget.opacity || 0) - o.v) < 0.01 ? " on" : ""}`}
                    onClick={() => act(() => patchWidget(menuWidget.id, { opacity: o.v }))}
                  >
                    {o.label}
                  </button>
                ))}
                <div className="nw-menu-sep" />
                <button
                  className="nw-menu-item"
                  onClick={() =>
                    act(() => {
                      setWidgets((prev) => {
                        const w2 = prev.find((b) => b.id === menuWidget.id);
                        if (!w2) return prev;
                        const copy: DesktopWidget = {
                          ...w2,
                          id: `${w2.kind}-${Date.now()}`,
                          x: w2.x + 24,
                          y: w2.y + 24,
                        };
                        const next = [...prev, copy];
                        persist(next);
                        return next;
                      });
                    })
                  }
                >
                  复制组件
                </button>
                <button
                  className="nw-menu-item"
                  onClick={() =>
                    act(() => {
                      setWidgets((prev) => {
                        const w2 = prev.find((b) => b.id === menuWidget.id);
                        if (!w2) return prev;
                        const next = [...prev.filter((b) => b.id !== w2.id), w2];
                        persist(next);
                        return next;
                      });
                    })
                  }
                >
                  移到最上层
                </button>
                <button
                  className="nw-menu-item danger"
                  onClick={() =>
                    act(() => {
                      setWidgets((prev) => {
                        const next = prev.filter((b) => b.id !== menuWidget.id);
                        persist(next);
                        return next;
                      });
                    })
                  }
                >
                  删除组件
                </button>
              </div>
            </>
          ) : null}
        </div>
      </WidgetLightContext.Provider>
    </WidgetThemeContext.Provider>
  );
}
