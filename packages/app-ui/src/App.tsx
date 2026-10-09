import { useCallback, useEffect, useRef, useState } from "react";
import type React from "react";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import {
  demoIntensityFor,
  FX_PRESET_OPTIONS,
  fxFromWmo,
  isSpecialFx,
  type FxConfig,
  type FxPreset,
  type SequenceLike,
  type WeatherSnapshot,
} from "@nexdesk/shared";
import { BoxesManager } from "./boxes-manager";
import { DockManager } from "./dock-manager";

type WeatherCfg = {
  enabled: boolean;
  mode: string;
  lat: number;
  lon: number;
  city: string;
  country: string;
};

type AppConfig = {
  imageDir: string;
  videoDir: string;
  weather: WeatherCfg;
  sequence: SequenceLike[];
  sequenceIndex: number;
  currentIndex: number;
  switchIntervalSec: number;
  wallpaperFill: string;
  hwAcceler?: boolean;
  taskbarAccent?: string;
  pauseOnFullscreen?: boolean;
  pauseOnBattery?: boolean;
};

const CHECK_ROW: React.CSSProperties = {
  display: "flex",
  alignItems: "center",
  gap: 8,
  fontSize: 12.5,
  cursor: "pointer",
  alignSelf: "center",
};

const INTERVALS = [
  { v: 0, label: "不自动切换" },
  { v: 30, label: "30 秒" },
  { v: 60, label: "1 分钟" },
  { v: 300, label: "5 分钟" },
  { v: 900, label: "15 分钟" },
  { v: 1800, label: "30 分钟" },
];

