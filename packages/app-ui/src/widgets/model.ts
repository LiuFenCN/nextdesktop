// Shared model for the desktop widget layer. Geometry is CSS px in
// wallpaper-window coordinates, exactly like `boxes/model.ts`, because both
// layers are hit-tested by the same Rust worker.
import { createContext } from "react";

export type WidgetKind =
  | "clock"
  | "weather"
  | "sysmon"
  | "calendar"
  | "note"
  | "media"
  | "countdown"
  | "launcher";

export type DesktopWidget = {
  id: string;
  kind: WidgetKind | string;
  x: number;
  y: number;
  w: number;
  h: number;
  /** "" = theme default accent. */
  accent: string;
  /** Chrome preset id — see `WIDGET_STYLES`. "" / unknown = the glass plate. */
  style?: string;
  visible: boolean;
  /** Pinned: no drag, no resize, no accidental moves. */
  locked: boolean;
  /** Painted but never captures the mouse (not part of the hit rects). */
  clickThrough: boolean;
  /** 0 = follow the layer theme. */
  opacity: number;
  options: Record<string, unknown>;
};

/** Chrome presets. These are not skin swaps: each one is a design language —
 *  its own type scale, its own ornament, its own idea of what a widget is.
 *  A Rainmeter desk looks hand-made because one skin owns a whole look; six
 *  frames around the same layout looks like a dashboard of windows.
 *
 *  Deliberately data: the context menu and the settings gallery both read this
 *  list, so a new preset is one entry plus its rule block in `widgets.css`. */
export type WidgetStyle = {
  id: string;
  label: string;
  hint: string;
  /** Corner radius in CSS px, or a ratio of the panel height (`0.5` = pill). */
  radius: number | "half" | "circle";
};

export const WIDGET_STYLES: WidgetStyle[] = [
  {
    id: "swiss",
    label: "极简",
    hint: "没有底板：超细巨大数字，分钟降一档灰度，日期压在小字距标签下",
    radius: 0,
  },
];

/** What older builds wrote into `style` — and what this build's own earlier
 *  preset list used. Every one of them now lands on the single design: the
 *  clock is the only widget left, and it has one look. */
const LEGACY_STYLE: Record<string, string> = {
  plate: "swiss",
  bare: "swiss",
  capsule: "swiss",
  ring: "swiss",
  hairline: "swiss",
  lcd: "swiss",
  glass: "swiss",
  hud: "swiss",
  press: "swiss",
  moss: "swiss",
};

export const DEFAULT_STYLE = "swiss";

export function styleOf(w: Pick<DesktopWidget, "style"> | null | undefined): WidgetStyle {
  const id = w?.style ? LEGACY_STYLE[w.style] ?? w.style : "";
  return WIDGET_STYLES.find((s) => s.id === id) ?? WIDGET_STYLES[0];
}

export type WidgetTheme = {
  opacity: number;
  blur: number;
  shadow: boolean;
  snap: boolean;
  labels: boolean;
};

export type WidgetsPayload = {
  layerEnabled?: boolean;
  settings?: Partial<WidgetTheme>;
  widgets?: DesktopWidget[];
};

export type WidgetsFile = {
  layerEnabled: boolean;
  settings: WidgetTheme;
  widgets: DesktopWidget[];
};

export type Rect = { x: number; y: number; w: number; h: number };

export const DEFAULT_THEME: WidgetTheme = {
  opacity: 0.68,
  blur: 16,
  shadow: true,
  snap: true,
  labels: true,
};

export const DEFAULT_ACCENT = "#4f9dff";

export const SAVE_DEBOUNCE = 300;
export const RECTS_DEBOUNCE = 120;

/** Bounds per kind: the panel is free-form, but smaller than this it stops
 *  being readable (Rainmeter skins have the same floor). */
export type KindMeta = {
  label: string;
  hint: string;
  w: number;
  h: number;
  minW: number;
  minH: number;
  glyph: string;
};

export const KIND_META: Record<WidgetKind, KindMeta> = {
  clock: {
    label: "时钟",
    hint: "大号时间 + 星期日期，可切换表盘",
    w: 300,
    h: 150,
    minW: 180,
    minH: 110,
    glyph: "◷",
  },
  weather: {
    label: "天气",
    hint: "复用引擎已缓存的 Open-Meteo 读数",
    w: 300,
    h: 160,
    minW: 220,
    minH: 130,
    glyph: "☁",
  },
  sysmon: {
    label: "系统监控",
    hint: "CPU / 内存 / 磁盘 / 电量环形仪表",
    w: 320,
    h: 210,
    minW: 240,
    minH: 170,
    glyph: "▤",
  },
  calendar: {
    label: "日历",
    hint: "当月网格，今天以强调色标出",
    w: 300,
    h: 250,
    minW: 240,
    minH: 200,
    glyph: "▦",
  },
  note: {
    label: "便签",
    hint: "桌面随手记，自动保存",
    w: 280,
    h: 210,
    minW: 180,
    minH: 140,
    glyph: "✎",
  },
  media: {
    label: "媒体",
    hint: "正在播放 + 音量与传输键",
    w: 320,
    h: 150,
    minW: 240,
    minH: 120,
    glyph: "♪",
  },
  countdown: {
    label: "倒计时",
    hint: "距离目标日期还有多久",
    w: 280,
    h: 160,
    minW: 200,
    minH: 120,
    glyph: "⏳",
  },
  launcher: {
    label: "启动器",
    hint: "桌面快捷入口，点击直接打开",
    w: 240,
    h: 220,
    minW: 160,
    minH: 160,
    glyph: "▣",
  },
};

/** Gallery order. The desk itself only carries a clock now, but the panel lets
 *  a user add the rest back (weather / system / calendar / note / media /
 *  countdown / launcher) whenever they want one. */
