/**
 * DeskMakeover-style desktop organizer zones.
 * Geometry is authored in HALF-CELL units on a screen grid (port of
 * DeskMakeover zone-math / zone-presets / ZoneDto).
 */

export type ZoneTone = "Auto" | "Light" | "Dark";
export type ZoneMaterial =
  | "Frost"
  | "LiquidGlass"
  | "Fluted"
  | "Paper"
  | "Brushed"
  | "Outline";
export type ZoneTitleStyle = "None" | "Etched" | "Chip" | "Bare" | "Bar";
export type TitleSize = "S" | "M" | "L";

export interface ZoneDto {
  id: string;
  cellX: number;
  cellY: number;
  cellsWide: number;
  cellsTall: number;
  title: string;
  emoji: string | null;
  accent: string | null;
  tone: ZoneTone;
  material: ZoneMaterial;
  titleStyle: ZoneTitleStyle;
  shadow: boolean;
  fillOpacity: number | null;
  cornerRadius: number;
  titleSize: TitleSize;
  fontFamily: string | null;
}

export interface ZoneRect {
  cellX: number;
  cellY: number;
  cellsWide: number;
  cellsTall: number;
}

export interface ZoneGridInfo {
  columns: number;
  rows: number;
  screenWidth: number;
  screenHeight: number;
  cellWidth: number;
  cellHeight: number;
  originX: number;
  originY: number;
}

export type HandleId = "n" | "s" | "e" | "w" | "ne" | "nw" | "se" | "sw";

export const MIN_CELLS = 2;

export const ACCENT_PALETTE = [
  "#D9973B",
  "#7FA678",
  "#4FA396",
  "#C96F4A",
  "#C56B85",
  "#8C8578",
] as const;

export const MATERIAL_OPACITY: Record<ZoneMaterial, number> = {
  Frost: 0.76,
  Outline: 0.05,
  LiquidGlass: 0.18,
  Fluted: 0.55,
  Paper: 0.94,
  Brushed: 0.9,
};

export const MATERIAL_RADIUS: Record<ZoneMaterial, number> = {
  Frost: 20,
  Outline: 20,
  LiquidGlass: 44,
  Fluted: 22,
  Paper: 20,
  Brushed: 18,
};

