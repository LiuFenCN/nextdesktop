import { createRoot } from "react-dom/client";
import { useCallback, useEffect, useRef, useState } from "react";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { toneOfLuma } from "@nextdesktop/shared";
import "./glass.css";
import { bootTheme } from "./theme-boot";
import "./flyout.css";

type WifiNetwork = {
  ssid: string;
  /** 0..=100, straight from `wlanSignalQuality`. */
  signal: number;
  connected: boolean;
  saved: boolean;
  secured: boolean;
  profile: string;
  connectable: boolean;
};

type NetConnection = {
  kind: "wired" | "wifi";
  name: string;
  ipv4: string;
  ipv6: string;
};

type Panel = {
  kind: "wifi" | "wired" | "offline";
  wired: boolean;
  /** Every up adapter with its IP — wired and Wi-Fi can both be present. */
  connections: NetConnection[];
  wifi: {
    radioPresent: boolean;
    /** `WLAN_INTERFACE_STATE`; 0 = the radio is off / not ready. */
    state: number;
    adapter: string;
    networks: WifiNetwork[];
    connectedSsid: string | null;
    /** Win32 error from the list query; 5 means NextDesktop is not elevated. */
    error: number;
  };
};

function Bars({ value }: { value: number }) {
  // 4 bars from a percentage: <25 is one bar, 100 is four.
  const lit = Math.max(1, Math.ceil(value / 25));
  return (
    <span className="fly__bars" aria-hidden="true">
      {[0, 1, 2, 3].map((i) => (
        <i key={i} className={i < lit ? "on" : ""} style={{ height: 4 + i * 3 }} />
      ))}
    </span>
  );
}

/** An ethernet jack, for a wired link — the bars glyph reads as Wi-Fi. */
function WiredGlyph() {
  return (
    <svg
      className="fly__wired"
      viewBox="0 0 16 16"
      aria-hidden="true"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.3"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <rect x="2.5" y="5.5" width="11" height="7" rx="1" />
      <path d="M5.5 5.5V3.5h5v2" />
      <path d="M5 12.5v1.5M8 12.5v1.5M11 12.5v1.5" />
    </svg>
  );
}

