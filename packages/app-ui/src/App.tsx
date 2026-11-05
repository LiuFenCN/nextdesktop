import { useCallback, useEffect, useRef, useState } from "react";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import {
  demoIntensityFor,
  fxFromWmo,
  toneOfLuma,
  type FxConfig,
  type FxPreset,
  type SequenceLike,
  type WeatherSnapshot,
} from "@nexdesk/shared";
import { WindowShell } from "./win-shell";
import { BoxesManager } from "./boxes-manager";
import { DockManager } from "./dock-manager";
import { AboutPage } from "./settings/AboutPage";
import { BackupPage } from "./settings/BackupPage";
import { BoxesPage } from "./settings/BoxesPage";
import { GeneralPage } from "./settings/GeneralPage";
import { WallpaperPage } from "./settings/WallpaperPage";
import { WeatherPage, type CityHit } from "./settings/WeatherPage";
import {
  emptyCfg,
  PAGES,
  type AppConfig,
  type PageId,
} from "./settings/types";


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
  const [page, setPage] = useState<PageId>("general");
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
    void invoke<{
      scheduleStart?: string;
      scheduleEnd?: string;
      followWeather?: boolean;
    }>("fx_get_config")
      .then((c) => {
        setFxStart(c.scheduleStart || "");
        setFxEnd(c.scheduleEnd || "");
        // Preview mode is stored with the FX config, so the button says the
        // truth after a restart instead of resetting to "预览天气效果".
        setPreviewing(c.followWeather === false);
      })
      .catch(() => undefined);
  }, []);

  // Day/night for the settings window. Same number the boxes and the dock use,
  // so opening settings over a bright wallpaper cannot leave a black plate
  // floating on a white desktop.
  useEffect(() => {
    const pull = () =>
      void invoke<number | null>("theme_luma")
        .then((l) => {
          document.documentElement.dataset.tone = toneOfLuma(l);
        })
        .catch(() => undefined);
    pull();
    const un = listen("wallpaper://changed", pull);
    return () => {
      void un.then((f) => f());
    };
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
      const r = await invoke<{ moved: number; skipped: number; failed: number }>(
        "organize_execute"
      );
      setLog(
        `整理完成：移动 ${r.moved} 个，留在桌面 ${r.skipped} 个` +
          (r.failed ? `，${r.failed} 个没能移动（规则或权限问题，详见日志）` : "")
      );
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
        // Back to the real thing: read the cached snapshot instead of spending
        // another quota-limited request just to undo a preview.
        const w =
          (await invoke<WeatherSnapshot | null>("weather_last")) ??
          (await invoke<WeatherSnapshot>("weather_fetch", {
            lat: cfg.weather.lat,
            lon: cfg.weather.lon,
          }));
        // The old code forced `rain` at 0.7 whenever the real weather had no
        // precipitation, so "返回真实天气" kept raining — it looked exactly like
        // the preview it claimed to leave.
        await invoke("fx_set_config", {
          config: {
            preset: (w.fx || "clear") as FxPreset,
            intensity: Math.max(0, Math.min(1, w.intensity)),
            quality: "balanced",
            windDeg: w.windDirectionDeg || 200,
            windSpeedKmh: w.windSpeedKmh || 12,
            paused: false,
            overlayMode,
            followWeather: true,
          } as FxConfig,
        });
        setPreviewing(false);
        setLog(
          `已返回真实天气 · ${cfg.weather.city} ${w.temperatureC.toFixed(1)}°C ` +
            `${w.fx || fxFromWmo(w.weatherCode)}` +
            (w.intensity > 0.05 ? "" : " · 无降水,特效已停"),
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
            // Stick to the chosen effect: with this persisted, the 10-minute
            // weather round can no longer overwrite a preview.
            followWeather: false,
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

  const [cityHits, setCityHits] = useState<CityHit[]>([]);

  const loadCfg = useCallback(async () => {
    try {
      const c = await invoke<AppConfig>("config_get");
      setCfg(c);
      const need = !c.imageDir?.trim() && !c.videoDir?.trim();
      setReady(!need);
      setLog(need ? "请先设置壁纸目录" : `序列 ${c.sequence.length} 项`);
    } catch (e) {
      setLog(String(e));
      setReady(true);
    }
  }, []);

  useEffect(() => {
    void loadCfg();
  }, [loadCfg]);

  // Thumbnails are backfilled by a Rust thread (`spawn_thumb_backfill`), which
  // is the only place that can do it now that the settings window is built on
  // demand. This merges just the resulting thumb paths into the local copy — a
  // whole-config replace would roll back edits the page has not saved yet, such
  // as a directory someone picked.
  useEffect(() => {
    let disposed = false;
    let un: (() => void) | undefined;
    void listen("thumbs://batch", () => {
      void invoke<AppConfig>("config_get")
        .then((fresh) => {
          if (disposed) return;
          const byPath = new Map(fresh.sequence.map((s) => [s.path, s.thumb]));
          setCfg((c) => ({
            ...c,
            sequence: c.sequence.map((it) => ({
              ...it,
              thumb: byPath.get(it.path) ?? it.thumb,
            })),
          }));
        })
        .catch(() => undefined);
    }).then((f) => {
      if (disposed) f();
      else un = f;
    });
    return () => {
      disposed = true;
      un?.();
    };
  }, []);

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

  const changeFill = (fill: string) => {
    setBusy(true);
    void invoke("wallpaper_fill_set", { fill })
      .then((c) => {
        setCfg(c as AppConfig);
        setLog(`填充方式：${fill}`);
      })
      .catch((e) => setLog(String(e)))
      .finally(() => setBusy(false));
  };

  const setSequenceRandom = async (on: boolean) => {
    setBusy(true);
    try {
      const c = await invoke<AppConfig>("sequence_random_set", { on });
      setCfg(c);
      setLog(on ? "自动切换改为随机顺序" : "自动切换按列表顺序推进");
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
    // The label flips now rather than when the chain finishes. The chain can
    // still include a network fetch (cold cache), and a button that keeps saying
    // 「开启天气层」 while it works is what read as a hang. Reverted in `catch`.
    setCfg((c) => ({ ...c, weather: { ...c.weather, enabled: next } }));
    try {
      let summary = "无天气数据";
      let presetLabel = "clear";
      if (next) {
        // Only fetched when turning weather ON. It used to run on both paths, so
        // switching off spent a request the very moment the user said stop.
        // `weather_ensure` reuses the reading the 10-minute round already has
        // instead of paying for a second one on every click. The panel used to
        // keep a second copy of those intensity rules here and the two could
        // disagree, so only the unreachable-source fallback still writes a config.
        let fallback: FxConfig | null = null;
        try {
          const w = await invoke<WeatherSnapshot>("weather_ensure", {
            lat: cfg.weather.lat,
            lon: cfg.weather.lon,
          });
          presetLabel = w.fx;
          summary = `${cfg.weather.city} ${w.temperatureC}°C ${fxFromWmo(w.weatherCode)} ${w.precipitationMm}mm`;
          setLastWeather(
            `🌡 ${w.temperatureC.toFixed(1)}°C · ☁ 云量 ${Math.round(w.cloudCover)}% · 🌬 风 ${Math.round(w.windSpeedKmh)}km/h(${Math.round(w.windDirectionDeg)}°) · 🌧 降水 ${w.precipitationMm.toFixed(1)}mm · ❄ 雪 ${w.snowfallCm.toFixed(1)}cm · ${w.isDay ? "白天" : "夜间"}`,
          );
        } catch (we) {
          presetLabel = "cloudy";
          summary = `天气源不可达，显示多云 · ${String(we)}`;
          setLastWeather(`天气源不可达，显示多云 · ${String(we)}`);
          fallback = {
            preset: "cloudy",
            intensity: 0.25,
            quality: "balanced",
            windDeg: 200,
            windSpeedKmh: 12,
            paused: false,
            overlayMode,
            followWeather: true,
          } as FxConfig;
        }
        if (fallback) await invoke("fx_set_config", { config: fallback });
        await invoke("weather_set_enabled", { enabled: true });
        const msg = await invoke<string>("weather_layer_start", { res: "1080p" });
        setLog(`天气开 · ${summary} · ${presetLabel} · ${msg}`);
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
            followWeather: true,
          } as FxConfig,
        });
        await invoke("weather_set_enabled", { enabled: false });
        setPreviewing(false);
        setLog("天气已关闭");
      }
    } catch (e) {
      setCfg((c) => ({ ...c, weather: { ...c.weather, enabled: !next } }));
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
    <WindowShell>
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
    </WindowShell>
    );
  }

  return (
    <WindowShell>
    <div className="shell2">
      <aside className="sidenav">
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
          <GeneralPage
            busy={busy}
            log={log}
            autoStart={autoStart}
            hwAccel={hwAccel}
            pauseFs={pauseFs}
            pauseBattery={pauseBattery}
            suspendInfo={suspendInfo}
            onEditDirs={() => setReady(false)}
            onRescan={async () => {
              const c = await invoke<AppConfig>("library_scan");
              setCfg(c);
              setLog(`已扫描 ${c.sequence.length} 项`);
            }}
            onToggleAutoStart={(on) => void toggleAutoStart(on)}
            onToggleHwAccel={(on) => void toggleHwAccel(on)}
            onTogglePauseFullscreen={(on) => void togglePauseFullscreen(on)}
            onTogglePauseBattery={(on) => void togglePauseBattery(on)}
          />
        )}

        {page === "wallpaper" && (
          <WallpaperPage
            cfg={cfg}
            busy={busy}
            video={video}
            onApplyNext={() => void applyNext()}
            onShuffle={() => void shuffle()}
            onImport={() => void importWallpaper()}
            onIntervalChange={(sec) => void setIntervalSec(sec)}
            onApplyIndex={(i) => void applyIndex(i)}
            onDeleteItem={(it) => void deleteItem(it)}
            onRandomChange={(on) => void setSequenceRandom(on)}
            onFillChange={changeFill}
            onPatchVideo={(patch) => void patchVideo(patch)}
          />
        )}

        {page === "weather" && (
          <WeatherPage
            cfg={cfg}
            busy={busy}
            overlayMode={overlayMode}
            fxPreset={fxPreset}
            fxStart={fxStart}
            fxEnd={fxEnd}
            previewing={previewing}
            cityQuery={cityQuery}
            cityHits={cityHits}
            taskbarMode={taskbarMode}
            lastWeather={lastWeather}
            cachedWeather={cachedWeather}
            onToggleWeather={() => void toggleWeather()}
            onGeoIp={() => void geoIp()}
            onOverlayMode={setOverlayMode}
            onFxPreset={setFxPreset}
            onFxStart={(v) => {
              setFxStart(v);
              void saveSchedule(v, fxEnd);
            }}
            onFxEnd={(v) => {
              setFxEnd(v);
              void saveSchedule(fxStart, v);
            }}
            onClearSchedule={() => {
              setFxStart("");
              setFxEnd("");
              void saveSchedule("", "");
            }}
            onPreview={() => void togglePreview()}
            onCityQuery={setCityQuery}
            onSearchCity={() => void searchCity()}
            onPickCity={(h) => void pickCity(h)}
            onTaskbarMode={(m) => void changeTaskbar(m)}
          />
        )}

        {page === "dock" && (
          <section className="card">
            <h2>Dock 栏(自建,透明自由)</h2>
            <DockManager onLog={setLog} />
          </section>
        )}

        {page === "boxes" && (
          <BoxesPage
            busy={busy}
            boxTheme={boxTheme}
            rules={rules}
            boxOptions={boxOptions}
            onThemeField={(patch) => void setThemeField(patch)}
            onSaveRules={(r) => void saveRules(r)}
            onFirstBoxId={boxesFirstId}
            onRunOrganize={() => void runOrganize()}
            onLog={(line) => setLog(line)}
          />
        )}

        {page === "backup" && (
          <BackupPage
            busy={busy}
            backups={backups}
            onBackup={() => void doBackup()}
            onApply={(id) => void applyBackup(id)}
            onDelete={(id) => void deleteBackup(id)}
          />
        )}

        {page === "about" && <AboutPage />}
      </main>
    </div>
    </WindowShell>
  );
}