const emptyCfg = (): AppConfig => ({
  imageDir: "",
  videoDir: "",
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

const PAGES: [string, string][] = [
  ["general", "常规"],
  ["wallpaper", "壁纸"],
  ["weather", "天气"],
  ["dock", "Dock"],
  ["boxes", "桌面盒子"],
  ["backup", "备份"],
  ["about", "关于"],
];

export default function App() {
  const [cfg, setCfg] = useState<AppConfig>(emptyCfg);
  const [ready, setReady] = useState(false);
  const [busy, setBusy] = useState(false);
  const [log, setLog] = useState("启动中…");
  const [cityQuery, setCityQuery] = useState("");
  const [fxPreset, setFxPreset] = useState<FxPreset>("rain");
  const [overlayMode, setOverlayMode] = useState<"wallpaper" | "immersive">(
    "wallpaper",
  );
  const [visibleCount, setVisibleCount] = useState(24);
  const [lastWeather, setLastWeather] = useState("");
  // What the background gadget refresher last pulled — read-only, no network.
  const [cachedWeather, setCachedWeather] = useState<WeatherSnapshot | null>(null);
  // Video wallpaper playback, mirrored from Rust (the engine owns the element,
  // Rust owns the intent).
  const [video, setVideo] = useState<{
    isVideo: boolean;
    playing: boolean;
    muted: boolean;
    volume: number;
  }>({ isVideo: false, playing: true, muted: true, volume: 100 });
  // Schedule and taskbar accent are stored in nexdesk-config.json (they used
  // to be localStorage-only, so the wallpaper webview and a restart could not
  // both see them). Empty schedule string = not scheduled.
  const [fxStart, setFxStart] = useState("");
  const [fxEnd, setFxEnd] = useState("");
  const [taskbarMode, setTaskbarMode] = useState("off");
  const [previewing, setPreviewing] = useState(false);
  const [seamInfo, setSeamInfo] = useState("");
  const [page, setPage] = useState("general");
  const [autoStart, setAutoStart] = useState(false);
  const [boxTheme, setBoxTheme] = useState({
    opacity: 0.72,
    blur: 18,
    showTitle: true,
  });
  const [hwAccel, setHwAccel] = useState(true);
  const [pauseFs, setPauseFs] = useState(true);
  const [pauseBattery, setPauseBattery] = useState(false);
  const [suspendInfo, setSuspendInfo] = useState("");
  const [rules, setRules] = useState<{ exts: string; boxId: string }[]>([]);
  const [backups, setBackups] = useState<{ id: string; time: number }[]>([]);

  // Seam diagnosis: show the real wallpaper window rect vs physical screen.
  useEffect(() => {
    const pull = async () => {
      try {
        setSeamInfo(await invoke<string>("wallpaper_rect_debug"));
      } catch {
        /* diagnostic is best-effort */
      }
    };
    void pull();
    const t = window.setInterval(() => void pull(), 3000);
    return () => window.clearInterval(t);
  }, []);

  useEffect(() => {
    void invoke<boolean>("autostart_get").then(setAutoStart).catch(() => undefined);
    void invoke<{ opacity: number; blur: number; showTitle: boolean }>(
      "boxes_theme_get",
    )
      .then((t) => setBoxTheme(t))
      .catch(() => undefined);
    void invoke<AppConfig>("config_get")
      .then((c) => {
        setHwAccel(c.hwAcceler !== false);
        setTaskbarMode(c.taskbarAccent || "off");
        setPauseFs(c.pauseOnFullscreen !== false);
        setPauseBattery(c.pauseOnBattery === true);
      })
      .catch(() => undefined);
    void invoke<{ suspended: boolean; reason: string }>("suspend_status")
      .then((s) => setSuspendInfo(s.suspended ? s.reason : ""))
      .catch(() => undefined);
    void invoke<{ scheduleStart?: string; scheduleEnd?: string }>("fx_get_config")
      .then((c) => {
        setFxStart(c.scheduleStart || "");
        setFxEnd(c.scheduleEnd || "");
      })
      .catch(() => undefined);
  }, []);

  // Show what the dock gadget is rendering, without a second API call.
  useEffect(() => {
    if (page !== "weather") return;
    void invoke<WeatherSnapshot | null>("weather_last")
      .then((w) => setCachedWeather(w ?? null))
      .catch(() => undefined);
  }, [page]);

  // The video row only makes sense for a clip that is actually playing, so
  // read the live payload when the wallpaper page opens.
  const reloadVideoRow = useCallback(async () => {
    try {
      const [wp, ctrl] = await Promise.all([
        invoke<{ kind: string }>("wallpaper_current"),
        invoke<{ playing: boolean; muted: boolean; volume: number }>(
          "wallpaper_video_get",
        ),
      ]);
      setVideo((v) => ({ ...v, isVideo: wp.kind === "video", ...ctrl }));
    } catch {
      /* the row is best-effort */
    }
  }, []);

  useEffect(() => {
    if (page === "wallpaper") void reloadVideoRow();
  }, [page, reloadVideoRow]);

  const patchVideo = useCallback(
    async (patch: { playing?: boolean; muted?: boolean; volume?: number }) => {
      try {
        const next = await invoke<{ playing: boolean; muted: boolean; volume: number }>(
          "wallpaper_video_set",
          patch,
        );
        setVideo((v) => ({ ...v, ...next }));
      } catch (e) {
        setLog(String(e));
      }
    },
    [],
  );

  // Why the decoration is currently frozen (fullscreen app / battery).
  useEffect(() => {
    let disposed = false;
    let un: (() => void) | undefined;
    void listen<{ suspended: boolean; reason: string }>("panel://suspend", (e) =>
      setSuspendInfo(e.payload?.suspended ? e.payload.reason : ""),
    ).then((f) => {
      if (disposed) f();
      else un = f;
    });
    return () => {
      disposed = true;
      un?.();
    };
  }, []);

  useEffect(() => {
    if (page !== "boxes") return;
    void invoke<{ exts: string; boxId: string }[]>("organize_rules_get")
      .then((r) => setRules(r || []))
      .catch(() => undefined);
  }, [page]);

  const toggleHwAccel = async (on: boolean) => {
    try {
      await invoke("hw_accel_set", { enabled: on });
      setHwAccel(on);
      setLog(on ? "已开启硬件加速(重启后生效)" : "已关闭硬件加速(重启后生效)");
    } catch (e) {
      setLog(String(e));
    }
  };

  const togglePauseFullscreen = async (on: boolean) => {
    try {
      await invoke("pause_on_fullscreen_set", { enabled: on });
      setPauseFs(on);
    } catch (e) {
      setLog(String(e));
    }
  };

  const togglePauseBattery = async (on: boolean) => {
    try {
      await invoke("pause_on_battery_set", { enabled: on });
      setPauseBattery(on);
    } catch (e) {
      setLog(String(e));
    }
  };

  const saveRules = async (next: { exts: string; boxId: string }[]) => {
    setRules(next);
    try {
      await invoke("organize_rules_set", {
        rules: next.map((r) => ({ exts: r.exts, boxId: r.boxId })),
      });
    } catch (e) {
      setLog(String(e));
    }
  };

  const runOrganize = async () => {
    setBusy(true);
    try {
      const r = await invoke<{ moved: number; skipped: number }>("organize_execute");
      setLog(`整理完成:移动 ${r.moved} 个,跳过 ${r.skipped} 个`);
    } catch (e) {
      setLog(String(e));
    } finally {
      setBusy(false);
    }
  };

  useEffect(() => {
    if (page !== "backup") return;
    void invoke<{ id: string; time: number }[]>("backup_list")
      .then(setBackups)
      .catch(() => undefined);
  }, [page]);

  /** Preview = show the chosen preset; off = back to real located weather. */
  const togglePreview = async () => {
    setBusy(true);
    try {
      if (previewing) {
        const w = await invoke<WeatherSnapshot>("weather_fetch", {
          lat: cfg.weather.lat,
          lon: cfg.weather.lon,
        });
        const preset: FxPreset =
          w.intensity > 0.05 ||
          ["rain", "drizzle", "shower", "snow", "thunder"].includes(w.fx)
            ? (w.fx as FxPreset)
            : "rain";
        await invoke("fx_set_config", {
          config: {
            preset,
            intensity: Math.max(
              w.intensity,
              preset === "clear" ? 0 : 0.7,
              demoIntensityFor(preset),
            ),
            quality: "balanced",
            windDeg: w.windDirectionDeg || 200,
            windSpeedKmh: w.windSpeedKmh || 12,
            paused: false,
            overlayMode,
          } as FxConfig,
        });
        setPreviewing(false);
        setLog(
          `已返回真实天气 · ${cfg.weather.city} ${w.temperatureC.toFixed(1)}°C ${fxFromWmo(w.weatherCode)}`,
        );
      } else {
        const intensity = Math.max(demoIntensityFor(fxPreset), 0.45);
        await invoke("fx_set_config", {
          config: {
            preset: fxPreset,
            intensity,
            quality: "balanced",
            windDeg: 200,
            windSpeedKmh: 16,
            paused: false,
            overlayMode,
          } as FxConfig,
        });
        setPreviewing(true);
        setLog(
          `预览特效：${fxPreset} · ${overlayMode === "immersive" ? "沉浸" : "壁纸层"} · ${Math.round(intensity * 100)}%(再点返回真实天气)`,
        );
      }
    } catch (e) {
      setLog(String(e));
    } finally {
      setBusy(false);
    }
  };

  const timeInput: React.CSSProperties = {
    border: "1px solid rgba(255,255,255,0.16)",
    borderRadius: 6,
    background: "rgba(0,0,0,0.35)",
    color: "#e8eef7",
    padding: "3px 6px",
    fontSize: 12,
  };

  const changeTaskbar = async (mode: string) => {
    setTaskbarMode(mode);
    try {
      // The command persists the choice into nexdesk-config.json — the panel
      // used to keep it in localStorage, which nothing else could read.
      const msg = await invoke<string>("taskbar_accent_set", { mode });
      setLog(msg);
    } catch (e) {
      setLog(String(e));
    }
  };

  const saveSchedule = async (start: string, end: string) => {
    try {
      await invoke("fx_set_schedule", { start, end });
      setLog(start && end ? `特效定时 ${start}–${end} 已保存` : "特效定时已清除");
    } catch (e) {
      setLog(String(e));
    }
  };

  const pumpThumbs = useCallback(async () => {
    const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
    try {
      // Let startup settle (SPI / dock / WebView boot) before burning CPU.
      await sleep(12000);
      for (let i = 0; i < 60; i += 1) {
        const r = await invoke<{ generated: number; remaining: number }>(
          "thumbs_generate_batch",
          { limit: 3 },
        );
        if (!r.generated || r.remaining === 0) break;
        if (i % 5 === 4) {
          const cfg2 = await invoke<AppConfig>("config_get");
          setCfg(cfg2);
        }
        await sleep(220);
      }
      const cfg2 = await invoke<AppConfig>("config_get");
      setCfg(cfg2);
    } catch {
      /* ignore */
    }
  }, []);

  const [cityHits, setCityHits] = useState<
    { name: string; lat: number; lon: number; country: string; admin: string }[]
  >([]);

  const loadCfg = useCallback(async () => {
    try {
      const c = await invoke<AppConfig>("config_get");
      setCfg(c);
      const need = !c.imageDir?.trim() && !c.videoDir?.trim();
      setReady(!need);
      setLog(need ? "请先设置壁纸目录" : `序列 ${c.sequence.length} 项`);
      // Backfill thumbnails automatically; idempotent (mtime reuse).
      if (!need) void pumpThumbs();
    } catch (e) {
      setLog(String(e));
      setReady(true);
    }
  }, [pumpThumbs]);

  useEffect(() => {
    void loadCfg();
  }, [loadCfg]);

  // Auto wallpaper rotation runs on a Rust background thread; follow events.
  useEffect(() => {
    let disposed = false;
    let un: (() => void) | undefined;
    void listen<{ kind: string; path: string }>("wallpaper://changed", (e) => {
      setCfg((c) => {
        const idx = c.sequence.findIndex((it) => it.path === e.payload.path);
        return idx >= 0 && idx !== c.currentIndex
          ? { ...c, currentIndex: idx }
          : c;
      });
    }).then((f) => {
      if (disposed) f();
      else un = f;
    });
    return () => {
      disposed = true;
      un?.();
    };
  }, []);

  // Desktop right-click menu → mapped-box creation (folder picker here).
  useEffect(() => {
    let disposed = false;
    let un: (() => void) | undefined;
    void listen("desktop://request-mapped-box", async () => {
      try {
        const dir = await open({ directory: true });
        if (typeof dir !== "string" || !dir) return;
        const file = await invoke<{ boxes: Record<string, unknown>[] }>(
          "boxes_get",
        );
        const title = dir.split(/[\\/]/).filter(Boolean).pop() || "新盒子";
        const n = file.boxes.length;
        await invoke("boxes_save", {
          boxes: {
            boxes: [
              ...file.boxes,
              {
                id: `box-${Date.now()}`,
                title,
                folder: dir,
                x: 60 + ((n * 48) % 400),
                y: 80 + ((n * 40) % 200),
                w: 320,
                h: 220,
                layout: "icons",
                visible: true,
                sortBy: "name",
                sortAsc: true,
                collapsed: false,
                accent: "",
              },
            ],
            layerEnabled: true,
          },
        });
        setLog(`已创建映射盒子:${title}`);
      } catch {
        /* cancelled */
      }
    }).then((f) => {
      if (disposed) f();
      else un = f;
    });
    return () => {
      disposed = true;
      un?.();
    };
  }, []);

  // Desktop right-click menu → refresh wallpaper (next in sequence).
  useEffect(() => {
    let disposed = false;
    let un: (() => void) | undefined;
    void listen("desktop://refresh-wallpaper", () => {
      void invoke("sequence_next").catch(() => undefined);
    }).then((f) => {
      if (disposed) f();
      else un = f;
    });
    return () => {
      disposed = true;
      un?.();
    };
  }, []);

  const pickDir = async (which: "imageDir" | "videoDir") => {
    const p = await open({ directory: true, multiple: false });
    if (typeof p === "string") setCfg((c) => ({ ...c, [which]: p }));
  };

  const saveDirs = async () => {
    setBusy(true);
    try {
      await invoke("config_set", {
        imageDir: cfg.imageDir,
        videoDir: cfg.videoDir,
      });
      const scanned = await invoke<AppConfig>("library_scan");
      setCfg(scanned);
      setReady(true);
      setLog(`已扫描：${scanned.sequence.length} 项（封面后台生成中）`);
      void pumpThumbs();
    } catch (e) {
      setLog(String(e));
    } finally {
      setBusy(false);
    }
  };

  const applyNext = async () => {
    setBusy(true);
    try {
      const r = await invoke<{
        item: SequenceLike;
        currentIndex: number;
        total: number;
      }>("sequence_next");
      setCfg((c) => ({ ...c, currentIndex: r.currentIndex }));
      setLog(`已应用 [${r.currentIndex + 1}/${r.total}] ${r.item.name || r.item.path}`);
    } catch (e) {
      setLog(String(e));
    } finally {
      setBusy(false);
    }
  };

  const applyIndex = async (i: number) => {
    setBusy(true);
    try {
      const r = await invoke<{ currentIndex: number }>("sequence_set_index", {
        index: i,
      });
      setCfg((c) => ({ ...c, currentIndex: r.currentIndex }));
      setLog(`已应用 #${r.currentIndex + 1}`);
      // The clip changed, so playback state reset to defaults in Rust.
      await reloadVideoRow();
    } catch (e) {
      setLog(String(e));
    } finally {
      setBusy(false);
    }
  };

  const shuffle = async () => {
    setBusy(true);
    try {
      const c = await invoke<AppConfig>("sequence_shuffle");
      setCfg(c);
      setLog("序列已随机重排");
    } catch (e) {
      setLog(String(e));
    } finally {
      setBusy(false);
    }
  };

  const setIntervalSec = async (sec: number) => {
    setBusy(true);
    try {
      const c = await invoke<AppConfig>("switch_interval_set", { sec });
      setCfg(c);
      setLog(sec ? `自动切换：${sec}s` : "已关闭自动切换");
    } catch (e) {
      setLog(String(e));
    } finally {
      setBusy(false);
    }
  };

  const importWallpaper = async () => {
    const p = await open({
      multiple: true,
      filters: [
        {
          name: "壁纸",
          extensions: ["png", "jpg", "jpeg", "webp", "bmp", "gif", "mp4", "webm", "mov", "mkv"],
        },
      ],
    });
    if (!p) return;
    const files = Array.isArray(p) ? p : [p];
    setBusy(true);
    try {
      for (const f of files) {
        if (typeof f === "string") {
          await invoke("wallpaper_import", { src: f });
        }
      }
      const c = await invoke<AppConfig>("library_scan");
      setCfg(c);
      setLog(`已导入 ${files.length} 个文件到壁纸目录`);
    } catch (e) {
      setLog(String(e));
    } finally {
      setBusy(false);
    }
  };

  const deleteItem = async (it: SequenceLike) => {
    if (!window.confirm(`移到回收站？\n${it.name || it.path}`)) return;
    setBusy(true);
    try {
      const r = await invoke<{ msg: string; config: AppConfig }>("wallpaper_delete", {
        path: it.path,
      });
      setCfg(r.config);
      setLog(r.msg);
    } catch (e) {
      setLog(String(e));
    } finally {
      setBusy(false);
    }
  };

  const toggleWeather = async () => {
    const next = !cfg.weather.enabled;
    setBusy(true);
    try {
      let preset: FxPreset = "clear";
      let intensity = 0;
      let windDeg = 200;
      let windSpeedKmh = 12;
      let summary = "无天气数据";
      try {
        const w = await invoke<WeatherSnapshot>("weather_fetch", {
          lat: cfg.weather.lat,
          lon: cfg.weather.lon,
        });
        preset = w.fx as FxPreset;
        intensity =
          preset === "clear"
            ? 0
            : Math.max(w.intensity, demoIntensityFor(preset) * 0.8);
        windDeg = w.windDirectionDeg || 200;
        windSpeedKmh = w.windSpeedKmh || 12;
        summary = `${cfg.weather.city} ${w.temperatureC}°C ${fxFromWmo(w.weatherCode)} ${w.precipitationMm}mm`;
        setLastWeather(
          `🌡 ${w.temperatureC.toFixed(1)}°C · ☁ 云量 ${Math.round(w.cloudCover)}% · 🌬 风 ${Math.round(w.windSpeedKmh)}km/h(${Math.round(w.windDirectionDeg)}°) · 🌧 降水 ${w.precipitationMm.toFixed(1)}mm · ❄ 雪 ${w.snowfallCm.toFixed(1)}cm · ${w.isDay ? "白天" : "夜间"}`,
        );
      } catch (we) {
        preset = "cloudy";
        intensity = 0.25;
        summary = `天气源不可达，显示多云 · ${String(we)}`;
        setLastWeather(`天气源不可达，显示多云 · ${String(we)}`);
      }
      await invoke("fx_set_config", {
        config: {
          preset,
          intensity,
          quality: "balanced",
          windDeg,
          windSpeedKmh,
          paused: false,
          overlayMode,
        } as FxConfig,
      });
      if (next) {
        await invoke("weather_set_enabled", { enabled: true });
        const msg = await invoke<string>("weather_layer_start", { res: "1080p" });
        setLog(`天气开 · ${summary} · ${preset}/${Math.round(intensity * 100)}% · ${msg}`);
      } else {
        await invoke("weather_layer_stop");
        await invoke("fx_set_config", {
          config: {
            preset: "clear",
            intensity: 0,
            quality: "balanced",
            windDeg: 200,
            windSpeedKmh: 12,
            paused: false,
            overlayMode,
          } as FxConfig,
        });
        await invoke("weather_set_enabled", { enabled: false });
        setPreviewing(false);
        setLog("天气已关闭");
      }
      setCfg((c) => ({ ...c, weather: { ...c.weather, enabled: next } }));
    } catch (e) {
      setLog(String(e));
    } finally {
      setBusy(false);
    }
  };

  const geoIp = async () => {
    setBusy(true);
    try {
      const g = await invoke<{
        lat: number;
        lon: number;
        city: string;
        country: string;
        source: string;
      }>("weather_geo_ip");
      await invoke("weather_save_location", {
        lat: g.lat,
        lon: g.lon,
        city: g.city || "未知",
        country: g.country || "??",
        mode: "auto",
      });
      setCfg((c) => ({
        ...c,
        weather: {
          ...c.weather,
          lat: g.lat,
          lon: g.lon,
          city: g.city || "未知",
          country: g.country || "??",
          mode: "auto",
        },
      }));
      setLog(`IP定位：${g.city} ${g.lat.toFixed(3)},${g.lon.toFixed(3)} (${g.source})`);
    } catch (e) {
      setLog(String(e));
    } finally {
      setBusy(false);
    }
  };

  const searchCity = async () => {
    if (!cityQuery.trim()) return;
    setBusy(true);
    try {
      const r = await invoke<{ results: typeof cityHits }>("weather_search_city", {
        name: cityQuery.trim(),
      });
      setCityHits(r.results || []);
      setLog(`搜索到 ${r.results?.length ?? 0} 个地点`);
    } catch (e) {
      setLog(String(e));
    } finally {
      setBusy(false);
    }
  };

  const pickCity = async (hit: (typeof cityHits)[number]) => {
    await invoke("weather_save_location", {
      lat: hit.lat,
      lon: hit.lon,
      city: hit.name,
      country: hit.country,
      mode: "manual",
    });
    setCfg((c) => ({
      ...c,
      weather: {
        ...c.weather,
        lat: hit.lat,
        lon: hit.lon,
        city: hit.name,
        country: hit.country,
        mode: "manual",
      },
    }));
    setCityHits([]);
    setCityQuery("");
    setLog(`位置已设为 ${hit.name} ${hit.admin}`);
  };

  const toggleAutoStart = async (on: boolean) => {
    try {
      await invoke("autostart_set", { enabled: on });
      setAutoStart(on);
      setLog(on ? "已加入开机自启动" : "已取消开机自启动");
    } catch (e) {
      setLog(String(e));
    }
  };

  const setThemeField = async (patch: Partial<typeof boxTheme>) => {
    const next = { ...boxTheme, ...patch };
    setBoxTheme(next);
    try {
      await invoke("boxes_theme_set", {
        opacity: next.opacity,
        blur: next.blur,
        showTitle: next.showTitle,
      });
    } catch (e) {
      setLog(String(e));
    }
  };

  const doBackup = async () => {
    setBusy(true);
    try {
      const id = await invoke<string>("backup_create");
      setBackups(await invoke<{ id: string; time: number }[]>("backup_list"));
      setLog(`已备份桌面布局:${id}`);
    } catch (e) {
      setLog(String(e));
    } finally {
      setBusy(false);
    }
  };

  const applyBackup = async (id: string) => {
    if (!window.confirm(`应用备份 ${id}?当前布局会被覆盖。`)) return;
    setBusy(true);
    try {
      await invoke("backup_apply", { id });
      await loadCfg();
      setLog(`已应用备份 ${id}`);
    } catch (e) {
      setLog(String(e));
    } finally {
      setBusy(false);
    }
  };

  const [boxOptions, setBoxOptions] = useState<{ id: string; title: string }[]>([]);
  useEffect(() => {
    if (page !== "boxes") return;
    void invoke<{ boxes: { id: string; title: string }[] }>("boxes_get")
      .then((r) => setBoxOptions((r.boxes || []).map((b) => ({ id: b.id, title: b.title }))))
      .catch(() => undefined);
  }, [page]);
  const boxesFirstId = () => boxOptions[0]?.id || "";

  const deleteBackup = async (id: string) => {
    try {
      await invoke("backup_delete", { id });
      setBackups(await invoke<{ id: string; time: number }[]>("backup_list"));
    } catch (e) {
      setLog(String(e));
    }
  };

  if (!ready) {
    return (
      <div className="shell">
        <header className="top">
          <div>
            <h1>NexDesk</h1>
            <p className="muted">首次启动 · 设置壁纸目录</p>
          </div>
        </header>
        <section className="card">
          <h2>壁纸目录</h2>
          <label className="field grow">
            图片目录
            <div className="file-row">
              <input
                className="input"
                value={cfg.imageDir}
                onChange={(e) => setCfg((c) => ({ ...c, imageDir: e.target.value }))}
              />
              <button onClick={() => pickDir("imageDir")}>浏览…</button>
            </div>
          </label>
          <label className="field grow" style={{ marginTop: 10 }}>
            视频目录
            <div className="file-row">
              <input
                className="input"
                value={cfg.videoDir}
                onChange={(e) => setCfg((c) => ({ ...c, videoDir: e.target.value }))}
              />
              <button onClick={() => pickDir("videoDir")}>浏览…</button>
            </div>
          </label>
          <div className="row" style={{ marginTop: 14 }}>
            <button className="primary" disabled={busy} onClick={saveDirs}>
              保存并扫描
            </button>
          </div>
          <p className="hint">图片与视频会进入同一「壁纸序列」；导入的新壁纸会移入这些目录。</p>
        </section>
        <section className="card">
          <h2>日志</h2>
          <div className="status">{log}</div>
        </section>
      </div>
    );
  }

  return (
    <div className="shell2">
      <aside className="sidenav">
        <h1>NexDesk</h1>
        <nav>
          {PAGES.map(([id, label]) => (
            <button
              key={id}
              className={`navbtn${page === id ? " on" : ""}`}
              onClick={() => setPage(id)}
            >
              {label}
            </button>
          ))}
        </nav>
      </aside>
      <main className="content">
        {page === "general" && (
          <>
            <section className="card">
              <h2>常规</h2>
              <div className="row">
                <button disabled={busy} onClick={() => setReady(false)}>
                  修改目录
                </button>
                <button
                  disabled={busy}
                  onClick={async () => {
                    const c = await invoke<AppConfig>("library_scan");
                    setCfg(c);
                    setLog(`已扫描 ${c.sequence.length} 项`);
                    void pumpThumbs();
                  }}
                >
                  重新扫描
                </button>
                <label
                  style={{
                    display: "flex",
                    alignItems: "center",
                    gap: 8,
                    fontSize: 12.5,
                    cursor: "pointer",
                    alignSelf: "center",
                  }}
                >
                  <input
                    type="checkbox"
                    checked={autoStart}
                    onChange={(e) => void toggleAutoStart(e.target.checked)}
                  />
                  开机自动启动 NexDesk
                </label>
                <label
                  style={{
                    display: "flex",
                    alignItems: "center",
                    gap: 8,
                    fontSize: 12.5,
                    cursor: "pointer",
                    alignSelf: "center",
                  }}
                >
                  <input
                    type="checkbox"
                    checked={hwAccel}
                    onChange={(e) => void toggleHwAccel(e.target.checked)}
                  />
                  硬件加速(关闭可解决渲染异常,重启生效)
                </label>
                <label style={CHECK_ROW}>
                  <input
                    type="checkbox"
                    checked={pauseFs}
                    onChange={(e) => void togglePauseFullscreen(e.target.checked)}
                  />
                  全屏/游戏时自动暂停装饰
                </label>
                <label style={CHECK_ROW}>
                  <input
                    type="checkbox"
                    checked={pauseBattery}
                    onChange={(e) => void togglePauseBattery(e.target.checked)}
                  />
                  使用电池时暂停(省电)
                </label>
              </div>
              {suspendInfo && (
                <p className="muted" style={{ fontSize: 11 }}>
                  ⏸ 已暂停天气层与壁纸轮换（{suspendInfo === "fullscreen" ? "全屏应用占用" : "电池供电"}），条件解除后自动恢复。
                </p>
              )}
              <p className="hint">
                双击桌面空白处显示/隐藏桌面图标 · 桌面空白处右键有快捷菜单(创建盒子 /
                切换图标 / 刷新壁纸)。
              </p>
              {seamInfo && (
                <p className="muted" style={{ fontSize: 10.5, opacity: 0.8 }}>
                  🔍 {seamInfo}
                  <button
                    style={{
                      marginLeft: 8,
                      border: "1px solid rgba(255,255,255,0.2)",
                      background: "rgba(255,60,60,0.25)",
                      color: "#ffd9d9",
                      borderRadius: 6,
                      padding: "1px 8px",
                      cursor: "pointer",
                      fontSize: 10.5,
                    }}
                    onClick={() => {
                      void invoke("wallpaper_apply_solid", {
                        color: "#ff2d2d",
                        restoreMs: 6000,
                      }).then(() => setLog("红屏检测中(6 秒):边缘变红=窗口已铺满"));
                    }}
                  >
                    红屏检测 6s
                  </button>
                </p>
              )}
            </section>
            <section className="card">
              <h2>日志</h2>
              <div className="status">{log}</div>
            </section>
          </>
        )}

        {page === "wallpaper" && (
          <section className="card">
            <h2>壁纸序列</h2>
            <div className="row">
              <button
                className="primary"
                disabled={busy || cfg.sequence.length === 0}
                onClick={applyNext}
              >
                播放下一张
              </button>
              <button disabled={busy} onClick={shuffle}>
                随机重排
              </button>
              <button disabled={busy} onClick={importWallpaper}>
                导入壁纸(移入目录)
              </button>
              <label className="field">
                自动切换
                <select
                  value={cfg.switchIntervalSec}
                  onChange={(e) => void setIntervalSec(Number(e.target.value))}
                >
                  {INTERVALS.map((i) => (
                    <option key={i.v} value={i.v}>
                      {i.label}
                    </option>
                  ))}
                </select>
              </label>
              <span className="path">
                {cfg.sequence[cfg.currentIndex]
                  ? `当前 [${cfg.currentIndex + 1}] ${cfg.sequence[cfg.currentIndex].name}`
                  : "空"}
              </span>
            </div>
            <div className="row" style={{ marginTop: 8 }}>
              <label className="field">
                填充方式
                <select
                  value={cfg.wallpaperFill}
                  onChange={(e) => {
                    const fill = e.target.value;
                    setBusy(true);
                    void invoke("wallpaper_fill_set", { fill })
                      .then((c) => {
                        setCfg(c as AppConfig);
                        setLog(`填充方式：${fill}`);
                      })
                      .catch((e) => setLog(String(e)))
                      .finally(() => setBusy(false));
                  }}
                >
                  <option value="fill">填充(裁切铺满)</option>
                  <option value="fit">适应(完整显示)</option>
                  <option value="stretch">拉伸</option>
                  <option value="center">居中</option>
                  <option value="tile">平铺</option>
                </select>
              </label>
            </div>
            <div className="seq">
              {cfg.sequence.slice(0, visibleCount).map((it, i) => (
                <div key={it.id} className={`seq-card ${i === cfg.currentIndex ? "on" : ""}`}>
                  <button className="thumb-btn" onClick={() => applyIndex(i)} title={it.path}>
                    {it.thumb ? (
                      <img
                        className="thumb"
                        src={convertFileSrc(it.thumb)}
                        alt=""
                        loading="lazy"
                        decoding="async"
                      />
                    ) : (
                      <div className="thumb video">
                        <span>{it.kind === "video" ? "VID" : "…"}</span>
                      </div>
                    )}
                    <span className="thumb-name">{it.name}</span>
                  </button>
                  <button className="del" onClick={() => deleteItem(it)} title="移到回收站">
                    ×
                  </button>
                </div>
              ))}
            </div>
            {cfg.sequence.length > visibleCount && (
              <button style={{ marginTop: 8 }} onClick={() => setVisibleCount((n) => n + 24)}>
                显示更多({cfg.sequence.length - visibleCount})
              </button>
            )}
            {video.isVideo && (
              <div className="row" style={{ alignItems: "center", marginTop: 10 }}>
                <button onClick={() => void patchVideo({ playing: !video.playing })}>
                  {video.playing ? "暂停视频" : "播放视频"}
                </button>
                <button onClick={() => void patchVideo({ muted: !video.muted })}>
                  {video.muted ? "取消静音" : "静音"}
                </button>
                <input
                  type="range"
                  min={0}
                  max={100}
                  value={video.volume}
                  disabled={video.muted}
                  onChange={(e) => void patchVideo({ volume: Number(e.target.value) })}
                  style={{ width: 130 }}
                />
                <span className="hint">
                  {video.volume}%{video.muted ? "（当前静音）" : ""}
                </span>
              </div>
            )}
            <p className="hint">
              缩略图点击即应用；「导入」把文件移入已设目录；删除进回收站。自动切换由后台线程执行,主窗口隐藏也照常工作。
            </p>
          </section>
        )}

        {page === "weather" && (
          <section className="card">
            <h2>天气</h2>
            <div className="row">
              <button
                className={cfg.weather.enabled ? "primary" : ""}
                disabled={busy}
                onClick={toggleWeather}
              >
                {cfg.weather.enabled ? "关闭天气层" : "开启天气层"}
              </button>
              <button disabled={busy} onClick={geoIp}>
                IP 自动定位
              </button>
              <label className="field">
                叠加模式
                <select
                  value={overlayMode}
                  onChange={(e) =>
                    setOverlayMode(e.target.value as "wallpaper" | "immersive")
                  }
                >
                  <option value="wallpaper">壁纸层(全屏雨,窗口在上)</option>
                  <option value="immersive">沉浸(窗边飞溅/滴水/积水,不盖窗口)</option>
                </select>
              </label>
              <label className="field">
                特效预设
                <select
                  value={fxPreset}
                  onChange={(e) => {
                    const p = e.target.value as FxPreset;
                    setFxPreset(p);
                  }}
                >
                  <optgroup label="天气(跟随天气层)">
                    {FX_PRESET_OPTIONS.filter((o) => !isSpecialFx(o.value)).map((o) => (
                      <option key={o.value} value={o.value}>
                        {o.label}
                      </option>
                    ))}
                  </optgroup>
                  <optgroup label="特效(可定时)">
                    {FX_PRESET_OPTIONS.filter((o) => isSpecialFx(o.value)).map((o) => (
                      <option key={o.value} value={o.value}>
                        {o.label}
                      </option>
                    ))}
                  </optgroup>
                </select>
              </label>
              {isSpecialFx(fxPreset) && (
                <label className="field">
                  出现时间(留空=不定时)
                  <span style={{ display: "flex", gap: 4, alignItems: "center" }}>
                    <input
                      type="time"
                      value={fxStart}
                      onChange={(e) => {
                        setFxStart(e.target.value);
                        void saveSchedule(e.target.value, fxEnd);
                      }}
                      style={timeInput}
                    />
                    <span>至</span>
                    <input
                      type="time"
                      value={fxEnd}
                      onChange={(e) => {
                        setFxEnd(e.target.value);
                        void saveSchedule(fxStart, e.target.value);
                      }}
                      style={timeInput}
                    />
                    {(fxStart || fxEnd) && (
                      <button onClick={() => {
                          setFxStart("");
                          setFxEnd("");
                          void saveSchedule("", "");
                        }}
                      >
                        清除
                      </button>
                    )}
                  </span>
                </label>
              )}
              <button
                disabled={busy || !cfg.weather.enabled}
                className={previewing ? "primary" : ""}
                onClick={() => void togglePreview()}
              >
                {previewing ? "返回真实天气" : "预览天气效果"}
              </button>
            </div>
            <div className="row" style={{ marginTop: 10 }}>
              <label className="field grow">
                搜索城市/地区
                <div className="file-row">
                  <input
                    className="input"
                    value={cityQuery}
                    onChange={(e) => setCityQuery(e.target.value)}
                    placeholder="惠州 / Shanghai / Tokyo…"
                    onKeyDown={(e) => {
                      if (e.key === "Enter") void searchCity();
                    }}
                  />
                  <button disabled={busy} onClick={searchCity}>
                    搜索
                  </button>
                </div>
              </label>
            </div>
            {cityHits.length > 0 && (
              <div className="seq">
                {cityHits.map((h, i) => (
                  <button key={`${h.name}-${i}`} className="seq-item" onClick={() => pickCity(h)}>
                    {h.name} · {h.admin} {h.country} · {Number(h.lat).toFixed(2)},
                    {Number(h.lon).toFixed(2)}
                  </button>
                ))}
              </div>
            )}
            <div className="row" style={{ marginTop: 10 }}>
              <label className="field">
                任务栏
                <select
                  value={taskbarMode}
                  onChange={(e) => void changeTaskbar(e.target.value)}
                >
                  <option value="off">默认</option>
                  <option value="alpha:150">半透明 60%(图标保留)</option>
                  <option value="alpha:90">较透 35%(图标保留)</option>
                  <option value="hidden">全透明(壁纸穿透,无图标)</option>
                  <option value="blur">模糊(壁纸穿透,无图标)</option>
                </select>
              </label>
              <span className="hint" style={{ alignSelf: "center", maxWidth: 430 }}>
                Win11 任务栏视觉走 DirectComposition,程序侧只做到半透明;图标保留的
                清晰透明请配合 TranslucentTB。
              </span>
            </div>
            {lastWeather && (
              <p className="hint" style={{ whiteSpace: "normal" }}>
                {lastWeather}
              </p>
            )}
            <p className="hint">
              当前：{cfg.weather.city} ({cfg.weather.country}) · {cfg.weather.lat.toFixed(3)},{" "}
              {cfg.weather.lon.toFixed(3)} · {cfg.weather.mode}
            </p>
            {cachedWeather && (
              <p className="hint">
                Dock 挂件读数：{cachedWeather.temperatureC.toFixed(1)}° ·{" "}
                {fxFromWmo(cachedWeather.weatherCode)} ·{" "}
                {new Date(cachedWeather.fetchedAt).toLocaleTimeString()}
              </p>
            )}
          </section>
        )}

        {page === "dock" && (
          <section className="card">
            <h2>Dock 栏(自建,透明自由)</h2>
            <DockManager onLog={setLog} />
          </section>
        )}

        {page === "boxes" && (
          <>
            <section className="card">
              <h2>桌面盒子(对标 DeskBox)</h2>
              <BoxesManager onLog={setLog} />
            </section>
            <section className="card">
              <h2>盒子主题</h2>
              <label style={{ display: "flex", alignItems: "center", gap: 10, fontSize: 12, margin: "6px 0" }}>
                <span style={{ width: 90, opacity: 0.8 }}>不透明度</span>
                <input
                  type="range"
                  min={0.2}
                  max={0.98}
                  step={0.02}
                  value={boxTheme.opacity}
                  onChange={(e) => void setThemeField({ opacity: Number(e.target.value) })}
                  style={{ flex: 1 }}
                />
                <span style={{ width: 34, textAlign: "right", opacity: 0.8 }}>
                  {Math.round(boxTheme.opacity * 100)}%
                </span>
              </label>
              <label style={{ display: "flex", alignItems: "center", gap: 10, fontSize: 12, margin: "6px 0" }}>
                <span style={{ width: 90, opacity: 0.8 }}>模糊度</span>
                <input
                  type="range"
                  min={0}
                  max={40}
                  step={1}
                  value={boxTheme.blur}
                  onChange={(e) => void setThemeField({ blur: Number(e.target.value) })}
                  style={{ flex: 1 }}
                />
                <span style={{ width: 34, textAlign: "right", opacity: 0.8 }}>
                  {boxTheme.blur}px
                </span>
              </label>
              <label
                style={{
                  display: "flex",
                  alignItems: "center",
                  gap: 8,
                  fontSize: 12.5,
                  margin: "6px 0",
                  cursor: "pointer",
                }}
              >
                <input
                  type="checkbox"
                  checked={boxTheme.showTitle}
                  onChange={(e) => void setThemeField({ showTitle: e.target.checked })}
                />
                显示盒子标题栏
              </label>
            </section>
            <section className="card">
              <h2>整理规则</h2>
              <p className="hint" style={{ marginTop: 0 }}>
                按后缀把桌面文件自动归入对应盒子。逗号分隔多个后缀,例如 .jpg,.png。
              </p>
              {rules.map((r, i) => (
                <div key={i} style={{ display: "flex", gap: 8, alignItems: "center", margin: "6px 0" }}>
                  <input
                    className="input"
                    style={{ maxWidth: 220 }}
                    value={r.exts}
                    placeholder=".jpg,.png"
                    onChange={(e) => {
                      const next = [...rules];
                      next[i] = { ...r, exts: e.target.value };
                      void saveRules(next);
                    }}
                  />
                  <span style={{ fontSize: 12, opacity: 0.6 }}>→</span>
                  <select
                    value={r.boxId}
                    onChange={(e) => {
                      const next = [...rules];
                      next[i] = { ...r, boxId: e.target.value };
                      void saveRules(next);
                    }}
                  >
                    <option value="">选择盒子…</option>
                    {boxOptions.map((b) => (
                      <option key={b.id} value={b.id}>
                        {b.title}
                      </option>
                    ))}
                  </select>
                  <button
                    onClick={() => void saveRules(rules.filter((_, j) => j !== i))}
                  >
                    删除
                  </button>
                </div>
              ))}
              <div className="row" style={{ marginTop: 10 }}>
                <button
                  onClick={() =>
                    void saveRules([...rules, { exts: "", boxId: boxesFirstId() }])
                  }
                >
                  ＋ 添加规则
                </button>
                <button className="primary" disabled={busy} onClick={() => void runOrganize()}>
                  立即整理桌面
                </button>
              </div>
            </section>
          </>
        )}

        {page === "backup" && (
          <section className="card">
            <h2>备份桌面布局</h2>
            <div className="row">
              <button className="primary" disabled={busy} onClick={() => void doBackup()}>
                立即备份
              </button>
              <span className="hint" style={{ alignSelf: "center" }}>
                每天自动备份一次,保留最近 7 份(盒子/壁纸/Dock 配置)。
              </span>
            </div>
            <div style={{ marginTop: 10, display: "flex", flexDirection: "column", gap: 6 }}>
              {backups.length === 0 && (
                <span style={{ fontSize: 12, opacity: 0.5 }}>还没有备份</span>
              )}
              {backups.map((b) => (
                <div key={b.id} style={{ display: "flex", alignItems: "center", gap: 8 }}>
                  <span className="path" style={{ flex: 1, whiteSpace: "normal" }}>
                    {new Date(b.time * 1000).toLocaleString("zh-CN", { hour12: false })}
                  </span>
                  <button onClick={() => void applyBackup(b.id)}>应用</button>
                  <button onClick={() => void deleteBackup(b.id)}>删除</button>
                </div>
              ))}
            </div>
          </section>
        )}

        {page === "about" && (
          <section className="card">
            <h2>关于</h2>
            <div style={{ textAlign: "center", padding: "18px 0" }}>
              <div style={{ fontSize: 20, fontWeight: 650 }}>NexDesk</div>
              <div className="muted" style={{ marginTop: 6 }}>
                壁纸引擎 · 桌面整理 · Dock
              </div>
              <div className="muted" style={{ marginTop: 14 }}>
                当前版本:0.1.0
              </div>
            </div>
          </section>
        )}
      </main>
    </div>
  );
}