function NetPanel() {
  const [data, setData] = useState<Panel | null>(null);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");
  // The SSID waiting for a key. A network we have never joined has no profile,
  // so joining it needs the passphrase — and nothing else about the panel.
  const [ask, setAsk] = useState<string | null>(null);
  const [pass, setPass] = useState("");
  const timers = useRef<number[]>([]);

  const refresh = useCallback(async () => {
    try {
      setData(await invoke<Panel>("net_panel_status"));
    } catch (e) {
      setErr(String(e).slice(0, 90));
    }
  }, []);

  // Association is not instant: an AP takes a second or two to answer and the
  // interface state follows after that. Re-poll twice rather than leaving the
  // panel showing the pre-click truth.
  const settle = useCallback(() => {
    for (const t of timers.current) window.clearTimeout(t);
    timers.current = [600, 2000].map((ms) => window.setTimeout(() => void refresh(), ms));
  }, [refresh]);

  useEffect(() => {
    void refresh();
    // Every open re-reads and re-polls: the scan Rust kicks when it reads the
    // list lands a second later, so the first paint can legitimately be short.
    const unOpen = listen("flyout://open", () => {
      void refresh();
      settle();
    });
    return () => {
      for (const t of timers.current) window.clearTimeout(t);
      void unOpen.then((f) => f());
    };
  }, [refresh, settle]);

  const run = useCallback(
    async (label: string, fn: () => Promise<unknown>) => {
      setBusy(true);
      setErr("");
      try {
        await fn();
        settle();
      } catch (e) {
        setErr(`${label}:${String(e).slice(0, 80)}`);
        void refresh();
      } finally {
        setBusy(false);
      }
    },
    [refresh, settle],
  );

  const pick = (n: WifiNetwork) => {
    if (busy) return;
    if (n.connected) {
      void run("断开", () => invoke("net_wifi_disconnect"));
      return;
    }
    if (n.saved && n.profile) {
      void run("连接", () => invoke("net_wifi_connect", { profile: n.profile }));
      return;
    }
    setAsk(n.ssid);
    setPass("");
  };

  const on = data?.wifi.networks.find((n) => n.connected) || null;
  const conns = data?.connections ?? [];
  const radioOff = !!data && data.wifi.radioPresent && data.wifi.state === 0;
  const noRadio = !!data && !data.wifi.radioPresent;
  const rest = (data?.wifi.networks || []).filter((n) => !n.connected);
  // An empty list is not always "nothing in range": a non-elevated NextDesktop gets
  // ERROR_ACCESS_DENIED out of wlanapi, and waiting for a scan that can never
  // answer is how this panel would end up reading as broken.
  const code = data?.wifi.error ?? 0;
  const emptyNote =
    noRadio || radioOff
      ? ""
      : code === 5
        ? "NextDesktop 需要以管理员身份运行才能读取无线列表"
        : code !== 0
          ? `无线列表读取失败 (0x${code.toString(16)})`
          : "搜索中… 没有发现其他网络";

  return (
    <>
      <div className="fly__head">
        <span>网络</span>
        <span className="spacer" />
        <button className="fly__x" title="关闭" onClick={() => void invoke("flyout_hide")}>
          ✕
        </button>
      </div>

      {conns.length > 0 ? (
        <div className="fly__conns">
          {conns.map((c, i) => {
            const isWifi = c.kind === "wifi";
            const name = (isWifi ? data?.wifi.connectedSsid || c.name : c.name) || (isWifi ? "无线网络" : "有线网络");
            return (
              <div className="fly__conn" key={`${c.kind}:${c.name}:${i}`}>
                {isWifi ? <Bars value={on?.signal ?? 100} /> : <WiredGlyph />}
                <span className="fly__conn-text">
                  <span className="fly__conn-name" title={name}>{name}</span>
                  <span className="fly__conn-ip">{c.ipv4 || c.ipv6 || "已连接"}</span>
                  {c.ipv4 && c.ipv6 ? <span className="fly__conn-ip6">{c.ipv6}</span> : null}
                </span>
                {isWifi ? (
                  <button
                    className="fly__act"
                    style={{ opacity: 1 }}
                    disabled={busy}
                    onClick={() => void run("断开", () => invoke("net_wifi_disconnect"))}
                  >
                    断开
                  </button>
                ) : null}
              </div>
            );
          })}
        </div>
      ) : (
        <div className="fly__state">
          <span className="name">
            {noRadio ? "这台机器没有无线网卡" : radioOff ? "无线已关闭（飞行模式或网卡开关）" : "未连接"}
          </span>
          <span className="pct">选一个网络，或插上网线</span>
        </div>
      )}

      <div className="fly__label">
        {data ? `无线${data.wifi.adapter ? ` · ${data.wifi.adapter}` : ""}` : "无线"}
      </div>

      <div className="fly__list">
        {rest.map((n) => (
          <button
            key={n.ssid}
            className="fly__row"
            disabled={busy || radioOff || noRadio}
            onClick={() => pick(n)}
            title={n.saved ? "用已保存的配置连接" : n.secured ? "需要输入密码" : "开放网络"}
          >
            <Bars value={n.signal} />
            <span className="ssid">{n.ssid}</span>
            {!n.connectable ? <span className="fly__row-meta">不可连接</span> : null}
            {n.secured && !n.saved ? (
              <svg className="fly__row-meta" width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" aria-label="需要密码" role="img">
                <rect x="3.5" y="7" width="9" height="7" rx="1.75" />
                <path d="M5.5 7V5a2.5 2.5 0 0 1 5 0v2" />
              </svg>
            ) : null}
            {n.saved && !n.connected ? (
              <span
                className="fly__act"
                role="button"
                title="删除已保存的配置"
                onClick={(e) => {
                  e.stopPropagation();
                  if (!busy) void run("忘记", () => invoke("net_wifi_forget", { profile: n.profile }));
                }}
              >
                忘记
              </span>
            ) : null}
          </button>
        ))}
        {ask ? (
          <div className="fly__key">
            <input
              className="input"
              type="password"
              autoFocus
              placeholder={`${ask} 的密码`}
              value={pass}
              onChange={(e) => setPass(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && pass) {
                  const ssid = ask;
                  setAsk(null);
                  void run("连接", () => invoke("net_wifi_join", { ssid, passphrase: pass }));
                } else if (e.key === "Escape") {
                  setAsk(null);
                }
              }}
            />
            <button
              className="primary"
              disabled={!pass || busy}
              onClick={() => {
                const ssid = ask;
                setAsk(null);
                void run("连接", () => invoke("net_wifi_join", { ssid, passphrase: pass }));
              }}
            >
              连接
            </button>
          </div>
        ) : null}
        {rest.length === 0 && !ask ? <div className="fly__label">{emptyNote}</div> : null}
      </div>

      {err && <div className="fly__foot" role="alert"><span className="fly__err">{err}</span></div>}
    </>
  );
}

type TrayIcon = {
  name: string;
  /** The icon as the shell just painted it, PNG base64. */
  png: string;
  exe: string;
  /** The program's own file icon, once Rust has extracted it. */
  file?: string;
};

// Survives the per-open remount so the plate paints at its real height on the
// first frame instead of opening short and jumping when the read lands.
let trayCache: TrayIcon[] | null = null;

