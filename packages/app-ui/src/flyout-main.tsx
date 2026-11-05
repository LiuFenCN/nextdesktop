import { createRoot } from "react-dom/client";
import { useCallback, useEffect, useRef, useState } from "react";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { toneOfLuma } from "@nexdesk/shared";
import "./glass.css";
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

type Panel = {
  kind: "wifi" | "wired" | "offline";
  wired: boolean;
  wifi: {
    radioPresent: boolean;
    /** `WLAN_INTERFACE_STATE`; 0 = the radio is off / not ready. */
    state: number;
    adapter: string;
    networks: WifiNetwork[];
    connectedSsid: string | null;
    /** Win32 error from the list query; 5 means NexDesk is not elevated. */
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
  const radioOff = !!data && data.wifi.radioPresent && data.wifi.state === 0;
  const noRadio = !!data && !data.wifi.radioPresent;
  const rest = (data?.wifi.networks || []).filter((n) => !n.connected);
  // An empty list is not always "nothing in range": a non-elevated NexDesk gets
  // ERROR_ACCESS_DENIED out of wlanapi, and waiting for a scan that can never
  // answer is how this panel would end up reading as broken.
  const code = data?.wifi.error ?? 0;
  const emptyNote =
    noRadio || radioOff
      ? ""
      : code === 5
        ? "NexDesk 需要以管理员身份运行才能读取无线列表"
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

      {data?.kind === "wired" ? (
        <div className="fly__state">
          <Bars value={100} />
          <span className="name">有线网络</span>
          <span className="pct">已连接</span>
        </div>
      ) : on ? (
        <div className="fly__state">
          <Bars value={on.signal} />
          <span className="name">{on.ssid}</span>
          <button
            className="fly__act"
            style={{ opacity: 1 }}
            disabled={busy}
            onClick={() => void run("断开", () => invoke("net_wifi_disconnect"))}
          >
            断开
          </button>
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
            {!n.connectable ? <span className="tag">不可连接</span> : null}
            {n.secured && !n.saved ? <span className="tag">🔒</span> : null}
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

      <div className="fly__foot">
        <span className="fly__err">{err}</span>
      </div>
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

function TrayPanel({ onRows }: { onRows: (n: number) => void }) {
  // `null` = still reading. The list comes from a helper that has to open the
  // shell's own overflow for a moment to see any of it, so the first read after
  // a boot is never instant.
  const [icons, setIcons] = useState<TrayIcon[] | null>(null);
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
              if (alive) setIcons(fixed);
            })();
            return;
          }
        } catch {
          /* helper not answering yet */
        }
        await new Promise((r) => setTimeout(r, 300));
      }
      if (alive) setIcons([]);
    })();
    return () => {
      alive = false;
    };
  }, []);

  const iconCount = icons?.length ?? 0;
  // Same contract as the mixer: the shell sizes the window from the number of
  // tiles, so four icons no longer float in a 460px plate.
  useEffect(() => onRows(iconCount), [iconCount, onRows]);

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
      <div className="fly__head">
        <span>隐藏的托盘图标</span>
        <span className="spacer" />
        <button
          className="fly__x"
          title="关闭"
          onClick={() => void invoke("flyout_hide")}
        >
          ✕
        </button>
      </div>
      {icons === null ? (
        <div className="tray__note">正在读取…</div>
      ) : icons.length === 0 ? (
        <div className="tray__note">任务栏上没有隐藏的图标</div>
      ) : (
        <div className="tray__grid">
          {icons.map((it, i) => (
            <button
              key={i}
              className="tray__cell"
              title={it.name}
              onClick={() => void fire(it)}
            >
              <img src={it.file || `data:image/png;base64,${it.png}`} alt="" draggable={false} />
              <span>{it.name}</span>
            </button>
          ))}
        </div>
      )}
      <div className="fly__foot">
        <span className="fly__err">{err}</span>
        <span className="spacer" />
        <button
          className="tray__link"
          onClick={() => {
            // The context menus belong to the shell's own buttons; only it can
            // draw them.
            void invoke("tray_system_overflow");
            void invoke("flyout_hide");
          }}
        >
          系统托盘菜单
        </button>
      </div>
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

