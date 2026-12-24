// Dock management card — pin apps, toggle the strip, remove entries.
import { useCallback, useEffect, useRef, useState } from "react";
import type React from "react";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";

type DockItem = { name: string; path: string; icon: string };

const btn: React.CSSProperties = {
  border: "1px solid rgba(var(--fg-rgb),0.14)",
  background: "rgba(var(--fg-rgb),0.06)",
  color: "var(--fg)",
  borderRadius: 8,
  padding: "5px 10px",
  cursor: "pointer",
  fontSize: 12,
};

const btnPrimary: React.CSSProperties = {
  ...btn,
  background: "rgba(var(--accent-rgb), 0.35)",
  borderColor: "rgba(var(--accent-rgb), 0.8)",
};

type DockSettings = {
  align: string;
  iconSize: number;
  iconSpacing: number;
  cornerRadius: number;
  yOffset: number;
  customX?: number;
  autohideTaskbar?: boolean;
  /** Display the dock anchors to; -1 = whichever display it sits on. */
  monitor?: number;
  showClock?: boolean;
  clockSeconds?: boolean;
  clockDate?: boolean;
  showWeather?: boolean;
  /** Transport keys + title guess block, left of the system area. */
  showMedia?: boolean;
  /** Tuck the strip away while another window owns its band. */
  autoHide?: boolean;
  /** How long the band must stay claimed before the strip tucks away (ms). */
  hideDelayMs?: number;
  /** How long the pointer must rest on the bottom edge before it comes back. */
  revealDelayMs?: number;
};

type DisplayInfo = {
  index: number;
  name: string;
  width: number;
  height: number;
  dpi: number;
  scale: number;
  primary: boolean;
};

// Clock-area flags, saved through their own command so a slider save never
// resurrects a hidden clock.
type ClockKey = "showClock" | "clockSeconds" | "clockDate" | "showWeather" | "showMedia";