function TrayPanel({
  onRows,
  onReady,
}: {
  onRows: (n: number) => void;
  onReady?: (ok: boolean) => void;
}) {
  // `null` = still reading. The list comes from a helper that has to open the
  // shell's own overflow for a moment to see any of it, so the first read after
  // a boot is never instant.
  const [icons, setIcons] = useState<TrayIcon[] | null>(trayCache);
  const [err, setErr] = useState("");

  useEffect(() => {
    let alive = true;
    (async () => {
      for (let i = 0; i < 20 && alive; i++) {
        try {
          const raw = await invoke<string>("tray_panel");
          if (raw) {
            const list = JSON.parse(raw) as TrayIcon[];
            if (!alive) return;
            trayCache = list;
            setIcons(list);
            // The shell paints the overflow at 16 device px, which is soft at
            // our tile size: swap in each program's own file icon when it lands.
            void (async () => {
              const fixed = await Promise.all(
                list.map(async (it) => {
                  if (!it.exe) return it;
                  const p = await invoke<string>("tray_icon", { exe: it.exe }).catch(() => "");
                  return p ? { ...it, file: convertFileSrc(p) } : it;
                }),
              );
              if (alive) {
                trayCache = fixed;
                setIcons(fixed);
              }
            })();
            return;
          }
        } catch {
          /* helper not answering yet */
        }
        await new Promise((r) => setTimeout(r, 300));
      }
      if (alive) {
        trayCache = [];
        setIcons([]);
      }
    })();
    return () => {
      alive = false;
    };
  }, []);

  const iconCount = icons?.length ?? 0;
  // Same contract as the mixer: the shell sizes the window from the number of
  // tiles, so four icons no longer float in a 460px plate.
  useEffect(() => onRows(iconCount), [iconCount, onRows]);
  // `null` is the loading state. Sizing the window from the placeholder and then
  // again from the rows is what made the plate collapse and grow back on open;
  // the shell waits for this before it fits at all.
  const ready = icons !== null;
  useEffect(() => onReady?.(ready), [ready, onReady]);

  const fire = async (it: TrayIcon) => {
    setErr("");
    const ok = await invoke<boolean>("tray_activate", { exe: it.exe, name: it.name });
    if (!ok) {
      setErr(`${it.name}：找不到这个程序`);
      return;
    }
    void invoke("flyout_hide");
  };

  return (
    <>
      {icons === null ? (
        <div className="tray__note">正在读取…</div>
      ) : icons.length === 0 ? (
        <div className="tray__note">任务栏上没有隐藏的图标</div>
      ) : (
        <div
          className="tray__grid"
          onContextMenu={(e) => {
            // The per-icon context menus belong to the shell's own buttons; only
            // it can draw them. Right-click keeps that door open now that the
            // plate is a bare icon grid with no footer link.
            e.preventDefault();
            void invoke("tray_system_overflow");
            void invoke("flyout_hide");
          }}
        >
          {icons.map((it, i) => (
            <button
              key={i}
              className="tray__cell"
              title={it.name}
              onClick={() => void fire(it)}
            >
              {it.png || it.file ? (
                // The island grab is the icon the taskbar actually paints for
                // this button — the source of truth. The exe file icon is only a
                // fallback: two builds of one program (Qoder / Qoder CN) share a
                // generic exe picture, so letting it win made their tiles identical.
                <img
                  src={it.png ? `data:image/png;base64,${it.png}` : it.file}
                  alt=""
                  draggable={false}
                />
              ) : (
                // A read taken while the shell's flyout was parked off-screen has
                // no pixels to show; the program's own file icon may still land.
                <i className="tray__noico" />
              )}
            </button>
          ))}
        </div>
      )}
      {err ? <div className="tray__note">{err}</div> : null}
    </>
  );
}

type AudioRow = {
  /** The WASAPI session instance id — stable across re-enumeration, unlike the row. */
  id: string;
  name: string;
  /** Cached PNG path, empty when the process was unreadable. */
  icon: string;
  vol: number;
  muted: boolean;
  active: boolean;
  system: boolean;
};

type MixerSnap = { master: number; muted: boolean; sessions: AudioRow[] };

type AudioDevice = {
  /** Endpoint id, handed back verbatim to `audio_set_default_device`. */
  id: string;
  name: string;
  default: boolean;
};

type ImeEntry = {
  /** HKL as hex, handed back verbatim to `ime_select`. */
  id: string;
  name: string;
  lang: string;
  current: boolean;
};

type ImeStatus = { entries: ImeEntry[] };

/** The filled part of a track is a gradient stop, and a pseudo-element cannot
    read the input's value — so the percentage travels as a custom property. */
const fillVar = (v: number) => ({ "--p": `${Math.max(0, Math.min(100, v))}%` }) as React.CSSProperties;

/** The speaker glyph, with as many arcs as the level has quarters of volume. */
function Speaker({ pct, muted }: { pct: number; muted: boolean }) {
  const arcs = muted || pct <= 0 ? 0 : pct > 62 ? 2 : pct > 20 ? 1 : 0;
  return (
    <svg className="mix__spk" viewBox="0 0 20 16" aria-hidden="true">
      <path d="M2.2 5.9h3l4-3.3v10.8l-4-3.3h-3z" fill="currentColor" />
      {muted ? (
        <path
          d="M11.6 5.7l4.4 4.6M16 5.7l-4.4 4.6"
          stroke="currentColor"
          strokeWidth="1.5"
          strokeLinecap="round"
          fill="none"
        />
      ) : (
        <>
          <path
            d="M11.4 5.4a4.2 4.2 0 010 5.2"
            stroke="currentColor"
            strokeWidth="1.4"
            strokeLinecap="round"
            fill="none"
            opacity={arcs >= 1 ? 0.95 : 0.25}
          />
          <path
            d="M13.8 3.4a7.4 7.4 0 010 9.2"
            stroke="currentColor"
            strokeWidth="1.4"
            strokeLinecap="round"
            fill="none"
            opacity={arcs >= 2 ? 0.95 : 0.25}
          />
        </>
      )}
    </svg>
  );
}

