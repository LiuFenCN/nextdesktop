import type React from "react";
import type { SequenceLike } from "@nextdesktop/shared";

export type WeatherCfg = {
  enabled: boolean;
  mode: string;
  lat: number;
  lon: number;
  city: string;
  country: string;
};

export type AppConfig = {
  imageDir: string;
  videoDir: string;
  programDir: string;
  weather: WeatherCfg;
  sequence: SequenceLike[];
  sequenceIndex: number;
  currentIndex: number;
  switchIntervalSec: number;
  sequenceRandom?: boolean;
  wallpaperFill: string;
  hwAcceler?: boolean;
  taskbarAccent?: string;
  pauseOnFullscreen?: boolean;
  pauseOnBattery?: boolean;
};

export type PageId =
  | "general"
  | "appearance"
  | "wallpaper"
  | "weather"
  | "dock"
  | "boxes"
  | "widgets"
  | "backup"
  | "about";

export const CHECK_ROW: React.CSSProperties = {
  display: "flex",
  alignItems: "center",
  gap: 8,
  fontSize: 12.5,
  cursor: "pointer",
  alignSelf: "center",
};

export const INTERVALS = [
  { v: 0, label: "不自动切换" },
  { v: 30, label: "30 秒" },
  { v: 60, label: "1 分钟" },
  { v: 300, label: "5 分钟" },
  { v: 900, label: "15 分钟" },
  { v: 1800, label: "30 分钟" },
];

export const emptyCfg = (): AppConfig => ({
  imageDir: "",
  videoDir: "",
  programDir: "",
  weather: {
    enabled: false,
    mode: "auto",
    lat: 39.9042,
    lon: 116.4074,
    city: "未设置",
    country: "??",
  },
  sequence: [],
  sequenceIndex: 0,
  currentIndex: 0,
  switchIntervalSec: 0,
  wallpaperFill: "fill",
});

export const PAGES: [PageId, string][] = [
  ["general", "常规"],
  ["appearance", "外观"],
  ["wallpaper", "壁纸"],
  ["weather", "天气"],
  ["dock", "Dock"],
  ["boxes", "桌面盒子"],
  ["widgets", "小组件"],
  ["backup", "备份"],
  ["about", "关于"],
];
