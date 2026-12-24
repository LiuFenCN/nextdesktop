import { useCallback, useEffect, useRef, useState } from "react";
import type React from "react";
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
} from "@nextdesktop/shared";
import { WindowShell } from "./win-shell";
import { BoxesManager } from "./boxes-manager";
import { DockManager } from "./dock-manager";
import { AboutPage } from "./settings/AboutPage";
import { AppearancePage } from "./settings/AppearancePage";
import { BackupPage } from "./settings/BackupPage";
import { BoxesPage } from "./settings/BoxesPage";
import { WidgetsPage } from "./settings/WidgetsPage";
import { GeneralPage } from "./settings/GeneralPage";
import { WallpaperPage } from "./settings/WallpaperPage";
import { WeatherPage, type CityHit } from "./settings/WeatherPage";
import {
  emptyCfg,
  PAGES,
  type AppConfig,
  type PageId,
} from "./settings/types";

/** macOS System Settings-style sidebar glyphs: white line art on a tinted tile. */
const NAV_META: Record<PageId, { bg: string; icon: React.ReactNode }> = {
  general: {
    bg: "linear-gradient(180deg,#9a9aa0,#6e6e73)",
    icon: (
      <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round">
        <circle cx="8" cy="8" r="2.4" />
        <path d="M8 2.2v1.8M8 12v1.8M2.2 8H4M12 8h1.8M3.9 3.9l1.3 1.3M10.8 10.8l1.3 1.3M12.1 3.9l-1.3 1.3M5.2 10.8l-1.3 1.3" />
      </svg>
    ),
  },
  appearance: {
    bg: "linear-gradient(180deg,#bf5af2,#8e44d8)",
    icon: (
      <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round">
        <path d="M8 2.2c3 0 5.3 2.1 5.3 4.6 0 1.6-1.2 2.4-2.4 2.4H9.7c-.8 0-1.3.6-1.3 1.3 0 .4.2.7.4 1 .2.3.3.6.3.9 0 .8-.7 1.3-1.5 1.3-2.9 0-5.2-2.4-5.2-5.6 0-3.3 2.5-5.9 5.6-5.9Z" />
        <circle cx="5.4" cy="8.4" r=".7" fill="currentColor" stroke="none" />
        <circle cx="6.9" cy="5.8" r=".7" fill="currentColor" stroke="none" />
        <circle cx="10" cy="5.6" r=".7" fill="currentColor" stroke="none" />
      </svg>
    ),
  },
  wallpaper: {
    bg: "linear-gradient(180deg,#3ea6ff,#0a6cff)",
    icon: (
      <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round">
        <rect x="2.2" y="3" width="11.6" height="10" rx="2" />
        <circle cx="5.6" cy="6.2" r="1.1" />
        <path d="M2.8 11.4l3-2.7 2.2 2 2-1.7 3.2 2.8" />
      </svg>
    ),
  },
  weather: {
    bg: "linear-gradient(180deg,#64d2ff,#0a84ff)",
    icon: (
      <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round">
        <path d="M4.6 12.2h7.1a2.5 2.5 0 0 0 .3-5 4 4 0 0 0-7.6-1 3 3 0 0 0 .2 6Z" />
        <path d="M6 13.8l-.5 1M9 13.8l-.5 1" />
      </svg>
    ),
  },
  dock: {
    bg: "linear-gradient(180deg,#7d7aff,#5856d6)",
    icon: (
      <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round">
        <rect x="1.8" y="2.6" width="12.4" height="10.8" rx="2" />
        <path d="M1.8 10.2h12.4" />
        <path d="M4.2 12.1h.1M6.8 12.1h.1M9.4 12.1h.1M12 12.1h.1" strokeWidth="1.8" />
      </svg>
    ),
  },
  boxes: {
    bg: "linear-gradient(180deg,#ffb340,#ff9500)",
    icon: (
      <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinejoin="round">
        <rect x="2.4" y="2.4" width="4.6" height="4.6" rx="1" />
        <rect x="9" y="2.4" width="4.6" height="4.6" rx="1" />
        <rect x="2.4" y="9" width="4.6" height="4.6" rx="1" />
        <rect x="9" y="9" width="4.6" height="4.6" rx="1" />
      </svg>
    ),
  },
  widgets: {
    bg: "linear-gradient(180deg,#5be36e,#28b84c)",
    icon: (
      <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinejoin="round">
        <rect x="2" y="2" width="5.2" height="5.2" rx="1.4" />
        <rect x="8.8" y="2" width="5.2" height="5.2" rx="1.4" />
        <rect x="2" y="8.8" width="5.2" height="5.2" rx="2.6" />
        <rect x="8.8" y="8.8" width="5.2" height="5.2" rx="1.4" />
      </svg>
    ),
  },
  backup: {
    bg: "linear-gradient(180deg,#66d4cf,#30b0c7)",
    icon: (
      <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round">
        <path d="M3 6.2A5.4 5.4 0 1 1 2.7 9" />
        <path d="M2.7 2.8v3.5h3.5" />
        <path d="M8 5.4V8l1.8 1.1" />
      </svg>
    ),
  },
  about: {
    bg: "linear-gradient(180deg,#9a9aa0,#6e6e73)",
    icon: (
      <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round">
        <circle cx="8" cy="8" r="5.6" />
        <path d="M8 7.2v3.4" />
        <circle cx="8" cy="5.1" r=".7" fill="currentColor" stroke="none" />
      </svg>
    ),
  },
};