// Survives the per-open remount: the first frame paints the last known rows so
// the plate does not open short and jump when the COM read lands.
let mixerCache: MixerSnap | null = null;

function ImePanel({ onReady }: { onReady?: (ok: boolean) => void }) {
  const [data, setData] = useState<ImeStatus | null>(null);
  const [err, setErr] = useState("");
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(async () => {
    try {
      setData(await invoke<ImeStatus>("ime_panel_status"));
    } catch (e) {
      setErr(String(e).slice(0, 90));
    }
  }, []);

  useEffect(() => {
    void refresh();
    const unOpen = listen<string>("flyout://open", (e) => {
      if (e.payload === "ime") void refresh();
    });
    return () => {
      void unOpen.then((f) => f());
    };
  }, [refresh]);

  const pick = (id: string) => {
    if (busy) return;
    setBusy(true);
    setErr("");
    // Rust hands focus back to the app the user was in; closing the panel lands
    // them there with the new input method already active.
    void invoke("ime_select", { id })
      .then(() => void invoke("flyout_hide"))
      .catch((e) => {
        setErr(`切换:${String(e).slice(0, 80)}`);
        setBusy(false);
        void refresh();
      });
  };

  const entries = data?.entries ?? [];
  // The list is the height: wait for the first read before the shell fits.
  const ready = data !== null || err !== "";
  useEffect(() => onReady?.(ready), [ready, onReady]);
  return (
    <>
      <div className="fly__head">
        <span>输入法</span>
        <span className="spacer" />
        <button className="fly__x" title="关闭" onClick={() => void invoke("flyout_hide")}>
          ✕
        </button>
      </div>

      <div className="fly__list" role="group" aria-label="选择输入法">
        {entries.map((e) => (
          <button
            key={e.id}
            className={"fly__row ime__row" + (e.current ? " ime__row--on" : "")}
            disabled={busy}
            aria-pressed={e.current}
            onClick={() => pick(e.id)}
            title={e.current ? "当前输入法" : "切换到此输入法"}
          >
            <span className="ime__tick">{e.current ? "✓" : ""}</span>
            <span className="ime__name">{e.name}</span>
            {e.lang && e.lang !== e.name ? <span className="ime__lang">{e.lang}</span> : null}
          </button>
        ))}
        {data && entries.length === 0 ? <div className="fly__label">没有检测到输入法</div> : null}
      </div>

      {err && <div className="fly__foot" role="alert"><span className="fly__err">{err}</span></div>}
    </>
  );
}

