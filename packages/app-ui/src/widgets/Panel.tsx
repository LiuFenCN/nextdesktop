// Panel chrome shared by every widget kind: glass surface, accent hairline,
// drag/resize affordances and the hover caption. Kept dumb — data lives in the
// body components, so a polling widget only re-renders itself.
import type React from "react";
import { accentOf, kindMeta, styleOf, type DesktopWidget, type WidgetTheme } from "./model";
import { plateGradient, plateRim, plateShadow } from "../plate";

type Vars = React.CSSProperties & Record<`--${string}`, string | number>;

/** Alpha of a colour, for the look of each preset. */
function withAlpha(hex: string, a: number): string {
  const h = hex.replace("#", "");
  const n = parseInt(h.length === 3 ? h.replace(/./g, "$&$&") : h, 16);
  return `rgba(${(n >> 16) & 255}, ${(n >> 8) & 255}, ${n & 255}, ${a})`;
}

export type BodyProps = {
  widget: DesktopWidget;
  light: boolean;
  onOptions: (patch: Record<string, unknown>) => void;
};

export function WidgetPanel({
  widget,
  theme,
  light,
  live,
  plate = false,
  fill = false,
  onDragStart,
  onResizeStart,
  onMenu,
  children,
}: {
  widget: DesktopWidget;
  theme: WidgetTheme;
  light: boolean;
  live: boolean;
  /**
   * Window mode: this widget is its own WebView window, so there is no desktop
   * inside it to blur and the panel has to be the plate itself. It then paints
   * the dock's sheet of glass (`.nx-plate`, tokens from `theme.rs`) instead of
   * the opacity-picked rgba, which is what made a widget read as a different
   * material than the dock beside it.
   */
  plate?: boolean;
  /** The panel is the whole window: fill it instead of taking `w`/`h`. */
  fill?: boolean;
  onDragStart: (e: React.PointerEvent) => void;
  onResizeStart: (e: React.PointerEvent) => void;
  onMenu: (e: React.MouseEvent) => void;
  children: React.ReactNode;
}) {
  // Per-widget opacity wins over the shared theme (Rainmeter skins also ship
  // a per-skin transparency switch). Light tone needs a taller floor or the
  // panel disappears into a white wallpaper.
  const alpha = widget.opacity > 0 ? widget.opacity : theme.opacity;
  const background = light
    ? `rgba(250, 252, 255, ${Math.min(0.94, alpha * 0.82 + 0.24)})`
    : `rgba(12, 18, 28, ${alpha})`;

  const preset = styleOf(widget);
  const accent = accentOf(widget);
  const radius =
    preset.radius === "half"
      ? Math.round(widget.h / 2)
      : preset.radius === "circle"
        ? "50%"
        : preset.radius;

  // Standalone window: the plate paints itself from the dock's tokens, and
  // the user's transparency becomes a multiplier on the dock's alpha (1 at
  // the 0.72 default) instead of an independent rgba value.
  const glass = plateGradient(Math.min(1.35, Math.max(0.6, alpha / 0.72)));
  const glassLook: React.CSSProperties = {
    background: glass,
    borderColor: plateRim(),
    boxShadow: plateShadow(),
    backdropFilter: "none",
    WebkitBackdropFilter: "none",
  };
  const layerLook: React.CSSProperties = {
    background,
    borderColor: light ? "rgba(22, 36, 58, 0.14)" : "rgba(var(--fg-rgb), 0.12)",
    backdropFilter: `blur(${theme.blur}px) saturate(1.3)`,
    WebkitBackdropFilter: `blur(${theme.blur}px) saturate(1.3)`,
    boxShadow: theme.shadow
      ? light
        ? "0 16px 34px rgba(30, 45, 70, 0.18), inset 0 1px 0 rgba(var(--fg-rgb),0.7)"
        : "0 18px 44px rgba(0, 0, 0, 0.34), inset 0 1px 0 rgba(var(--fg-rgb),0.13)"
      : "inset 0 1px 0 rgba(var(--fg-rgb),0.10)",
  };

  /** Chrome per design language. Everything here is pure paint — geometry,
   *  hit rects and dragging are untouched, so a new look cannot break the
   *  layer. The ornament layer (`nw-orn`) is drawn by CSS per preset: brackets
   *  and a tick scale for the HUD, a vernier ring for the quantum face, rules
   *  for the paper press, nothing for the Swiss and the glass. */
  const look = ((): React.CSSProperties => {
    switch (preset.id) {
      case "swiss":
        // Type only: no fill, no border, no shadow. The wallpaper is the paper.
        return {
          background: "transparent",
          borderColor: "transparent",
          boxShadow: "none",
          backdropFilter: "none",
          WebkitBackdropFilter: "none",
        };
      case "hud":
        return {
          background: "rgba(4, 9, 13, 0.82)",
          borderColor: withAlpha(accent, 0.42),
          boxShadow: `inset 0 0 0 1px rgba(0,0,0,0.65), inset 0 0 34px ${withAlpha(accent, 0.07)}`,
          backdropFilter: "none",
          WebkitBackdropFilter: "none",
        };
      case "press": {
        // A sheet of stock, not a window: warm paper that stays readable on a
        // dark wallpaper too, with ink and a single vermilion accent.
        const tint = light ? 0.96 : 0.94;
        return {
          background: `rgba(245, 241, 232, ${tint})`,
          borderColor: "rgba(26, 22, 18, 0.16)",
          boxShadow: "0 10px 26px rgba(20, 16, 12, 0.16), inset 0 1px 0 rgba(var(--fg-rgb),0.6)",
          backdropFilter: "none",
          WebkitBackdropFilter: "none",
        };
      }
      case "moss":
        return {
          background:
            "radial-gradient(120% 100% at 50% 0%, rgba(9, 34, 54, 0.95), rgba(2, 9, 17, 0.97) 62%)",
          borderColor: withAlpha(accent, 0.5),
          boxShadow: `inset 0 0 40px ${withAlpha(accent, 0.12)}, 0 0 26px ${withAlpha(accent, 0.16)}, 0 14px 34px rgba(0,0,0,0.45)`,
          backdropFilter: "none",
          WebkitBackdropFilter: "none",
        };
      default:
        return plate
          ? { ...glassLook, borderRadius: radius }
          : { ...layerLook, borderRadius: radius };
    }
  })();

  // Which ink this design language needs. Glass, HUD and the quantum face
  // paint their own dark surface, so they keep bright type even on a bright
  // wallpaper; the paper press is a light sheet and always uses ink; only the
  // fill-less Swiss look has to read the wallpaper tone.
  const inkLight = preset.id === "press" ? true : preset.id === "swiss" ? light : false;

  const ink =
    preset.id === "hud"
      ? "#d8ecf7"
      : preset.id === "moss"
        ? "#a9ecff"
        : preset.id === "press"
          ? "#1a1712"
          : inkLight
            ? "#101a28"
            : "#f7fbff";

  // Inside its own window the panel *is* the window: filling it keeps the
  // resize handle pinned to the real bottom-right corner while the window is
  // being dragged, and lets the type scale from `vw`/`vh` (window = viewport)
  // instead of waiting for a config round trip.
  const style: Vars = {
    left: fill ? 0 : widget.x,
    top: fill ? 0 : widget.y,
    width: fill ? "100%" : widget.w,
    height: fill ? "100%" : widget.h,
    color: ink,
    "--accent": accent,
    "--nw-radius": typeof radius === "number" ? `${radius}px` : radius,
    ...look,
  };

  return (
    <div
      className={`nw-panel nw-s-${preset.id}${plate ? " nx-plate" : ""}${live ? " live" : ""}${
        widget.locked ? " locked" : ""
      }`}
      data-light={inkLight ? "1" : "0"}
      data-style={preset.id}
      style={style}
      onPointerDown={onDragStart}
      onContextMenu={onMenu}
    >
      <div className="nw-accent" aria-hidden />
      <div className="nw-orn" aria-hidden />
      <div className="nw-body">{children}</div>
      {theme.labels && preset.id !== "swiss" ? (
        <div className="nw-kind">{kindMeta(widget.kind).label}</div>
      ) : null}
      {!widget.locked ? (
        <div
          className="nw-resize"
          data-no-drag
          title="拖动改变大小"
          onPointerDown={onResizeStart}
        />
      ) : null}
    </div>
  );
}