const NAV_GROUPS: PageId[][] = [
  ["general", "appearance", "wallpaper", "weather"],
  ["dock", "boxes", "widgets"],
  ["backup", "about"],
];

const PAGE_SUBTITLE: Partial<Record<PageId, string>> = {
  general: "启动、目录与后台行为",
  appearance: "主题、材质与圆角",
  wallpaper: "静态 · 动态 · 程序",
  weather: "天气层与窗口特效",
  dock: "程序坞与最近使用",
  boxes: "桌面整理盒子",
  widgets: "桌面小组件",
  backup: "配置快照与恢复",
  about: "关于 NextDesktop",
};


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
  // 程序 3D 壁纸动画控件，同样镜像自 Rust 广播。
  type ProgramCtrlState = {
    playing: boolean;
    speed: number;
    autoRotate: boolean;
    clip: string;
    cameraRev: number;
  };
  type ProgramClipOption = { name: string; duration: number; loop: boolean };
  const [program, setProgram] = useState<ProgramCtrlState & { isProgram: boolean }>({
    isProgram: false,
    playing: true,
    speed: 1,
    autoRotate: false,
    clip: "",
    cameraRev: 0,
  });
  const [programClips, setProgramClips] = useState<ProgramClipOption[]>([]);
  // Schedule and taskbar accent are stored in nextdesktop-config.json (they used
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
    autoCollapse: false,
  });
  const [hwAccel, setHwAccel] = useState(true);
  const [pauseFs, setPauseFs] = useState(true);
  const [pauseBattery, setPauseBattery] = useState(false);
  const [suspendInfo, setSuspendInfo] = useState("");
  const [rules, setRules] = useState<{ exts: string; keywords: string; boxId: string }[]>([]);
  const [autoOrganize, setAutoOrganize] = useState(false);
  const [backups, setBackups] = useState<{ id: string; time: number }[]>([]);

  useEffect(() => {
    void invoke<boolean>("autostart_get").then(setAutoStart).catch(() => undefined);
    void invoke<{ opacity: number; blur: number; showTitle: boolean; autoCollapse: boolean }>(
      "boxes_theme_get",
    )
      .then((t) => setBoxTheme({ ...t, autoCollapse: t.autoCollapse === true }))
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
      overlayMode?: string;
      preset?: string;
    }>("fx_get_config")
      .then((c) => {
        setFxStart(c.scheduleStart || "");
        setFxEnd(c.scheduleEnd || "");
        // Preview mode is stored with the FX config, so the button says the
        // truth after a restart instead of resetting to "预览天气效果".
        setPreviewing(c.followWeather === false);
        // The overlay mode and the chosen preset are config, not view state:
        // rebuilding them from the defaults on every boot is what made 沉浸
        // look "not saved" after a restart.
        if (c.overlayMode === "immersive" || c.overlayMode === "wallpaper") {
          setOverlayMode(c.overlayMode);
        }
        if (c.preset) setFxPreset(c.preset as FxPreset);
      })
      .catch(() => undefined);
  }, []);

  // Every settings write should be visible at once. Instead of trusting each
  // page to remember its own re-apply call (which is how "改完要重开设置窗口"
  // slipped in), one debounced nudge pushes the current state to the dock
  // strip, the weather surfaces and the taskbar. Skipped on first render.
  const liveSkip = useRef(true);
  useEffect(() => {
    if (liveSkip.current) {
      liveSkip.current = false;
      return;
    }
    const t = window.setTimeout(() => {
      void invoke("settings_live_apply").catch(() => undefined);
    }, 180);
    return () => window.clearTimeout(t);
  }, [
    cfg,
    fxPreset,
    overlayMode,
    fxStart,
    fxEnd,
    taskbarMode,
    hwAccel,
    pauseFs,
    pauseBattery,
    boxTheme,
  ]);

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
      const [wp, ctrl, pCtrl, pClips] = await Promise.all([
        invoke<{ kind: string }>("wallpaper_current"),
        invoke<{ playing: boolean; muted: boolean; volume: number }>(
          "wallpaper_video_get",
        ),
        invoke<ProgramCtrlState>("wallpaper_program_get"),
        invoke<ProgramClipOption[]>("wallpaper_program_clips_get"),
      ]);
      setVideo((v) => ({ ...v, isVideo: wp.kind === "video", ...ctrl }));
      setProgram((p) => ({ ...p, isProgram: wp.kind === "program", ...pCtrl }));
      setProgramClips(pClips);
    } catch {
      /* the row is best-effort */
    }
  }, []);

  useEffect(() => {
    if (page === "wallpaper") void reloadVideoRow();
  }, [page, reloadVideoRow]);

  useEffect(() => {
    const unP = listen<ProgramCtrlState>("wallpaper://program", (e) => {
      setProgram((p) => ({ ...p, ...e.payload }));
    });
    const unC = listen<ProgramClipOption[]>("wallpaper://program-clips", (e) => {
      setProgramClips(e.payload);
    });
    return () => {
      void unP.then((f) => f());
      void unC.then((f) => f());
    };
  }, []);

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
  const patchProgram = useCallback(
    async (patch: {
      playing?: boolean;
      speed?: number;
      rotate?: boolean;
      clip?: string;
      reset?: boolean;
    }) => {
      try {
        const next = await invoke<ProgramCtrlState>("wallpaper_program_set", patch);
        setProgram((p) => ({ ...p, ...next }));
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
    void invoke<{ exts: string; keywords: string; boxId: string }[]>("organize_rules_get")
      .then((r) => setRules(r || []))
      .catch(() => undefined);
    void invoke<boolean>("organize_auto_get")
      .then(setAutoOrganize)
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

  const saveRules = async (next: { exts: string; keywords: string; boxId: string }[]) => {
    setRules(next);
    try {
      await invoke("organize_rules_set", {
        rules: next.map((r) => ({ exts: r.exts, keywords: r.keywords, boxId: r.boxId })),
      });
    } catch (e) {
      setLog(String(e));
    }
  };

  const toggleAutoOrganize = async (on: boolean) => {
    setAutoOrganize(on);
    try {
      await invoke("organize_auto_set", { enabled: on });
      setLog(on ? "已开启实时自动整理" : "已关闭实时自动整理");
    } catch (e) {
      setAutoOrganize(!on);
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

  /**
   * The overlay mode is a real setting, not a view toggle. `fx.overlay_mode` is
   * what the native layer reads every frame, so the select has to write it
   * through `fx_set_config` (which persists it too) — the old handler only
   * touched React state, which is why 沉浸 never did anything and why the
   * choice was gone after a restart.
   */
  const changeOverlayMode = async (mode: "wallpaper" | "immersive") => {
    setOverlayMode(mode);
    try {
      const cur = await invoke<FxConfig>("fx_get_config");
      await invoke("fx_set_config", { config: { ...cur, overlayMode: mode } });
      // Show the result now. `fx_set_config` only pushes params to a layer that
      // is already on screen; when it is hidden or has drifted out of its slot
      // the switch looked like "切了模式但天气没了". The layer is re-asserted
      // (shown, re-anchored above the desktop) and restarted if it stopped.
      // Harmless when the weather is off: the command then reports "off".
      const re = await invoke<string>("weather_layer_reassert").catch(() => "");
      setLog(
        mode === "immersive"
          ? "已切到沉浸模式 · 雨滴沿窗口边沿飞溅、窗底积水滴水" +
              (re ? ` (${re})` : "")
          : "已切到壁纸层 · 雨滴自由下落铺满全屏" + (re ? ` (${re})` : ""),
      );
    } catch (e) {
      setLog(String(e));
    }
  };

  /**
   * Continuous preview: while a preview is pinned, picking another effect has
   * to swap it in place. Previously the choice only reached React state, so the
   * layer kept showing the old preset until 返回真实天气 was pressed and the
   * preview reopened.
   */
  const changeFxPreset = async (p: FxPreset) => {
    setFxPreset(p);
    if (!previewing) return;
    try {
      const cur = await invoke<FxConfig>("fx_get_config");
      const intensity = Math.max(demoIntensityFor(p), 0.45);
      await invoke("fx_set_config", {
        config: { ...cur, preset: p, intensity, paused: false, followWeather: false },
      });
      setLog(`预览特效：${p} · ${Math.round(intensity * 100)}%(切换即生效,再点按钮返回真实天气)`);
    } catch (e) {
      setLog(String(e));
    }
  };

  const changeTaskbar = async (mode: string) => {
    setTaskbarMode(mode);
    try {
      // The command persists the choice into nextdesktop-config.json — the panel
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

  const pickDir = async (which: "imageDir" | "videoDir" | "programDir") => {
    const p = await open({ directory: true, multiple: false });
    if (typeof p === "string") setCfg((c) => ({ ...c, [which]: p }));
  };

  const saveDirs = async () => {
    setBusy(true);
    try {
      await invoke("config_set", {
        imageDir: cfg.imageDir,
        videoDir: cfg.videoDir,
        programDir: cfg.programDir,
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

  /**
   * Remove one wallpaper item.
   *
   * No `window.confirm`: inside a WebView the native confirm blocks the page
   * (and could render behind the frameless window), which read as "delete is
   * stuck". The page asks for confirmation inline, and this call itself is
   * async on both sides — the Rust side moves the file/folder to the bin on a
   * worker thread.
   */
  const deleteItem = async (it: SequenceLike) => {
    setBusy(true);
    setLog(`正在移除 ${it.name || it.path}…`);
    try {
      const r = await invoke<{
        msg: string;
        config: AppConfig;
        wasCurrent: boolean;
      }>("wallpaper_delete", { path: it.path });
      setCfg(r.config);
      const video2 = r.config.sequence[r.config.currentIndex];
      setLog(
        r.wasCurrent
          ? `${r.msg} · 已切换到 ${video2?.name ?? "（无壁纸）"}`
          : `${r.msg} · ${it.name || it.path}`,
      );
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
        autoCollapse: next.autoCollapse,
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
            <h1>NextDesktop</h1>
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
          <label className="field grow" style={{ marginTop: 10 }}>
            程序壁纸目录（本地 3D 场景 / GLB）
            <div className="file-row">
              <input
                className="input"
                value={cfg.programDir}
                onChange={(e) => setCfg((c) => ({ ...c, programDir: e.target.value }))}
              />
              <button onClick={() => pickDir("programDir")}>浏览…</button>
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
        {NAV_GROUPS.map((group, gi) => (
          <div key={gi} className={gi === 0 ? "sidenav-nav" : "sidenav-group"}>
            {group.map((id) => {
              const label = PAGES.find(([pid]) => pid === id)?.[1] ?? id;
              const meta = NAV_META[id];
              return (
                <button
                  key={id}
                  className={`navbtn${page === id ? " on" : ""}`}
                  onClick={() => setPage(id)}
                >
                  <span className="nav-ico" style={{ background: meta.bg }} aria-hidden="true">
                    {meta.icon}
                  </span>
                  <span>{label}</span>
                </button>
              );
            })}
          </div>
        ))}
      </aside>
      <main className="content">
        <header className="page-head">
          <h1>{PAGES.find(([pid]) => pid === page)?.[1] ?? ""}</h1>
          <span className="page-sub">{PAGE_SUBTITLE[page] ?? ""}</span>
        </header>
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

        {page === "appearance" && <AppearancePage onLog={(l) => setLog(l)} />}

        {page === "wallpaper" && (
          <WallpaperPage
            cfg={cfg}
            busy={busy}
            video={video}
        program={program}
        programClips={programClips}
            onApplyNext={() => void applyNext()}
            onShuffle={() => void shuffle()}
            onImport={() => void importWallpaper()}
            onIntervalChange={(sec) => void setIntervalSec(sec)}
            onApplyIndex={(i) => void applyIndex(i)}
            onDeleteItem={(it) => deleteItem(it)}
            onRandomChange={(on) => void setSequenceRandom(on)}
            onFillChange={changeFill}
            onPatchVideo={(patch) => void patchVideo(patch)}
        onPatchProgram={(patch) => void patchProgram(patch)}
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
            onOverlayMode={(m) => void changeOverlayMode(m)}
            onFxPreset={(p) => void changeFxPreset(p)}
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
            autoOrganize={autoOrganize}
            onThemeField={(patch) => void setThemeField(patch)}
            onSaveRules={(r) => void saveRules(r)}
            onFirstBoxId={boxesFirstId}
            onRunOrganize={() => void runOrganize()}
            onAutoOrganize={(on) => void toggleAutoOrganize(on)}
            onLog={(line) => setLog(line)}
          />
        )}

        {page === "widgets" && <WidgetsPage onLog={(line) => setLog(line)} />}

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