function MixerPanel({
  onRows,
  onReady,
}: {
  onRows: (n: number) => void;
  onReady?: (ok: boolean) => void;
}) {
  const [snap, setSnap] = useState<MixerSnap | null>(mixerCache);
  const [err, setErr] = useState("");
  // The output-device picker: a short list folded behind one button so the
  // panel stays compact until the user actually wants to change device.
  const [devices, setDevices] = useState<AudioDevice[]>([]);
  const [devOpen, setDevOpen] = useState(false);
  // A slider never waits for the round trip: the row is rewritten locally the
  // instant the handle moves, and the re-read that follows confirms it.
  const dragging = useRef(false);
  const pending = useRef<Record<string, number>>({});

  const pull = useCallback(async () => {
    try {
      const s = await invoke<MixerSnap>("audio_panel");
      mixerCache = s;
      setSnap(s);
    } catch (e) {
      setErr(String(e).slice(0, 90));
    }
  }, []);

  const pullDevices = useCallback(() => {
    void invoke<AudioDevice[]>("audio_devices")
      .then(setDevices)
      .catch(() => undefined);
  }, []);

  const pickDevice = (id: string) => {
    setDevOpen(false);
    // Optimistic: mark the choice now, then re-read both the device list and the
    // master level (which belongs to the new default once the switch lands).
    setDevices((d) => d.map((x) => ({ ...x, default: x.id === id })));
    void invoke("audio_set_default_device", { id })
      .then(() => {
        pullDevices();
        void pull();
      })
      .catch(() => pullDevices());
  };

  // The shell sizes the window from this, so it only needs to hear when the
  // number of rows changes - the 1.5 s poll would otherwise re-cut the window's
  // rounded region for a height that has not moved.
  const rowCount = snap?.sessions.length ?? 0;
  useEffect(() => onRows(rowCount), [rowCount, onRows]);
  // Zero rows means "no app is making noise" *and* "still reading" — the shell
  // cannot tell them apart, so it must not size the window until the first
  // snapshot lands (or the read fails).
  const ready = snap !== null || err !== "";
  useEffect(() => onReady?.(ready), [ready, onReady]);

  const busy = () => dragging.current || Object.keys(pending.current).length > 0;

  // The panel is mounted by a `flyout://open`, so it starts out showing; the
  // close event is what stops the poll. The window lives on after a hide, and a
  // mixer that keeps walking COM objects in the background costs the desktop a
  // spin for a list nobody is looking at.
  const shown = useRef(true);

  useEffect(() => {
    void pull();
    pullDevices();
    const unOpen = listen<string>("flyout://open", (e) => {
      if (e.payload === "mixer") {
        shown.current = true;
        setDevOpen(false);
        void pull();
        pullDevices();
      }
    });
    const unClose = listen("flyout://close", () => {
      shown.current = false;
    });
    // Streams appear the moment an app makes noise. Poll only while nobody is
    // holding a slider, or the refresh would yank the handle out from under them.
    const tick = window.setInterval(() => {
      if (shown.current && !busy()) void pull();
    }, 1500);
    return () => {
      window.clearInterval(tick);
      for (const id of Object.keys(pending.current)) window.clearTimeout(pending.current[id]);
      void unOpen.then((f) => f());
      void unClose.then((f) => f());
    };
  }, [pull, pullDevices]);

  const patch = (id: string, next: Partial<AudioRow>) =>
    setSnap((s) =>
      s
        ? {
            ...s,
            sessions: s.sessions.map((r) => (r.id === id ? { ...r, ...next } : r)),
          }
        : s,
    );

  const setRowVol = (id: string, pct: number) => {
    // Rust drops the session's mute on any level above zero, so the row follows
    // rather than showing a muted glyph over a rising bar.
    patch(id, pct > 0 ? { vol: pct, muted: false } : { vol: pct });
    window.clearTimeout(pending.current[id]);
    pending.current[id] = window.setTimeout(() => {
      void invoke("audio_set_volume", { id, pct }).catch(() => undefined);
      delete pending.current[id];
    }, 70);
  };

  const setRowMute = (id: string, muted: boolean, vol: number) => {
    patch(id, { muted });
    void invoke("audio_set_mute", { id, muted }).catch(() => undefined);
    // Un-muting a row that was dragged to zero still leaves it silent, and the
    // glyph would then lie. Give it a floor, the same way the shell's mixer does.
    if (!muted && vol === 0) setRowVol(id, 10);
  };

  const setMaster = (pct: number) => {
    setSnap((s) => (s ? { ...s, master: pct, muted: pct > 0 ? false : s.muted } : s));
    window.clearTimeout(pending.current.__master);
    pending.current.__master = window.setTimeout(() => {
      void invoke("audio_set_master", { pct }).catch(() => undefined);
      delete pending.current.__master;
    }, 70);
  };

  const toggleMasterMute = () => {
    if (!snap) return;
    const muted = !snap.muted;
    setSnap({ ...snap, muted });
    void invoke("audio_set_master_mute", { muted }).catch(() => undefined);
  };

  const rows = snap?.sessions || [];

  return (
    <>
      <div className="fly__head">
        <span>混音器</span>
        <span className="spacer" />
        <button className="fly__x" title="关闭" onClick={() => void invoke("flyout_hide")}>
          ✕
        </button>
      </div>

      <div className="mix__master mix__well">
        <button
          className={snap?.muted ? "mix__btn mix__btn--off" : "mix__btn"}
          title={snap?.muted ? "取消静音" : "静音"}
          aria-label={snap?.muted ? "取消静音主音量" : "静音主音量"}
          onClick={toggleMasterMute}
        >
          <Speaker pct={snap?.master ?? 0} muted={!!snap?.muted} />
        </button>
        <input
          className="mix__slider"
          type="range"
          aria-label="主音量"
          min={0}
          max={100}
          step={1}
          value={snap?.master ?? 0}
          style={fillVar(snap?.master ?? 0)}
          onPointerDown={() => (dragging.current = true)}
          onPointerUp={() => (dragging.current = false)}
          onChange={(e) => setMaster(Number(e.target.value))}
        />
        <span className="mix__pct">{snap ? snap.master : 0}%</span>
      </div>

      {devices.length > 0 ? (
        <div className="mix__dev">
          <button
            className="mix__devbtn mix__well"
            aria-label="切换输出设备"
            title="切换输出设备"
            onClick={() => setDevOpen((o) => !o)}
          >
            <span className="mix__devname">
              {devices.find((d) => d.default)?.name ?? "输出设备"}
            </span>
            <span className={"mix__devchev" + (devOpen ? " open" : "")}>▾</span>
          </button>
          {devOpen ? (
            <div className="mix__devlist">
              {devices.map((d) => (
                <button
                  key={d.id}
                  className={"mix__devrow" + (d.default ? " on" : "")}
                  onClick={() => pickDevice(d.id)}
                >
                  <span className="mix__devtick">{d.default ? "✓" : ""}</span>
                  <span className="mix__devlabel" title={d.name}>
                    {d.name}
                  </span>
                </button>
              ))}
            </div>
          ) : null}
        </div>
      ) : null}

      <div className="fly__label">应用</div>

      <div className="fly__list mix__list">
        {snap === null ? (
          <div className="tray__note">正在读取…</div>
        ) : rows.length === 0 ? (
          <div className="tray__note">当前没有应用在使用声音</div>
        ) : (
          rows.map((r) => (
            <div key={r.id} className={"mix__row" + (r.active ? "" : " mix__row--idle")}>
              {r.icon ? (
                <img className="mix__ico" src={convertFileSrc(r.icon)} alt="" draggable={false} />
              ) : (
                <span className="mix__ico mix__ico--none" />
              )}
              <span className="mix__name" title={r.name}>
                {r.name}
              </span>
              <input
                className="mix__slider"
                type="range"
                aria-label={r.name}
                min={0}
                max={100}
                step={1}
                value={r.vol}
                style={fillVar(r.vol)}
                onPointerDown={() => (dragging.current = true)}
                onPointerUp={() => (dragging.current = false)}
                onChange={(e) => setRowVol(r.id, Number(e.target.value))}
              />
              <button
                className={r.muted ? "mix__btn mix__btn--off" : "mix__btn"}
                title={r.muted ? "取消静音" : "静音"}
                aria-label={(r.muted ? "取消静音 " : "静音 ") + r.name}
                onClick={() => setRowMute(r.id, !r.muted, r.vol)}
              >
                <Speaker pct={r.vol} muted={r.muted} />
              </button>
              <span className="mix__pct">{r.vol}%</span>
            </div>
          ))
        )}
      </div>

      <div className="fly__foot">
        <span className="fly__err">{err}</span>
        <span className="spacer" />
        <button
          className="tray__link"
          title="输出设备、格式和增强仍在系统面板里"
          onClick={() => {
            void invoke("shell_open", { path: "ms-settings:sound" }).catch(() => undefined);
            void invoke("flyout_hide");
          }}
        >
          声音设置
        </button>
      </div>
    </>
  );
}