export function DockManager({ onLog }: { onLog: (msg: string) => void }) {
  const [enabled, setEnabled] = useState(false);
  const [items, setItems] = useState<DockItem[]>([]);
  const [blocked, setBlocked] = useState<string[]>([]);
  const [settings, setSettings] = useState<DockSettings>({
    align: "center",
    iconSize: 48,
    iconSpacing: 12,
    autohideTaskbar: false,
    cornerRadius: 22,
    yOffset: 0,
    monitor: -1,
    showClock: true,
    clockSeconds: false,
    clockDate: true,
    showWeather: false,
    showMedia: false,
    autoHide: true,
    hideDelayMs: 1200,
    revealDelayMs: 350,
  });
  const [displays, setDisplays] = useState<DisplayInfo[]>([]);

  const reload = useCallback(async () => {
    try {
      const r = await invoke<{ enabled: boolean; items: DockItem[] }>("dock_get");
      setItems(r.items || []);
      setEnabled(r.enabled === true);
      setBlocked((await invoke<string[]>("dock_blocked")) || []);
      setDisplays((await invoke<DisplayInfo[]>("display_monitors")) || []);
      const s = await invoke<DockSettings>("dock_get_settings");
      if (s && s.iconSize) setSettings(s);
    } catch {
      /* first run */
    }
  }, []);

  useEffect(() => {
    void reload();
    // A resolution/monitor change rewrites the picker's option list.
    const un = listen("nextdesktop://display", () => void reload());
    return () => {
      void un.then((f) => f());
    };
  }, [reload]);

  const toggle = useCallback(async () => {
    try {
      const msg = await invoke<string>("dock_set_enabled", { enabled: !enabled });
      setEnabled(!enabled);
      onLog(msg);
      await reload();
    } catch (e) {
      onLog(String(e));
    }
  }, [enabled, onLog, reload]);

  // Slider drags fire an onChange per pixel. Updating the local state at once
  // keeps the control responsive, while the IPC save (which rewrites the dock
  // config and pokes the native strip) is coalesced to the last value.
  const saveTimer = useRef<number | null>(null);
  const saveSettings = useCallback(
    (next: DockSettings) => {
      setSettings(next);
      if (saveTimer.current !== null) window.clearTimeout(saveTimer.current);
      saveTimer.current = window.setTimeout(() => {
        saveTimer.current = null;
        void (async () => {
          try {
            await invoke("dock_set_settings", {
              align: next.align,
              iconSize: next.iconSize,
              iconSpacing: next.iconSpacing,
              cornerRadius: next.cornerRadius,
              yOffset: next.yOffset,
              autohideTaskbar: next.autohideTaskbar === true,
              monitor: next.monitor ?? -1,
              hideDelayMs: next.hideDelayMs ?? 1200,
              revealDelayMs: next.revealDelayMs ?? 350,
            });
            onLog("Dock 外观已更新");
          } catch (e) {
            onLog(String(e));
          }
        })();
      }, 160);
    },
    [onLog],
  );

  useEffect(() => {
    return () => {
      if (saveTimer.current !== null) window.clearTimeout(saveTimer.current);
    };
  }, []);

  // Auto-hide rides its own command for the same reason the clock flags do:
  // `dock_set_settings` carries appearance only, so a slider save can never
  // re-tuck a strip the user just chose to keep on screen.
  const saveAutoHide = useCallback(
    async (on: boolean) => {
      setSettings((s) => ({ ...s, autoHide: on }));
      try {
        await invoke("dock_set_auto_hide", { on });
        onLog(on ? "Dock 会在被窗口占用时自动收起" : "Dock 不再自动收起");
      } catch (e) {
        onLog(String(e));
      }
    },
    [onLog],
  );

  const saveClock = useCallback(
    async (key: ClockKey, value: boolean) => {
      setSettings((s) => {
        const next = { ...s };
        if (key === "showClock") next.showClock = value;
        if (key === "clockSeconds") next.clockSeconds = value;
        if (key === "clockDate") next.clockDate = value;
        if (key === "showWeather") next.showWeather = value;
        if (key === "showMedia") next.showMedia = value;
        return next;
      });
      try {
        // One flag per call: the Rust command treats null as "leave as-is".
        await invoke("dock_set_clock_flags", {
          show: key === "showClock" ? value : null,
          seconds: key === "clockSeconds" ? value : null,
          date: key === "clockDate" ? value : null,
          weather: key === "showWeather" ? value : null,
          media: key === "showMedia" ? value : null,
        });
      } catch (e) {
        onLog(String(e));
      }
    },
    [onLog],
  );

  const unblock = useCallback(
    async (exe: string) => {
      try {
        await invoke("dock_unblock", { exe });
        setBlocked((await invoke<string[]>("dock_blocked")) || []);
        onLog(`已解除屏蔽:${exe}`);
      } catch (e) {
        onLog(String(e));
      }
    },
    [onLog],
  );

  const addApps = useCallback(async () => {
    try {
      const picked = await open({
        multiple: true,
        filters: [{ name: "应用", extensions: ["exe", "lnk", "bat", "cmd", "url"] }],
      });
      const paths = Array.isArray(picked) ? picked : picked ? [picked] : [];
      if (!paths.length) return;
      const r = await invoke<{ added: number }>("dock_add", { paths });
      onLog(`Dock 已添加 ${r.added} 个应用`);
      await reload();
    } catch (e) {
      onLog(String(e));
    }
  }, [onLog, reload]);

  const [menuApps, setMenuApps] = useState<{ name: string; path: string }[]>([]);
  const [menuOpen, setMenuOpen] = useState(false);

  const openStartMenuPicker = useCallback(async () => {
    try {
      const r = await invoke<{ name: string; path: string }[]>("start_menu_apps");
      setMenuApps(r || []);
      setMenuOpen(true);
    } catch (e) {
      onLog(String(e));
    }
  }, [onLog]);

  const addFromMenu = useCallback(
    async (path: string) => {
      try {
        await invoke("dock_add", { paths: [path] });
        setMenuOpen(false);
        onLog("已从开始菜单添加");
        await reload();
      } catch (e) {
        onLog(String(e));
      }
    },
    [onLog, reload],
  );

  const remove = useCallback(
    async (index: number) => {
      try {
        await invoke("dock_remove", { index });
        await reload();
      } catch (e) {
        onLog(String(e));
      }
    },
    [onLog, reload],
  );

  return (
    <div>
      <p style={{ fontSize: 12.5, opacity: 0.85, margin: "0 0 10px" }}>
        自建 Dock:底部条带,固定常用应用,点击启动。透明度由我们自己渲染,不受
        Win11 任务栏限制 —— 想替代任务栏时,把系统任务栏设为「自动隐藏」即可。
      </p>
      <div style={{ display: "flex", gap: 8, flexWrap: "wrap", marginBottom: 12 }}>
        <button style={enabled ? btnPrimary : btn} onClick={() => void toggle()}>
          {enabled ? "● Dock 已显示(点击隐藏)" : "○ Dock 已关闭(点击开启)"}
        </button>
        <button style={btn} onClick={() => void addApps()}>
          + 添加应用(exe/lnk)
        </button>
        <button style={btn} onClick={() => void openStartMenuPicker()}>
          + 从开始菜单选择
        </button>
      </div>
      {menuOpen && (
        <div
          style={{
            border: "1px solid rgba(var(--fg-rgb),0.14)",
            borderRadius: 10,
            marginBottom: 12,
            maxHeight: 260,
            overflowY: "auto",
            background: "rgba(10,14,22,0.9)",
          }}
        >
          {menuApps.length === 0 && (
            <div style={{ padding: 10, fontSize: 12, opacity: 0.6 }}>
              开始菜单未发现应用
            </div>
          )}
          {menuApps.map((a) => (
            <button
              key={a.path}
              onClick={() => void addFromMenu(a.path)}
              style={{
                display: "block",
                width: "100%",
                textAlign: "left",
                border: "none",
                background: "transparent",
                color: "var(--fg)",
                padding: "6px 12px",
                fontSize: 12,
                cursor: "pointer",
              }}
            >
              {a.name}
            </button>
          ))}
        </div>
      )}
      <div style={{ display: "grid", gap: 8 }}>
        {items.length === 0 && (
          <div style={{ fontSize: 12, opacity: 0.6 }}>
            还没有应用 — 点「添加应用」或直接在 Dock 条上按 +
          </div>
        )}
        {items.map((it, i) => (
          <div
            key={it.path}
            style={{
              border: "1px solid rgba(var(--fg-rgb),0.1)",
              borderRadius: 10,
              padding: 8,
              background: "rgba(var(--fg-rgb),0.04)",
              display: "flex",
              alignItems: "center",
              gap: 10,
            }}
          >
            {it.icon ? (
              <img src={convertFileSrc(it.icon)} width={28} height={28} alt="" />
            ) : (
              <span style={{ fontSize: 20 }}>▪</span>
            )}
            <div style={{ flex: 1, minWidth: 0 }}>
              <div style={{ fontSize: 13, fontWeight: 600 }}>{it.name}</div>
              <div
                style={{
                  fontSize: 11,
                  opacity: 0.7,
                  overflow: "hidden",
                  textOverflow: "ellipsis",
                  whiteSpace: "nowrap",
                }}
                title={it.path}
              >
                {it.path}
              </div>
            </div>
            <button
              style={btn}
              onClick={() => {
                void invoke("shell_open", { path: it.path }).catch(() => undefined);
              }}
            >
              启动
            </button>
            <button style={btn} onClick={() => void remove(i)}>
              移除
            </button>
          </div>
        ))}
      </div>

      {/* Dock 外观设置 */}
      <div style={{ marginTop: 14 }}>
        <div style={{ fontSize: 12, opacity: 0.7, marginBottom: 8 }}>Dock 外观</div>

        <label
          style={{
            display: "flex",
            alignItems: "center",
            gap: 8,
            fontSize: 12,
            margin: "6px 0",
            cursor: "pointer",
          }}
        >
          <input
            type="checkbox"
            checked={settings.autohideTaskbar === true}
            onChange={(e) =>
              void saveSettings({ ...settings, autohideTaskbar: e.target.checked })
            }
          />
          自动隐藏 Windows 任务栏(默认关闭)
        </label>

        <label
          style={{
            display: "flex",
            alignItems: "center",
            gap: 8,
            fontSize: 12,
            margin: "6px 0",
            cursor: "pointer",
          }}
        >
          <input
            type="checkbox"
            checked={settings.autoHide !== false}
            onChange={(e) => void saveAutoHide(e.target.checked)}
          />
          被窗口占用时自动收起(鼠标移到屏幕底边唤回)
        </label>

        <label style={{ display: "block", fontSize: 12, margin: "6px 0" }}>
          对齐方式:
          <select
            value={settings.align}
            onChange={(e) => void saveSettings({ ...settings, align: e.target.value })}
          >
            <option value="center">居中</option>
            <option value="left">左侧</option>
            <option value="right">右侧</option>
          </select>
        </label>

        {displays.length > 1 && (
          <label style={{ display: "block", fontSize: 12, margin: "6px 0" }}>
            所在屏幕:
            <select
              value={settings.monitor ?? -1}
              onChange={(e) =>
                void saveSettings({ ...settings, monitor: Number(e.target.value) })
              }
            >
              <option value={-1}>跟随拖放(当前屏幕)</option>
              {displays.map((d) => (
                <option key={d.index} value={d.index}>
                  {d.index + 1}. {d.width}×{d.height}
                  {d.primary ? " 主屏" : ""} {Math.round(d.scale * 100)}%
                </option>
              ))}
            </select>
          </label>
        )}

        {[
          { key: "iconSize" as const, label: "图标大小", min: 32, max: 72, step: 2, unit: "" },
          { key: "iconSpacing" as const, label: "图标间距", min: 2, max: 32, step: 1, unit: "" },
          { key: "cornerRadius" as const, label: "圆角", min: 0, max: 44, step: 1, unit: "" },
          { key: "yOffset" as const, label: "垂直位置偏移", min: -40, max: 40, step: 2, unit: "" },
          // 收起/唤出的耐心: 拿到鼠标去点任务栏时, 别一碰就弹起来.
          { key: "hideDelayMs" as const, label: "收起延迟", min: 200, max: 5000, step: 100, unit: "ms" },
          { key: "revealDelayMs" as const, label: "唤出延迟", min: 0, max: 2000, step: 50, unit: "ms" },
        ].map((s) => (
          <label
            key={s.key}
            style={{ display: "flex", alignItems: "center", gap: 10, fontSize: 12, margin: "6px 0" }}
          >
            <span style={{ width: 90, opacity: 0.8 }}>{s.label}</span>
            <input
              type="range"
              min={s.min}
              max={s.max}
              step={s.step}
              value={settings[s.key] ?? s.min}
              onChange={(e) =>
                void saveSettings({ ...settings, [s.key]: Number(e.target.value) })
              }
              style={{ flex: 1 }}
            />
            <span style={{ width: 46, textAlign: "right", opacity: 0.8 }}>
              {settings[s.key] ?? s.min}
              {s.unit}
            </span>
          </label>
        ))}

        {/* 时钟 / 电量 / 天气 / 媒体(Dock 右端系统区域) */}
        <div style={{ fontSize: 12, opacity: 0.7, margin: "14px 0 2px" }}>
          时钟 · 电量 · 天气 · 媒体
        </div>
        {(
          [
            ["showClock", "在 Dock 右端显示时钟", false],
            ["clockSeconds", "显示秒", true],
            ["clockDate", "显示日期", true],
            ["showWeather", "显示天气(每 10 分钟取一次)", true],
            ["showMedia", "显示媒体控制(⏮ ⏯ ⏭ + 正在播放)", false],
          ] as const
        ).map(([key, label, needsClock]) => (
          <label
            key={key}
            style={{
              display: "flex",
              alignItems: "center",
              gap: 8,
              fontSize: 12,
              margin: "6px 0",
              cursor: needsClock && settings.showClock !== true ? "default" : "pointer",
              opacity: needsClock && settings.showClock !== true ? 0.5 : 1,
            }}
          >
            <input
              type="checkbox"
              checked={settings[key] === true}
              disabled={needsClock && settings.showClock !== true}
              onChange={(e) => void saveClock(key, e.target.checked)}
            />
            {label}
          </label>
        ))}
        {settings.showWeather === true && (
          <div style={{ fontSize: 11, opacity: 0.55, margin: "2px 0 0 20px" }}>
            城市在「天气」页设置;取不到数据时该列会自动留空。
          </div>
        )}
        {settings.showMedia === true && (
          <div style={{ fontSize: 11, opacity: 0.55, margin: "2px 0 0 20px" }}>
            曲名来自播放器窗口标题,暂停时仍会显示上一首;网页播放器和商店应用可能不响应这三个按键。
          </div>
        )}
      </div>

      {/* 屏蔽管理 */}
      <div style={{ marginTop: 14 }}>
        <div style={{ fontSize: 12, opacity: 0.7, marginBottom: 8 }}>
          屏蔽的应用(右键 Dock 运行图标可屏蔽)
        </div>
        {blocked.length === 0 ? (
          <div style={{ fontSize: 12, opacity: 0.5 }}>暂无屏蔽项</div>
        ) : (
          blocked.map((entry) => {
            // `exe|class` is a single window of a multi-window program (a
            // player's desktop-lyric layer, for instance) — only that window
            // stays hidden, the program itself keeps its icon.
            const [exe, cls] = entry.split("|");
            const name = exe.split(/[\\/]/).pop() || exe;
            const isWindow = cls !== undefined;
            return (
              <div
                key={entry}
                style={{
                  alignItems: "center",
                  display: "flex",
                  gap: 10,
                  fontSize: 12,
                  padding: "5px 0",
                }}
              >
                <span
                  style={{
                    flex: 1,
                    minWidth: 0,
                    opacity: 0.85,
                    overflow: "hidden",
                    textOverflow: "ellipsis",
                    whiteSpace: "nowrap",
                  }}
                  title={entry}
                >
                  {name}
                  {isWindow ? ` · 仅隐藏窗口 ${cls}` : " · 整个应用"}
                </span>
                <button style={btn} onClick={() => void unblock(entry)}>
                  解除屏蔽
                </button>
              </div>
            );
          })
        )}
      </div>
    </div>
  );
}
