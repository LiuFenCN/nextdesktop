/** WMO weather interpretation codes → NexDesk FX presets */
export type FxPreset =
  | "clear"
  | "cloudy"
  | "fog"
  | "drizzle"
  | "rain"
  | "snow"
  | "shower"
  | "snow_shower"
  | "thunder"
  | "hail"
  | "sandstorm"
  | "frost"
  | "wind"
  | "rainbow"
  | "leaves"
  | "fireflies"
  | "aurora";

export const WMO_TO_FX: Record<number, FxPreset> = {
  0: "clear",
  1: "clear",
  2: "cloudy",
  3: "cloudy",
  45: "fog",
  48: "frost",
  51: "drizzle",
  53: "drizzle",
  55: "drizzle",
  56: "drizzle",
  57: "frost",
  61: "rain",
  63: "rain",
  65: "rain",
  66: "rain",
  67: "hail",
  71: "snow",
  73: "snow",
  75: "snow",
  77: "frost",
  80: "shower",
  81: "shower",
  82: "shower",
  85: "snow_shower",
  86: "snow_shower",
  95: "thunder",
  96: "thunder",
  99: "thunder",
};

export const FX_PRESET_OPTIONS: { value: FxPreset; label: string }[] = [
  { value: "clear", label: "晴" },
  { value: "cloudy", label: "多云" },
  { value: "fog", label: "雾" },
  { value: "drizzle", label: "毛毛雨" },
  { value: "rain", label: "雨" },
  { value: "shower", label: "阵雨" },
  { value: "thunder", label: "雷暴" },
  { value: "snow", label: "雪" },
  { value: "snow_shower", label: "阵雪" },
  { value: "hail", label: "冰雹" },
  { value: "frost", label: "霜冻" },
  { value: "sandstorm", label: "沙尘" },
  { value: "wind", label: "大风" },
  { value: "rainbow", label: "雨后彩虹" },
  { value: "leaves", label: "落叶" },
  { value: "fireflies", label: "萤火虫" },
  { value: "aurora", label: "极光" },
];

/** Weather-driven presets (auto-triggered by the weather layer). */
export const FX_WEATHER_PRESETS: FxPreset[] = [
  "clear",
  "cloudy",
  "fog",
  "frost",
  "drizzle",
  "rain",
  "shower",
  "thunder",
  "snow",
  "snow_shower",
  "hail",
  "sandstorm",
];

/** Ambient special effects — user scheduled, not weather-driven. */
export const FX_SPECIAL_PRESETS: FxPreset[] = [
  "wind",
  "rainbow",
  "leaves",
  "fireflies",
  "aurora",
];

export function isSpecialFx(preset: string): boolean {
  return (FX_SPECIAL_PRESETS as string[]).includes(preset);
}

export function fxFromWmo(code: number): FxPreset {
  return WMO_TO_FX[code] ?? "cloudy";
}

export type WeatherSnapshot = {
  latitude: number;
  longitude: number;
  timezone: string;
  temperatureC: number;
  weatherCode: number;
  windSpeedKmh: number;
  windDirectionDeg: number;
  precipitationMm: number;
  rainMm: number;
  snowfallCm: number;
  cloudCover: number;
  isDay: boolean;
  fx: FxPreset;
  intensity: number;
  fetchedAt: string;
};

/** Map current weather fields to particle intensity 0..1 */
export function computeIntensity(input: {
  precipitationMm: number;
  rainMm: number;
  snowfallCm: number;
  weatherCode: number;
  fx: FxPreset;
}): number {
  const { precipitationMm, rainMm, snowfallCm, weatherCode, fx } = input;
  if (fx === "thunder" || fx === "hail") return 0.85;
  if (fx === "fog" || fx === "frost" || fx === "sandstorm") return 0.5;
  if (fx === "wind") return 0.4;
  if (fx === "rainbow") return 0.35;
  if (fx === "leaves") return 0.45;
  if (fx === "fireflies" || fx === "aurora") return 0.4;
  if (fx === "clear" || fx === "cloudy") return 0;

  const precip = Math.max(precipitationMm, rainMm, snowfallCm * 10);
  if (precip > 0) {
    return Math.min(1, 0.25 + precip / 8);
  }

  // Fallback buckets from WMO code when precip missing
  if (weatherCode >= 65 || weatherCode >= 82) return 0.9;
  if (weatherCode >= 61 || weatherCode >= 80) return 0.65;
  if (weatherCode >= 71 || weatherCode >= 85) return 0.7;
  if (weatherCode >= 51) return 0.35;
  return 0.4;
}

export type FxQuality = "battery" | "balanced" | "high";