export const KIND_ORDER: WidgetKind[] = [
  "clock",
  "weather",
  "sysmon",
  "calendar",
  "note",
  "media",
  "countdown",
  "launcher",
];

export function kindMeta(kind: string): KindMeta {
  return KIND_META[kind as WidgetKind] ?? KIND_META.clock;
}

export function accentOf(w: Pick<DesktopWidget, "accent">): string {
  return /^#[0-9a-fA-F]{6}$/.test(w.accent) ? w.accent : DEFAULT_ACCENT;
}

export function isTethered(w: DesktopWidget): boolean {
  return w.visible !== false;
}

/** Compare every field the layer paints, so an echo with no real change keeps
 *  the old array identity (no re-render of a polling widget). */
export function sameWidget(a: DesktopWidget, b: DesktopWidget): boolean {
  return (
    a.id === b.id &&
    a.kind === b.kind &&
    a.x === b.x &&
    a.y === b.y &&
    a.w === b.w &&
    a.h === b.h &&
    a.accent === b.accent &&
    (a.style ?? "") === (b.style ?? "") &&
    a.visible === b.visible &&
    a.locked === b.locked &&
    a.clickThrough === b.clickThrough &&
    a.opacity === b.opacity &&
    JSON.stringify(a.options ?? {}) === JSON.stringify(b.options ?? {})
  );
}

/** Light-wallpaper tone, shared with the boxes layer. */
export const WidgetLightContext = createContext(false);

export const WidgetThemeContext = createContext<WidgetTheme>(DEFAULT_THEME);

/** Default options per kind — the single source both the panel gallery and
 *  Rust's starter set agree with. */
export function defaultOptions(kind: WidgetKind): Record<string, unknown> {
  switch (kind) {
    case "clock":
      return { seconds: false, date: true, format: "24h", face: "digital" };
    case "weather":
      return {};
    case "sysmon":
      return { disk: true, battery: true };
    case "calendar":
      return {};
    case "note":
      return { text: "", title: "桌面便签" };
    case "media":
      return {};
    case "countdown":
      return {
        target: toLocalInput(new Date(new Date().getFullYear() + 1, 0, 1)),
        label: "元旦",
      };
    case "launcher":
      return { items: [] };
  }
}

export function toLocalInput(d: Date): string {
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/** A fresh panel for the gallery. `index` cascades the position so several
 *  additions do not land on top of each other. */
export function makeWidget(kind: WidgetKind, index: number): DesktopWidget {
  const meta = KIND_META[kind];
  return {
    id: `${kind}-${Date.now().toString(36)}-${index}`,
    kind,
    x: 60 + ((index * 36) % 280),
    y: 60 + ((index * 30) % 220),
    w: meta.w,
    h: meta.h,
    accent: "",
    style: DEFAULT_STYLE,
    visible: true,
    locked: false,
    clickThrough: false,
    opacity: 0,
    options: defaultOptions(kind),
  };
}

/** Layer state the panel and the wallpaper page both need. */
export type WidgetsState = {
  layerEnabled: boolean;
  settings: WidgetTheme;
};

export const SNAP_GRID = 8;
export const EDGE_SNAP = 18;
export const SIBLING_SNAP = 6;

/** Snap a dragged rect to the grid, the screen edges and neighbour edges.
 *  `others` are the rects of the widgets not being dragged. */
export function snapRect(
  x: number,
  y: number,
  w: number,
  h: number,
  others: Rect[],
  viewport: { w: number; h: number },
  grid = SNAP_GRID,
): { x: number; y: number } {
  let nx = Math.round(x / grid) * grid;
  let ny = Math.round(y / grid) * grid;

  // Screen edges carry the strongest pull: a widget flush with the corner is
  // what a Rainmeter user expects from "snap to edges".
  if (Math.abs(nx) < EDGE_SNAP) nx = 0;
  if (Math.abs(ny) < EDGE_SNAP) ny = 0;
  if (Math.abs(viewport.w - (nx + w)) < EDGE_SNAP) nx = viewport.w - w;
  if (Math.abs(viewport.h - (ny + h)) < EDGE_SNAP) ny = viewport.h - h;

  // Neighbour alignment: left/right/top/bottom within a few px.
  for (const r of others) {
    if (Math.abs(nx - r.x) < SIBLING_SNAP) nx = r.x;
    if (Math.abs(nx + w - (r.x + r.w)) < SIBLING_SNAP) nx = r.x + r.w - w;
    if (Math.abs(ny - r.y) < SIBLING_SNAP) ny = r.y;
    if (Math.abs(ny + h - (r.y + r.h)) < SIBLING_SNAP) ny = r.y + r.h - h;
  }
  return { x: Math.max(-w + 40, nx), y: Math.max(0, ny) };
}

/** True when a pointerdown landed on something the widget owns (button,
 *  textarea, input, slider...). Those must not start a panel drag. */
export function isInteractiveTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  return !!target.closest(
    "button, input, textarea, select, a, [data-no-drag], [contenteditable='true']",
  );
}

export const WEEKDAYS = ["周一", "周二", "周三", "周四", "周五", "周六", "周日"];

export function pad(n: number): string {
  return n < 10 ? `0${n}` : String(n);
}

export function formatUptime(sec: number): string {
  const d = Math.floor(sec / 86400);
  const h = Math.floor((sec % 86400) / 3600);
  const m = Math.floor((sec % 3600) / 60);
  if (d > 0) return `${d}天 ${h}小时`;
  if (h > 0) return `${h}小时 ${m}分`;
  return `${m}分`;
}

// Rects are exposed for the rain renderer, same as the boxes layer.
declare global {
  interface Window {
    __nextdesktopWidgetRects?: Rect[];
  }
}