function MixerPanel({ onRows }: { onRows: (n: number) => void }) {
  const [snap, setSnap] = useState<MixerSnap | null>(null);
  const [err, setErr] = useState("");
  // A slider never waits for the round trip: the row is rewritten locally the
  // instant the handle moves, and the re-read that follows confirms it.
  const dragging = useRef(false);
  const pending = useRef<Record<string, number>>({});

  const pull = useCallback(async () => {
    try {
      setSnap(await invoke<MixerSnap>("audio_panel"));
    } catch (e) {
      setErr(String(e).slice(0, 90));
    }
  }, []);

  // The shell sizes the window from this, so it only needs to hear when the
  // number of rows changes - the 1.5 s poll would otherwise re-cut the window's
  // rounded region for a height that has not moved.
  const rowCount = snap?.sessions.length ?? 0;
  useEffect(() => onRows(rowCount), [rowCount, onRows]);

  const busy = () => dragging.current || Object.keys(pending.current).length > 0;

  // The panel is mounted by a `flyout://open`, so it starts out showing; the
  // close event is what stops the poll. The window lives on after a hide, and a
  // mixer that keeps walking COM objects in the background costs the desktop a
  // spin for a list nobody is looking at.
  const shown = useRef(true);

  useEffect(() => {
    void pull();
    const unOpen = listen<string>("flyout://open", (e) => {
      if (e.payload === "mixer") {
        shown.current = true;
        void pull();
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
  }, [pull]);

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

      <div className="mix__master">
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
  const [menu, setMenu] = useState<{ who: string; items: MenuItem[] }>({ who: "dock", items: [] });
  const shell = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    const el = shell.current;
    if (!el) return;
    // The network panel keeps the full plate — its list scrolls, so the height is
    // doing useful work. The short panels size themselves to their content.
    const isMenu = kind === "menu";
    const fit = isMenu || kind === "mixer" || kind === "tray";
    const measured = Math.ceil(el.getBoundingClientRect().height);
    const h = fit
      ? Math.min(FLYOUT_H, isMenu ? measured : Math.max(150, measured))
      : FLYOUT_H;
    void invoke("flyout_fit", { height: h }).catch(() => undefined);
  }, [kind, rows, menu]);

  useEffect(() => {
    document.documentElement.style.margin = "0";
    document.body.style.margin = "0";
    document.body.style.overflow = "hidden";

    const pull = () =>
      void invoke<number | null>("theme_luma")
        .then((l) => {
          document.documentElement.dataset.tone = toneOfLuma(l);
        })
        .catch(() => undefined);
    pull();

    const unOpen = listen<string>("flyout://open", (e) => {
      setKind(e.payload || "net");
      pull();
    });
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
      void unMenu.then((f) => f());
      void unWp.then((f) => f());
    };
  }, []);

  const fit = kind === "mixer" || kind === "tray" || kind === "menu";
  return (
    <div className="nx-glass fly__glass">
      <div className={"fly" + (fit ? " fly--fit" : "")} ref={shell}>
        {kind === "net" ? (
          <NetPanel />
        ) : kind === "tray" ? (
          <TrayPanel onRows={setRows} />
        ) : kind === "mixer" ? (
          <MixerPanel onRows={setRows} />
        ) : kind === "menu" ? (
          <MenuPanel items={menu.items} who={menu.who} />
        ) : null}
      </div>
    </div>
  );
}

window.onerror = (m, src, line) => {
  void invoke("page_log", { msg: `[flyout-page] onerror ${m} @${src}:${line}` }).catch(() => {});
};

createRoot(document.getElementById("root")!).render(<Flyout />);