/// One row of a context menu Rust built. `id: 0` is the hairline between groups.
type MenuItem = {
  id: number;
  label: string;
  checked: boolean;
  danger: boolean;
};

/**
 * The dock's and the desktop's right-click menu. `TrackPopupMenu` used to draw
 * these, which put a plain system rectangle on a desktop we render ourselves.
 */
function MenuPanel({ items, who }: { items: MenuItem[]; who: string }) {
  const pick = (id: number) => {
    void invoke("flyout_menu_pick", { who, id }).catch(() => undefined);
  };
  return (
    <div className="menu">
      {items.map((it, i) =>
        it.id === 0 ? (
          <div key={"sep" + i} className="menu__sep" />
        ) : (
          <button
            key={it.id}
            className={"menu__row" + (it.danger ? " menu__row--danger" : "")}
            onClick={() => pick(it.id)}
          >
            <span className="menu__tick">{it.checked ? "✓" : ""}</span>
            <span className="menu__label">{it.label}</span>
          </button>
        )
      )}
    </div>
  );
}

/// The blurred desktop snapshot Rust grabs from behind the still-hidden
/// window — the bottom glass layer, same trick as the launchpad's `lp-behind`.
/// x/y are the bitmap's offset from the window's top-left in device px; they
/// change when `flyout_fit` moves the window under the fixed capture.
type Behind = {
  x: number;
  y: number;
  w: number;
  h: number;
  luma: number;
  url: string;
  /// A 1:1 crop of the same spot, no blur. The plate's corners sit outside its
  /// rounded clip, so whatever they show has to be the desktop itself; the
  /// blurred `url` there reads as a soft halo around the arc.
  sharp?: { x: number; y: number; w: number; h: number; url: string };
};

/// The shell's design height, in CSS px — what `flyout_fit` is told when a
/// panel wants the whole window instead of sizing itself.
const FLYOUT_H = 460;