/** Axis-aligned screen rect in CSS pixels. */
export type OccluderRect = {
  x: number;
  y: number;
  w: number;
  h: number;
  /** "window" | "icon" | "taskbar" */
  kind?: string;
  /** Visible top-edge segments (already clipped by higher windows) */
  topEdges?: { x1: number; x2: number }[];
  /** Visible bottom-edge segments for drips */
  bottomEdges?: { x1: number; x2: number }[];
};

export type FxConfig = {
  preset: FxPreset;
  intensity: number;
  quality: FxQuality;
  windDeg: number;
  windSpeedKmh: number;
  paused: boolean;
  /** wallpaper = free-fall on wallpaper; immersive = edge-aware rain */
  overlayMode?: "wallpaper" | "immersive";
  /** Window/icon rects — rain hits tops, drips from bottoms, no fill inside */
  occluders?: OccluderRect[];
  /** Max puddle height in px (taskbar height); default ~48 */
  taskbarHeight?: number;
  /** Special-FX schedule window ("HH:mm"), cross-midnight allowed */
  scheduleStart?: string;
  scheduleEnd?: string;
  /**
   * Live weather drives the preset/intensity/wind. `false` while a preview is
   * pinned, so the 10-minute round cannot overwrite the chosen effect. Renderer
   * ignores it; it is the panel↔backend contract.
   */
  followWeather?: boolean;
};

export const DEFAULT_FX_CONFIG: FxConfig = {
  // Boot stays silent: rain only after the user enables the weather layer
  // or applies an FX preset — otherwise the weather toggle lies.
  preset: "clear",
  intensity: 0,
  quality: "balanced",
  windDeg: 200,
  windSpeedKmh: 12,
  paused: false,
  overlayMode: "wallpaper",
  followWeather: true,
  occluders: [],
  taskbarHeight: 48,
};

export type WallpaperKind = "image" | "video" | "web";

export type WallpaperItem = {
  id: string;
  name: string;
  kind: WallpaperKind;
  path: string;
  preview?: string;
};

export type SpikeStatus = {
  platform: string;
  attached: boolean;
  parentKind: "progman_child" | "workerw_sibling" | "none";
  message: string;
  wallpaperHwnd: string | null;
  fxHwnd: string | null;
};

export const APP_NAME = "NexDesk";

/**
 * Day/night threshold on the 0..255 mean-luma scale that `theme_luma` answers
 * with. Above it the backdrop is bright enough that white glass + dark ink
 * read better than the reverse; below it the app stays dark-on-transparent.
 * One number on purpose: the launchpad, the desktop boxes and the dock have to
 * flip together, or two surfaces disagree about what time of day it is.
 */
export const TONE_LIGHT_LUMA = 138;

/** `theme_luma` → the tone every surface paints with. `null` = no frame to
 *  average (video / web / gradient wallpaper), which stays dark. */
export function toneOfLuma(luma: number | null | undefined): "light" | "dark" {
  return (luma ?? 0) > TONE_LIGHT_LUMA ? "light" : "dark";
}

/** Weather overlay render buffer — independent from wallpaper resolution. */
export type WeatherLayerRes = "720p" | "1080p" | "1440p" | "native" | "workarea";

/**
 * wallpaper  — weather under app windows (HWND_BOTTOM)
 * immersive  — rain on top of windows/icons/taskbar; taskbar puddle + fish
 */
export type WeatherOverlayMode = "wallpaper" | "immersive";

export const WEATHER_LAYER_RES_OPTIONS: { value: WeatherLayerRes; label: string }[] = [
  { value: "720p", label: "720p（省电）" },
  { value: "1080p", label: "1080p（推荐）" },
  { value: "1440p", label: "1440p" },
  { value: "native", label: "原生 4K（重）" },
  { value: "workarea", label: "跟随工作区" },
];

export const OVERLAY_MODE_OPTIONS: { value: WeatherOverlayMode; label: string }[] = [
  { value: "wallpaper", label: "壁纸层（不挡窗口）" },
  { value: "immersive", label: "沉浸模式（淋到窗口/任务栏+积水小鱼）" },
];

export type LayerStackInfo = {
  wallpaper: "system" | "engine" | "off";
  weather: "on" | "off";
  weatherRes: WeatherLayerRes;
  overlayMode: WeatherOverlayMode;
  note: string;
};

export type SequenceItemDto = {
  id: string;
  kind: string;
  path: string;
  name: string;
  thumb?: string;
};

/** Alias used by UI */
export type SequenceLike = SequenceItemDto;

export * from "./fx-renderer";
export * from "./occluders";