/** Circular meter — CircuitousTwo / Big Sur style. */
export function Ring({
  percent,
  caption,
  size = 66,
}: {
  percent: number;
  caption?: string;
  size?: number;
}) {
  const p = Math.max(0, Math.min(100, Number.isFinite(percent) ? percent : 0));
  const r = 24;
  const c = 2 * Math.PI * r;
  return (
    <div className="nw-ring" style={{ width: size }}>
      <svg viewBox="0 0 60 60" width={size} height={size} aria-hidden>
        <circle cx="30" cy="30" r={r} fill="none" stroke="currentColor" strokeOpacity="0.14" strokeWidth="6" />
        <circle
          cx="30"
          cy="30"
          r={r}
          fill="none"
          stroke="var(--accent)"
          strokeWidth="6"
          strokeLinecap="round"
          strokeDasharray={c}
          strokeDashoffset={c * (1 - p / 100)}
          transform="rotate(-90 30 30)"
          style={{ transition: "stroke-dashoffset 420ms cubic-bezier(.22,1,.36,1)" }}
        />
      </svg>
      <div className="nw-ring-num">
        {Math.round(p)}
        <span>%</span>
      </div>
      {caption ? <div className="nw-ring-cap">{caption}</div> : null}
    </div>
  );
}

/** Horizontal fill bar used for disk / battery. */
export function Bar({ percent, label, value }: { percent: number; label: string; value: string }) {
  const p = Math.max(0, Math.min(100, Number.isFinite(percent) ? percent : 0));
  return (
    <div className="nw-bar">
      <div className="nw-bar-head">
        <span>{label}</span>
        <span className="nw-bar-val">{value}</span>
      </div>
      <div className="nw-bar-track">
        <div className="nw-bar-fill" style={{ width: `${p}%` }} />
      </div>
    </div>
  );
}