function Flyout() {
  // The window is one surface reused by every dock flyout, so the page has to
  // know which panel Rust just opened it for.
  const [kind, setKind] = useState("net");
  // The mixer is as tall as its rows; a two-stream list in a 460px shell is
  // mostly empty glass. `rows` is the mixer telling the shell how many it drew.
  const [rows, setRows] = useState(0);
  // Tray / mixer / IME read their contents from the shell, so the first layout
  // pass has nothing to measure. Fitting the window to the placeholder and then
  // again to the real list is a double height change the eye reads as the plate
  // jumping; the fit effect below holds until a panel says it has its data.
  const [ready, setReady] = useState(true);
  const [menu, setMenu] = useState<{ who: string; items: MenuItem[] }>({ who: "dock", items: [] });
  const [behind, setBehind] = useState<Behind | null>(null);
  // Bumped on every open: remounting the plate restarts its arrival animation
  // (the window itself is reused) and gives each panel a fresh read.
  const [seq, setSeq] = useState(0);
  // Bumped when a *different* key is pressed while the plate is already up. The
  // plate stays where it is (no arrival replay — that read as a blink) and only
  // the panel body cross-fades.
  const [swapSeq, setSwapSeq] = useState(0);
  // The window outlives its own fade-out: Rust emits `flyout://hide`, waits for
  // the exit to finish and only then hides the HWND.
  const [closing, setClosing] = useState(false);
  // True once Rust has shown the HWND. The plate mounts one IPC round earlier
  // (it needs `kind` to lay the panel out), and its arrival animation is held
  // paused until this flips — a hidden WebView2 composites nothing, so an
  // animation started while hidden is already finished when the window appears.
  const [go, setGo] = useState(false);
  const shell = useRef<HTMLDivElement | null>(null);
  // Context menus keep the dark material whatever is behind them. The plate's
  // tone follows the local wallpaper luma, which is right for the panels that
  // sit over a wallpaper, and wrong for a menu: over a bright photo it opened
  // as a milky grey slab with the dock's dark glass beside it. Menus belong to
  // the chrome, not to the wallpaper.
  const darkMenu = useRef(false);
  const dpr = window.devicePixelRatio || 1;

  useEffect(() => {
    const el = shell.current;
    if (!el) return;
    // The network panel keeps the full plate — its list scrolls, so the height is
    // doing useful work. The short panels size themselves to their content.
    const isMenu = kind === "menu";
    const fit = isMenu || kind === "mixer" || kind === "tray" || kind === "ime";
    // A menu's items arrive with the open event, so it is always measurable. The
    // other fitted panels are still showing their placeholder at this point.
    const waiting = fit && !isMenu && !ready;
    // Shortest a fitted panel may be. This used to be 150 and the tray — whose
    // content is barely a hundred pixels — learned that 150 as its size, so it
    // opened with dead glass under the last row and kept doing it on every open
    // (`flyoutHeights.tray` in the config cached the floor, not the content).
    const MIN_PANEL_H = isMenu ? 0 : 96;
    // Coalesce the fit. The mixer's stream list lands in two or three IPC
    // batches, and each batch used to send its own height immediately: measured
    // 457 → placeholder 150 → partial 425 → 457, i.e. the window collapsed and
    // re-inflated inside 60ms. Reported as "混音器展开像果冻跳一下" while the
    // panels that measure once stayed smooth. One target, 140ms later, settles it.
    let timer = 0;
    let lastSent = -1;
    const flush = () => {
      const measured = Math.ceil(el.getBoundingClientRect().height);
      const h = fit ? Math.min(FLYOUT_H, Math.max(MIN_PANEL_H, measured)) : FLYOUT_H;
      if (Math.abs(h - lastSent) < 2) return;
      lastSent = h;
      // The kind travels with the number: a fit measured for one panel must
      // never resize the window that is now showing another one.
      void invoke("flyout_fit", { height: h, kind }).catch(() => undefined);
    };
    const schedule = () => {
      window.clearTimeout(timer);
      timer = window.setTimeout(flush, 140);
    };
    if (waiting) return;
    schedule();
    if (!fit) return;
    // `seq` is in the deps so this runs on EVERY open — reopening the same kind
    // leaves `kind`/`rows` unchanged, and place_flyout_raw reset the window to the
    // full 460px plate, so without this the panel would stay tall. The observer
    // then follows the real content height as the async tray/mixer read settles.
    let last = -1;
    const ro = new ResizeObserver(() => {
      const measured = Math.ceil(el.getBoundingClientRect().height);
      if (measured === last) return;
      last = measured;
      schedule();
    });
    ro.observe(el);
    return () => {
      window.clearTimeout(timer);
      ro.disconnect();
    };
  }, [kind, rows, menu, seq, ready]);

  useEffect(() => {
    document.documentElement.style.margin = "0";
    document.body.style.margin = "0";
    document.body.style.overflow = "hidden";

    const applyTone = (l: number | null) => {
      document.documentElement.dataset.tone = darkMenu.current ? "dark" : toneOfLuma(l);
    };
    const pull = () =>
      void invoke<number | null>("theme_luma")
        .then(applyTone)
        .catch(() => undefined);
    pull();

    const unOpen = listen<string>("flyout://open", (e) => {
      const next = e.payload || "net";
      darkMenu.current = next === "menu";
      setKind(next);
      // The fresh capture lands a beat later; the old one belongs to the
      // previous rect and would flash in the wrong place.
      setBehind(null);
      setClosing(false);
      // Re-arm: the plate below remounts on `seq` and must sit on its start
      // frame until the window is actually on screen.
      setGo(false);
      setSeq((s) => s + 1);
      // A new panel starts loading: hold the fit until it reports real content.
      setReady(false);
      pull();
      // Belt and braces: if the reveal event is ever lost, the panel appears
      // instead of staying at opacity 0. Costs nothing when the event arrives
      // (it lands within a few ms of the show).
      window.setTimeout(() => setGo(true), 600);
    });
    // Same plate, new panel: keep the backdrop (it is the same desktop) and let
    // the body do the work.
    const unSwap = listen<string>("flyout://swap", (e) => {
      const next = e.payload || "net";
      darkMenu.current = next === "menu";
      setKind(next);
      setClosing(false);
      setSwapSeq((s) => s + 1);
      setReady(false);
      pull();
    });
    // The HWND is on screen: release the arrival animation.
    const unReveal = listen("flyout://reveal", () => {
      setGo(true);
      // One line per open, with the viewport the page actually got. The plate
      // is `inset:0`, so if the WebView child lagged a resize behind, this is
      // where it shows up (a 150 here under a 460 window is the "panel opens
      // half-styled / half-height" report). Rust logs `flyout fit` next to it.
      void invoke("page_log", {
        msg: `[flyout-page] reveal viewport ${window.innerWidth}x${window.innerHeight}`,
      }).catch(() => undefined);
    });
    // Departure: mirror Rust's `FLYOUT_EXIT_MS` so the HWND disappears on the
    // frame the glass has finished fading, not before.
    const unHide = listen("flyout://hide", () => setClosing(true));
    const unBehind = listen<Behind>("flyout://behind", (e) => {
      if (!e.payload) return;
      setBehind(e.payload);
      // Tone from the local backdrop, not the whole wallpaper — the same
      // crossover the launchpad uses. A menu ignores it (see `darkMenu`).
      applyTone(e.payload.luma);
    });
    const unBehindPos = listen<{ x: number; y: number }>("flyout://behind-pos", (e) => {
      setBehind((b) => {
        if (!b) return b;
        // The window moved under a fixed capture: both images shift by the
        // same delta, or the corner crop stops lining up with the plate.
        const dx = e.payload.x - b.x;
        const dy = e.payload.y - b.y;
        return {
          ...b,
          x: e.payload.x,
          y: e.payload.y,
          sharp: b.sharp
            ? { ...b.sharp, x: b.sharp.x + dx, y: b.sharp.y + dy }
            : b.sharp,
        };
      });
    });    const unClose = listen("flyout://close", () => setBehind(null));
    const unMenu = listen<{ who: string; items: MenuItem[] }>("flyout://menu", (e) => {
      setMenu({ who: e.payload?.who ?? "dock", items: e.payload?.items ?? [] });
    });
    // The panel can outlive a rotation tick, and the dock preview keeps the
    // focus off us long enough for that to be normal. Re-read the tone instead
    // of serving the one from whatever wallpaper was up when we opened.
    const unWp = listen("wallpaper://changed", () => pull());
    const esc = (e: KeyboardEvent) => {
      if (e.key === "Escape") void invoke("flyout_hide");
    };
    window.addEventListener("keydown", esc);
    // Dismissal is Rust's job alone: the guard hides us on a button-down
    // outside our rect. Blur cannot be the test - the dock's own preview window
    // takes focus while we are open, and that is not the user clicking away. The
    // same reason the dock never fires a usable `blur`: it is a tool window.

    return () => {
      window.removeEventListener("keydown", esc);
      void unOpen.then((f) => f());
      void unSwap.then((f) => f());
      void unReveal.then((f) => f());
      void unHide.then((f) => f());
      void unBehind.then((f) => f());
      void unBehindPos.then((f) => f());
      void unClose.then((f) => f());
      void unMenu.then((f) => f());
      void unWp.then((f) => f());
    };
  }, []);

  const fit = kind === "mixer" || kind === "tray" || kind === "menu" || kind === "ime";
  // Rust holds the *bottom* edge for a panel and moves its top down (it hangs
  // from the key that opened it), so the body has to sit on the bottom edge or
  // every height change would shift the content instead of growing the plate.
  // A menu is the opposite — pinned under the pointer, growing downward — and
  // keeps the top-anchored `.fly--fit` layout it has always used.
  const bottomAnchor = fit && kind !== "menu";
  return (
    <div className="fly__shell" data-kind={kind} key={seq}>
      {behind?.sharp ? (
        // Second copy of the same snapshot, deliberately OUTSIDE the rounded,
        // overflow-hidden box and unfiltered. The WebView's own surface is
        // black wherever the page leaves a pixel empty, and the four corner
        // notches are exactly that — they used to be hidden by a 1-bit window
        // region, which cut the plate's antialiased arc into a stair-step.
        // It uses the sharp crop, not the plate's blurred one: at 1:1 the
        // corner is the desktop pixel for pixel, so the arc blends into it.
        <img
          className="fly__behind fly__behind--open"
          src={behind.sharp.url}
          alt=""
          draggable={false}
          style={{
            left: behind.sharp.x / dpr,
            top: behind.sharp.y / dpr,
            width: behind.sharp.w / dpr,
            height: behind.sharp.h / dpr,
          }}
        />
      ) : null}
      <div
        className={
          "fly__glass" +
          (go ? " fly__glass--go" : "") +
          (closing ? " fly__glass--closing" : "")
        }
      >
        {behind && kind !== "mixer" ? (
          <img
            className="fly__behind"
            src={behind.url}
            alt=""
            draggable={false}
            style={{
              left: behind.x / dpr,
              top: behind.y / dpr,
              width: behind.w / dpr,
              height: behind.h / dpr,
            }}
          />
        ) : null}
      <div className="fly__tint" />
      <div
        className={
          "fly" +
          (fit ? " fly--fit" : "") +
          (bottomAnchor ? " fly--bottom" : "") +
          (kind === "tray" ? " fly--tray" : "") +
          (swapSeq > 0 ? " fly--swap" : "")
        }
        key={kind + ":" + swapSeq}
        ref={shell}
      >
        {kind === "net" ? (
          <NetPanel />
        ) : kind === "tray" ? (
          <TrayPanel onRows={setRows} onReady={setReady} />
        ) : kind === "mixer" ? (
          <MixerPanel onRows={setRows} onReady={setReady} />
        ) : kind === "ime" ? (
          <ImePanel onReady={setReady} />
        ) : kind === "menu" ? (
          <MenuPanel items={menu.items} who={menu.who} />
        ) : null}
      </div>
      </div>
    </div>
  );
}

window.onerror = (m, src, line) => {
  void invoke("page_log", { msg: `[flyout-page] onerror ${m} @${src}:${line}` }).catch(() => {});
};

createRoot(document.getElementById("root")!).render(<Flyout />);

bootTheme();