export function makeZone(
  partial: Partial<ZoneDto> &
    Pick<ZoneDto, "cellX" | "cellY" | "cellsWide" | "cellsTall" | "title">,
): ZoneDto {
  return {
    id:
      typeof crypto !== "undefined" && crypto.randomUUID
        ? crypto.randomUUID()
        : `z-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
    emoji: null,
    accent: null,
    tone: "Auto",
    material: "Frost",
    titleStyle: "Chip",
    shadow: true,
    fillOpacity: null,
    cornerRadius: MATERIAL_RADIUS.Frost,
    titleSize: "M",
    fontFamily: null,
    ...partial,
  };
}

export const halfFloor = (v: number): number => Math.floor(v * 2) / 2;
export const halfCeil = (v: number): number => Math.ceil(v * 2) / 2;
export const halfRound = (v: number): number => Math.round(v * 2) / 2;

const clamp = (v: number, min: number, max: number): number =>
  Math.min(Math.max(v, min), max);

/** Grid for a desktop area. ~80px cells, origin inset 0.5 cell (DeskMakeover law). */
export function gridForBounds(b: {
  x: number;
  y: number;
  w: number;
  h: number;
}): ZoneGridInfo {
  const cellW = Math.max(48, Math.min(96, Math.round(b.w / 18)));
  const cellH = Math.max(48, Math.min(96, Math.round(b.h / 11)));
  const originX = b.x + cellW * 0.5;
  const originY = b.y + cellH * 0.5;
  const usableW = b.w - cellW;
  const usableH = b.h - cellH;
  return {
    columns: Math.max(4, Math.round(usableW / cellW)),
    rows: Math.max(4, Math.round(usableH / cellH)),
    screenWidth: b.w,
    screenHeight: b.h,
    cellWidth: cellW,
    cellHeight: cellH,
    originX,
    originY,
  };
}

export function cellRectToPx(
  z: ZoneRect,
  g: ZoneGridInfo,
): { left: number; top: number; width: number; height: number } {
  return {
    left: g.originX + z.cellX * g.cellWidth,
    top: g.originY + z.cellY * g.cellHeight,
    width: z.cellsWide * g.cellWidth,
    height: z.cellsTall * g.cellHeight,
  };
}

export function createFromDrag(
  start: { cx: number; cy: number },
  end: { cx: number; cy: number },
  cols: number,
  rows: number,
): ZoneRect {
  const x0 = clamp(
    halfFloor(Math.min(start.cx, end.cx)),
    0,
    Math.max(0, cols - MIN_CELLS),
  );
  const y0 = clamp(
    halfFloor(Math.min(start.cy, end.cy)),
    0,
    Math.max(0, rows - MIN_CELLS),
  );
  const x1 = clamp(halfCeil(Math.max(start.cx, end.cx)), 0, cols);
  const y1 = clamp(halfCeil(Math.max(start.cy, end.cy)), 0, rows);
  return {
    cellX: x0,
    cellY: y0,
    cellsWide: clamp(Math.max(MIN_CELLS, x1 - x0), MIN_CELLS, cols - x0),
    cellsTall: clamp(Math.max(MIN_CELLS, y1 - y0), MIN_CELLS, rows - y0),
  };
}

export function moveZone(
  zone: ZoneRect,
  dxCells: number,
  dyCells: number,
  cols: number,
  rows: number,
): ZoneRect {
  return {
    ...zone,
    cellX: clamp(
      halfRound(zone.cellX + dxCells),
      0,
      Math.max(0, cols - zone.cellsWide),
    ),
    cellY: clamp(
      halfRound(zone.cellY + dyCells),
      0,
      Math.max(0, rows - zone.cellsTall),
    ),
  };
}

export function resizeZone(
  zone: ZoneRect,
  handle: HandleId,
  dxCells: number,
  dyCells: number,
  cols: number,
  rows: number,
): ZoneRect {
  let { cellX: x, cellY: y, cellsWide: w, cellsTall: h } = zone;
  const right = x + w;
  const bottom = y + h;
  if (handle.includes("e")) {
    w = clamp(halfRound(w + dxCells), MIN_CELLS, cols - x);
  }
  if (handle.includes("s")) {
    h = clamp(halfRound(h + dyCells), MIN_CELLS, rows - y);
  }
  if (handle.includes("w")) {
    x = clamp(halfRound(x + dxCells), 0, right - MIN_CELLS);
    w = right - x;
  }
  if (handle.includes("n")) {
    y = clamp(halfRound(y + dyCells), 0, bottom - MIN_CELLS);
    h = bottom - y;
  }
  return { cellX: x, cellY: y, cellsWide: w, cellsTall: h };
}

export function rectsOverlap(a: ZoneRect, b: ZoneRect): boolean {
  return (
    a.cellX < b.cellX + b.cellsWide &&
    a.cellX + a.cellsWide > b.cellX &&
    a.cellY < b.cellY + b.cellsTall &&
    a.cellY + a.cellsTall > b.cellY
  );
}

export function clampZone(
  zone: ZoneRect,
  cols: number,
  rows: number,
): ZoneRect {
  const cellsWide = clamp(zone.cellsWide, MIN_CELLS, cols);
  const cellsTall = clamp(zone.cellsTall, MIN_CELLS, rows);
  return {
    cellX: clamp(zone.cellX, 0, Math.max(0, cols - cellsWide)),
    cellY: clamp(zone.cellY, 0, Math.max(0, rows - cellsTall)),
    cellsWide,
    cellsTall,
  };
}

export function firstFreeArea(
  grid: { columns: number; rows: number },
  zones: ZoneRect[],
  wide = 6,
  tall = 4,
): ZoneRect {
  const cols = grid.columns;
  const rows = grid.rows;
  const w = clamp(wide, MIN_CELLS, cols);
  const h = clamp(tall, MIN_CELLS, rows);
  const margin = 0.5;
  for (let y = margin; y + h <= rows; y += 1) {
    for (let x = margin; x + w <= cols; x += 1) {
      const cand = { cellX: x, cellY: y, cellsWide: w, cellsTall: h };
      if (!zones.some((z) => rectsOverlap(cand, z))) return cand;
    }
  }
  return {
    cellX: 0.5,
    cellY: 0.5,
    cellsWide: w,
    cellsTall: h,
  };
}

export function accentFor(index: number, zone: ZoneDto): string {
  return zone.accent ?? ACCENT_PALETTE[index % ACCENT_PALETTE.length];
}

export type ScreenOrientation = "landscape" | "portrait";

export function orientationOfGrid(g: {
  screenWidth: number;
  screenHeight: number;
}): ScreenOrientation {
  return g.screenHeight > g.screenWidth ? "portrait" : "landscape";
}

interface PresetZoneSpec {
  title: string;
  emoji: string;
  accent: string;
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface ZonePreset {
  id: string;
  name: string;
  orientation: ScreenOrientation;
  zones: PresetZoneSpec[];
}

/** Curated layouts — geometry in grid fractions so one preset fits every desktop. */
export const ZONE_PRESETS: ZonePreset[] = [
  {
    id: "workbench",
    name: "工作台",
    orientation: "landscape",
    zones: [
      {
        title: "应用",
        emoji: "🚀",
        accent: ACCENT_PALETTE[0],
        x: 0.03,
        y: 0.05,
        w: 0.29,
        h: 0.9,
      },
      {
        title: "工作",
        emoji: "📁",
        accent: ACCENT_PALETTE[1],
        x: 0.38,
        y: 0.05,
        w: 0.29,
        h: 0.42,
      },
      {
        title: "进行中",
        emoji: "🔥",
        accent: ACCENT_PALETTE[3],
        x: 0.38,
        y: 0.53,
        w: 0.29,
        h: 0.42,
      },
    ],
  },
  {
    id: "minimal-duo",
    name: "极简双区",
    orientation: "landscape",
    zones: [
      {
        title: "应用",
        emoji: "🚀",
        accent: ACCENT_PALETTE[0],
        x: 0.03,
        y: 0.08,
        w: 0.26,
        h: 0.8,
      },
      {
        title: "收件箱",
        emoji: "📥",
        accent: ACCENT_PALETTE[2],
        x: 0.71,
        y: 0.08,
        w: 0.26,
        h: 0.8,
      },
    ],
  },
  {
    id: "quadrants",
    name: "四象限",
    orientation: "landscape",
    zones: [
      {
        title: "工作",
        emoji: "💼",
        accent: ACCENT_PALETTE[1],
        x: 0.03,
        y: 0.05,
        w: 0.28,
        h: 0.42,
      },
      {
        title: "进行中",
        emoji: "🔥",
        accent: ACCENT_PALETTE[3],
        x: 0.37,
        y: 0.05,
        w: 0.28,
        h: 0.42,
      },
      {
        title: "应用",
        emoji: "🚀",
        accent: ACCENT_PALETTE[0],
        x: 0.03,
        y: 0.53,
        w: 0.28,
        h: 0.42,
      },
      {
        title: "归档",
        emoji: "🗃️",
        accent: ACCENT_PALETTE[5],
        x: 0.37,
        y: 0.53,
        w: 0.28,
        h: 0.42,
      },
    ],
  },
  {
    id: "ladder",
    name: "阶梯",
    orientation: "portrait",
    zones: [
      {
        title: "进行中",
        emoji: "🔥",
        accent: ACCENT_PALETTE[3],
        x: 0.04,
        y: 0.04,
        w: 0.92,
        h: 0.36,
      },
      {
        title: "工作",
        emoji: "📁",
        accent: ACCENT_PALETTE[0],
        x: 0.04,
        y: 0.46,
        w: 0.92,
        h: 0.28,
      },
      {
        title: "归档",
        emoji: "🗃️",
        accent: ACCENT_PALETTE[2],
        x: 0.04,
        y: 0.8,
        w: 0.92,
        h: 0.16,
      },
    ],
  },
  {
    id: "horizon",
    name: "地平线",
    orientation: "portrait",
    zones: [
      {
        title: "当下",
        emoji: "🔥",
        accent: ACCENT_PALETTE[3],
        x: 0.03,
        y: 0.03,
        w: 0.94,
        h: 0.48,
      },
      {
        title: "其余",
        emoji: "🗃️",
        accent: ACCENT_PALETTE[5],
        x: 0.03,
        y: 0.57,
        w: 0.94,
        h: 0.4,
      },
    ],
  },
];

export function presetsForOrientation(
  orientation: ScreenOrientation,
): ZonePreset[] {
  return ZONE_PRESETS.filter((p) => p.orientation === orientation);
}

export function projectPreset(
  preset: ZonePreset,
  grid: ZoneGridInfo,
): ZoneDto[] {
  const cols = grid.columns;
  const rows = grid.rows;
  return preset.zones
    .map((r) => {
      const cellX = halfRound(r.x * cols);
      const cellY = halfRound(r.y * rows);
      const cellsWide = Math.min(Math.max(MIN_CELLS, halfRound(r.w * cols)), cols - cellX);
      const cellsTall = Math.min(Math.max(MIN_CELLS, halfRound(r.h * rows)), rows - cellY);
      return makeZone({
        cellX,
        cellY,
        cellsWide,
        cellsTall,
        title: r.title,
        emoji: r.emoji,
        accent: r.accent,
      });
    })
    .filter((z) => z.cellsWide >= MIN_CELLS && z.cellsTall >= MIN_CELLS);
}

/**
 * DeskMakeover zone paint (baked into the wallpaper image).
 * Layers: drop shadow → wallpaper frost → body fill → highlight/contour →
 * material texture → title chip. Geometry in desktop pixels.
 */
export function drawZoneOnCanvas(
  ctx: CanvasRenderingContext2D,
  zone: ZoneDto,
  rect: { left: number; top: number; width: number; height: number },
  accent: string,
  backdrop?: CanvasImageSource | null,
  canvasSize?: { w: number; h: number },
): void {
  const { left, top, width, height } = rect;
  const radius = Math.max(0, Math.min(zone.cornerRadius, width / 2, height / 2));
  const opacity =
    zone.fillOpacity ?? MATERIAL_OPACITY[zone.material] ?? 0.76;
  const isDark = zone.tone === "Dark";
  const base = hexToRgb(accent);
  const cellH = height / Math.max(1, zone.cellsTall || 4);
  const blurPx = zone.material === "Outline" ? 0 : cellH / 6;

  ctx.save();

  // 1) Baked drop shadow (DeskMakeover 投影)
  if (zone.shadow && zone.material !== "Outline") {
    ctx.save();
    ctx.shadowColor = "rgba(0,0,0,0.32)";
    ctx.shadowBlur = Math.max(12, cellH * 0.45);
    ctx.shadowOffsetY = Math.max(4, cellH * 0.12);
    roundRect(ctx, left, top, width, height, radius);
    ctx.fillStyle = "rgba(0,0,0,0.01)";
    ctx.fill();
    ctx.restore();
  }

  // 2) Frost: pre-blurred wallpaper sampled through the rounded mask
  ctx.save();
  roundRect(ctx, left, top, width, height, radius);
  ctx.clip();
  if (backdrop && blurPx > 0.2) {
    const bw =
      canvasSize?.w ?? (backdrop as HTMLImageElement).naturalWidth ?? width;
    const bh =
      canvasSize?.h ?? (backdrop as HTMLImageElement).naturalHeight ?? height;
    ctx.filter = `blur(${blurPx.toFixed(1)}px)`;
    // Scale backdrop so its content aligns with the zone canvas coordinate space.
    const sx = bw / (canvasSize?.w || bw);
    const sy = bh / (canvasSize?.h || bh);
    void sx;
    void sy;
    ctx.drawImage(backdrop, 0, 0, bw, bh, left - blurPx, top - blurPx, width + blurPx * 2, height + blurPx * 2);
    ctx.filter = "none";
  }

  // 3) Body fill (tone × material)
  if (zone.material === "Outline") {
    // no body
  } else if (zone.material === "LiquidGlass") {
    const tint = opacity; // maps to shader Tint
    const g = ctx.createLinearGradient(left, top, left + width, top + height);
    g.addColorStop(0, `rgba(255,255,255,${0.12 + tint * 0.35})`);
    g.addColorStop(0.45, `rgba(${base.r},${base.g},${base.b},${0.08 + tint * 0.2})`);
    g.addColorStop(1, `rgba(255,255,255,${0.1 + tint * 0.28})`);
    ctx.fillStyle = g;
    ctx.fillRect(left, top, width, height);
    // Bevel rim
    ctx.lineWidth = Math.max(2, cellH * 0.08);
    ctx.strokeStyle = "rgba(255,255,255,0.42)";
    roundRect(ctx, left, top, width, height, radius);
    ctx.stroke();
    ctx.lineWidth = 1;
    ctx.strokeStyle = `rgba(${base.r},${base.g},${base.b},0.35)`;
    roundRect(ctx, left + 1, top + 1, width - 2, height - 2, Math.max(0, radius - 1));
    ctx.stroke();
  } else {
    const fill = isDark
      ? `rgba(18,22,28,${opacity * 0.72})`
      : `rgba(255,255,255,${opacity * 0.88})`;
    ctx.fillStyle = fill;
    ctx.fillRect(left, top, width, height);
    // Accent wash
    ctx.fillStyle = `rgba(${base.r},${base.g},${base.b},${opacity * 0.22})`;
    ctx.fillRect(left, top, width, height);

    if (zone.material === "Paper" || zone.material === "Brushed") {
      // Warm matte plate + letterpress
      ctx.fillStyle = isDark
        ? `rgba(40,34,28,${opacity * 0.25})`
        : `rgba(250,246,238,${opacity * 0.35})`;
      ctx.fillRect(left, top, width, height);
      ctx.fillStyle = "rgba(0,0,0,0.12)";
      ctx.fillRect(left, top + height - 2, width, 2);
      ctx.fillStyle = "rgba(255,255,255,0.28)";
      ctx.fillRect(left, top, width, 2);
    }
    if (zone.material === "Fluted") {
      ctx.strokeStyle = `rgba(${base.r},${base.g},${base.b},0.16)`;
      ctx.lineWidth = 2;
      for (let x = left; x < left + width; x += 9) {
        ctx.beginPath();
        ctx.moveTo(x, top);
        ctx.lineTo(x, top + height);
        ctx.stroke();
      }
    }
    if (zone.material === "Brushed") {
      ctx.strokeStyle = "rgba(255,255,255,0.08)";
      ctx.lineWidth = 1;
      for (let y = top; y < top + height; y += 3) {
        ctx.beginPath();
        ctx.moveTo(left, y);
        ctx.lineTo(left + width, y);
        ctx.stroke();
      }
      // Diagonal sheen
      const sheen = ctx.createLinearGradient(left, top, left + width, top + height);
      sheen.addColorStop(0, "rgba(255,255,255,0)");
      sheen.addColorStop(0.45, "rgba(255,255,255,0.14)");
      sheen.addColorStop(0.55, "rgba(255,255,255,0.14)");
      sheen.addColorStop(1, "rgba(255,255,255,0)");
      ctx.fillStyle = sheen;
      ctx.fillRect(left, top, width, height);
    }
  }

  // Top highlight + outer contour
  if (zone.material !== "Outline") {
    ctx.lineWidth = 1;
    ctx.strokeStyle = "rgba(255,255,255,0.28)";
    roundRect(ctx, left + 0.5, top + 0.5, width - 1, height - 1, radius);
    ctx.stroke();
    ctx.strokeStyle = `rgba(${base.r},${base.g},${base.b},0.38)`;
    roundRect(ctx, left, top, width, height, radius);
    ctx.stroke();
  } else {
    ctx.lineWidth = 2;
    ctx.strokeStyle = `rgba(${base.r},${base.g},${base.b},0.92)`;
    roundRect(ctx, left, top, width, height, radius);
    ctx.stroke();
    ctx.restore();
    // Outline has no clipped body; still draw title below
    drawZoneTitle(ctx, zone, rect, accent, cellH, isDark);
    ctx.restore();
    return;
  }

  ctx.restore(); // end clip

  drawZoneTitle(ctx, zone, rect, accent, cellH, isDark);
  ctx.restore();
}

function drawZoneTitle(
  ctx: CanvasRenderingContext2D,
  zone: ZoneDto,
  rect: { left: number; top: number; width: number; height: number },
  accent: string,
  cellH: number,
  isDark: boolean,
): void {
  if (zone.titleStyle === "None") return;
  const label = `${zone.emoji ? zone.emoji + " " : ""}${zone.title}`;
  if (!label.trim()) return;
  const { left, top, width } = rect;
  const fontPx = Math.round(
    (zone.titleSize === "S" ? 13 : zone.titleSize === "L" ? 19 : 15) *
      Math.max(1, cellH / 48),
  );
  ctx.save();
  ctx.font = `600 ${fontPx}px "Segoe UI", "Microsoft YaHei", "PingFang SC", sans-serif`;
  const tw = ctx.measureText(label).width;
  const padX = Math.round(fontPx * 0.75);
  const padY = Math.round(fontPx * 0.45);
  const chipW = tw + padX * 2;
  const chipH = fontPx + padY * 2;
  const chipX = left + 12;
  const chipY = top + 10;
  const base = hexToRgb(accent);

  if (zone.titleStyle === "Chip") {
    roundRect(ctx, chipX, chipY, chipW, chipH, chipH / 2);
    ctx.fillStyle = `rgba(${base.r},${base.g},${base.b},0.94)`;
    ctx.fill();
    ctx.fillStyle = "#fff";
    ctx.textBaseline = "middle";
    ctx.fillText(label, chipX + padX, chipY + chipH / 2 + 1);
  } else if (zone.titleStyle === "Etched") {
    roundRect(ctx, chipX, chipY, chipW, chipH, chipH / 2);
    ctx.fillStyle = "rgba(255,255,255,0.22)";
    ctx.fill();
    ctx.strokeStyle = "rgba(255,255,255,0.35)";
    ctx.lineWidth = 1;
    ctx.stroke();
    ctx.fillStyle = isDark ? "rgba(255,255,255,0.92)" : "rgba(20,20,20,0.88)";
    ctx.textBaseline = "middle";
    ctx.fillText(label, chipX + padX, chipY + chipH / 2 + 1);
  } else if (zone.titleStyle === "Bar") {
    const barH = chipH + 8;
    const g = ctx.createLinearGradient(left, top, left, top + barH);
    g.addColorStop(0, `rgba(${base.r},${base.g},${base.b},0.95)`);
    g.addColorStop(1, `rgba(${base.r},${base.g},${base.b},0.75)`);
    ctx.fillStyle = g;
    ctx.fillRect(left, top, width, barH);
    ctx.fillStyle = "#fff";
    ctx.textBaseline = "middle";
    ctx.fillText(label, left + 14, top + barH / 2 + 1);
  } else {
    ctx.fillStyle = isDark ? "rgba(255,255,255,0.95)" : "rgba(18,18,18,0.9)";
    ctx.textBaseline = "top";
    ctx.fillText(label, chipX, chipY + 2);
  }
  ctx.restore();
}

function roundRect(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number,
  r: number,
): void {
  const rr = Math.max(0, Math.min(r, w / 2, h / 2));
  ctx.beginPath();
  ctx.moveTo(x + rr, y);
  ctx.arcTo(x + w, y, x + w, y + h, rr);
  ctx.arcTo(x + w, y + h, x, y + h, rr);
  ctx.arcTo(x, y + h, x, y, rr);
  ctx.arcTo(x, y, x + w, y, rr);
  ctx.closePath();
}

function hexToRgb(hex: string): { r: number; g: number; b: number } {
  const h = hex.replace("#", "");
  const n = parseInt(
    h.length === 3
      ? h
          .split("")
          .map((c) => c + c)
          .join("")
      : h,
    16,
  );
  return { r: (n >> 16) & 255, g: (n >> 8) & 255, b: n & 255 };
}

export interface ZonesFile {
  zones: ZoneDto[];
  /** Original wallpaper path captured before first zone apply (restore target). */
  snapshotWallpaper: string | null;
  /** True when zones are currently baked onto the wallpaper. */
  applied: boolean;
}
