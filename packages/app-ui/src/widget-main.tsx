// One desktop widget, rendered inside its own frameless transparent window.
//
// This is the Rainmeter model: the window is exactly the widget's rectangle, so
// the desktop icons around it stay visible and clickable, and the wallpaper is
// painted by the shell instead of by a full-screen engine surface.
import { createRoot } from "react-dom/client";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  DEFAULT_THEME,
  isInteractiveTarget,
  type DesktopWidget,
  type WidgetTheme,
  type WidgetsPayload,
} from "./widgets/model";
import { WidgetPanel, type BodyProps } from "./widgets/Panel";
import { ClockWidget } from "./widgets/ClockWidget";
import { WeatherWidget } from "./widgets/WeatherWidget";
import { SysMonWidget } from "./widgets/SysMonWidget";
import { CalendarWidget } from "./widgets/CalendarWidget";
import { NoteWidget } from "./widgets/NoteWidget";
import { MediaWidget } from "./widgets/MediaWidget";
import { CountdownWidget } from "./widgets/CountdownWidget";
import { LauncherWidget } from "./widgets/LauncherWidget";
import "./glass.css";
import "./widgets/widgets.css";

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
      return <div className="nw-empty">未知组件</div>;
  }
}

function WidgetWindow() {
  const id = useMemo(() => new URLSearchParams(location.search).get("id") ?? "", []);
  const [widget, setWidget] = useState<DesktopWidget | null>(null);
  const [theme, setTheme] = useState<WidgetTheme>(DEFAULT_THEME);
  // Wallpaper tone: a borderless preset paints no fill, so its type has to
  // flip to dark ink on a bright wallpaper or it disappears. The engine's
  // `theme_luma` is the same signal the dock and the pages use; the threshold
  // matches `dock_native::TONE_LIGHT_LUMA`.
  const [light, setLight] = useState(false);
  // The tone is asked for the widget's own rectangle, and that rectangle only
  // exists once the widget loaded — hence the ref instead of a dependency.
  const rectRef = useRef<[number, number, number, number] | null>(null);
  // Bumped when the appearance preset changes: the plate's colours are composed
  // into an inline background at render time, so the panel has to render again
  // after new tokens land.
  const [, setThemeTick] = useState(0);


  useEffect(() => {
    document.documentElement.style.background = "transparent";
    document.body.style.background = "transparent";
  }, []);

  const load = useCallback(async () => {
    try {
      const r = await invoke<WidgetsPayload>("widgets_get");
      if (r.settings) setTheme({ ...DEFAULT_THEME, ...r.settings });
      const w = (r.widgets ?? []).find((x) => x.id === id) ?? null;
      rectRef.current = w ? [w.x, w.y, w.w, w.h] : null;
      setWidget(w);
      if (w) {
        // Tone for this rectangle: the darker/lighter of the two is what decides
        // whether the type is white ink or dark ink.
        try {
          const luma = await invoke<number | null>("theme_luma", {
            rect: [w.x, w.y, w.w, w.h],
          });
          setLight(typeof luma === "number" && luma > 140);
        } catch {
          /* keep the last tone */
        }
      }
    } catch {
      /* keep the last good frame */
    }
  }, [id]);

  useEffect(() => {
    void load();
    const un = listen("widgets://changed", () => void load());
    return () => {
      void un.then((f) => f());
    };
  }, [load]);

  // Appearance presets: a widget window is a page of its own, so it does not
  // inherit the tokens the main window got at boot. Pull the token map once and
  // again on every preset change, so 更实 / 更透 / 跟随壁纸 move the widget
  // together with the dock instead of leaving it on the CSS defaults.
  useEffect(() => {
    const apply = (tokens: Record<string, string>) => {
      for (const [k, v] of Object.entries(tokens)) {
        document.documentElement.style.setProperty(k, v);
      }
      setThemeTick((t) => t + 1);
    };
    const fetchTheme = async () => {
      try {
        const r = await invoke<{ tokens?: Record<string, string> }>("theme_get");
        if (r?.tokens) apply(r.tokens);
      } catch {
        /* keep the glass.css defaults */
      }
    };
    void fetchTheme();
    const refreshTone = async () => {
      // Before the widget loads there is no rectangle to sample, and the
      // frame average answers a different question — it once landed after the
      // per-rect answer and flipped a dark numeral back to white.
      if (!rectRef.current) return;
      try {
        const luma = await invoke<number | null>("theme_luma", { rect: rectRef.current });
        setLight(typeof luma === "number" && luma > 140);
      } catch {
        /* keep the last tone */
      }
    };
    void refreshTone();
    const un = listen<{ tokens?: Record<string, string> }>("theme://changed", (e) => {
      if (e.payload?.tokens) apply(e.payload.tokens);
      else void fetchTheme();
      void refreshTone();
    });
    const unWp = listen("wallpaper://changed", () => void refreshTone());
    return () => {
      void un.then((f) => f());
      void unWp.then((f) => f());
    };
  }, []);

  // Click-through widgets own no input at all.
  useEffect(() => {
    if (!widget) return;
    void getCurrentWindow()
      .setIgnoreCursorEvents(widget.clickThrough)
      .catch(() => undefined);
  }, [widget?.clickThrough]);

  // Native drag: the pointer leaves the page while the window moves, so the
  // position comes back from the window, not from pointer deltas.
  useEffect(() => {
    if (!id) return;
    const win = getCurrentWindow();
    let timer: number | null = null;
    let un: (() => void) | null = null;
    void win.onMoved(({ payload }) => {
      if (timer) window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        void win
          .scaleFactor()
          .then((scale) =>
            invoke("widget_move", {
              id,
              x: Math.round(payload.x / scale),
              y: Math.round(payload.y / scale),
            }),
          )
          .catch(() => undefined);
      }, 220);
    }).then((f) => {
      un = f;
    });
    return () => {
      if (timer) window.clearTimeout(timer);
      un?.();
    };
  }, [id]);


  // Resize is a native loop, not a pointer loop: growing the window *is*
  // growing the widget, and doing that from `pointermove` (one IPC round trip
  // per frame) froze the window on the first click. The command runs its own
  // thread and persists the final size against the id in this window's label.
  const onResizeStart = useCallback((e: React.PointerEvent) => {
    e.preventDefault();
    e.stopPropagation();
    void invoke("resize_native").catch(() => undefined);
  }, []);

  if (!widget) return <div style={{ width: "100%", height: "100%" }} />;

  // Fill the window: the panel's absolute x/y belong to the old full-screen
  // layer, inside its own window the origin is (0,0).
  //
  // The opacity is passed through as-is: the panel is in `plate` mode here and
  // treats it as a multiplier on the dock's own alpha (see `WidgetPanel`), so a
  // widget and the dock are the same sheet of glass instead of two materials.
  const asked = widget.opacity > 0 ? widget.opacity : theme.opacity;
  const filled: DesktopWidget = {
    ...widget,
    x: 0,
    y: 0,
    // The panel fills the window (`fill`), so its size is the window's; these
    // values stay as the fallback for the type-scale maths in the bodies.
    w: window.innerWidth,
    h: window.innerHeight,
    locked: widget.locked,
    opacity: asked,
  };

  return (
    <WidgetPanel
      widget={filled}
      theme={theme}
      light={light}
      live={false}
      plate
      fill
      onDragStart={(e) => {
        if (widget.locked) return;
        if (isInteractiveTarget(e.target)) return;
        // Not `startDragging()`: the widget is `WS_EX_NOACTIVATE` and Windows
        // will not start a caption move for such a window, so the native
        // command drives the window under the cursor itself.
        void invoke("drag_native").catch(() => undefined);
      }}
      onResizeStart={onResizeStart}
      onMenu={() => undefined}
    >
      {bodyFor(widget, { widget, light, onOptions: () => undefined })}
    </WidgetPanel>
  );
}

createRoot(document.getElementById("root")!).render(<WidgetWindow />);
