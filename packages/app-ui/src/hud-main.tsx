// 桌面壁纸上的悬浮控件条。
//
// 它是**独立小窗口**（hud.html，见 hud_window.rs）：壁纸窗口整块
// `ignore_cursor_events`，画在那里的按钮永远收不到点击。这个窗口只占底部
// 中间一小块，随内容改尺寸（动作面板展开时向上长），始终贴住工作区底边。
import { createRoot } from "react-dom/client";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import "./program-wallpaper.css";
import "./hud.css";

type Wallpaper = { kind: string; path: string };
type ClipEntry = { file: string; name: string; duration?: number; loop?: boolean; featured?: boolean; state?: string };
type OperatorItem = {
  id: string;
  kind: string;
  path: string;
  name: string;
  thumb: string;
  rarity?: number;
  index: number;
};
type ProgramCtrl = {
  playing: boolean;
  speed: number;
  autoRotate: boolean;
  clip: string;
  cameraRev: number;
  posX: number;
  posY: number;
  rotY: number;
  scale: number;
};
type VideoCtrl = { playing: boolean; muted: boolean; volume: number };

const IDLE_HINT_RE = /girl_idle_loop|relax_loop|ui_relax_loop|state_idle_loop|uiteam_idle/i;

/** Viewer menu states → the Chinese labels used in the studio viewer. */
const STATE_GROUP: Record<string, string> = {
  Overview: "总览",
  Weapon: "武器",
  Equip: "装备",
  Skill: "天赋阵列",
  Document: "档案",
  Upgrade: "升级",
  Formation: "编队",
  Relax: "休憩",
};
const STATE_DETAIL: Record<string, string> = {
  "Overview.OverviewIdle": "总览 · 待机",
  "Overview.FromOveview": "总览 · 入场",
  "Overview.FromWeapon": "回到总览",
  "Overview.FromEquip": "回到总览",
  "Overview.FromSkill": "回到总览",
  "Overview.FromUpgrade": "回到总览",
  "Weapon.WeaponIdle": "武器 · 待机",
  "Equip.EquipIdle": "装备 · 待机",
  "Skill.SkillIdle": "天赋阵列 · 待机",
  "Upgrade.UpgradeIdel": "升级 · 待机",
  "Upgrade.UpgradeIdle": "升级 · 待机",
  "Relax.RelaxIdle": "休憩 · 待机",
  "Relax.React": "休憩 · 互动",
  "Relax.SP1": "休憩 · 特殊动作 1",
  "Relax.SP2": "休憩 · 特殊动作 2",
  "Formation.Slot2": "编队 · 位置 2",
  "Formation.Slot3": "编队 · 位置 3",
  "Formation.Slot4": "编队 · 位置 4",
  "Formation.Slot5": "编队 · 位置 5",
};

function clipLabel(c: ClipEntry): string {
  if (c.state) {
    if (STATE_DETAIL[c.state]) return STATE_DETAIL[c.state];
    const [group, sub] = c.state.split(".");
    const g = STATE_GROUP[group] ?? group ?? "";
    if (/^Weapon\.From/.test(c.state)) return `${g} · 入场`;
    if (/^Equip\.From/.test(c.state)) return `${g} · 入场`;
    if (/^Skill\.From/.test(c.state)) return `${g} · 入场`;
    if (/^Upgrade\.From/.test(c.state)) return `${g} · 入场`;
    if (/^Relax\.From/.test(c.state)) return `${g} · 入场`;
    return sub ? `${g} · ${sub}` : g;
  }
  return c.name;
}

function entryGroup(c: ClipEntry): string {
  if (c.state) {
    const head = c.state.split(".")[0];
    return STATE_GROUP[head] ?? head.toLowerCase();
  }
  return groupOf(c.name);
}

/** 动作名里第一个有意义的词就是它的组（`A_actor_girl_idle_loop` → `idle`）。
 *  直接取首段会得到 a/b/c 这种没用的分组。 */
function groupOf(name: string): string {
  const tokens = name.split("_").filter(Boolean);
  const skip = new Set(["actor", "girl", "boy", "the", "anim", "loop", "state", "ui"]);
  for (const t of tokens) {
    const low = t.toLowerCase();
    if (low.length >= 3 && !skip.has(low) && !/^\d+$/.test(low)) return low;
  }
  return (tokens[tokens.length - 1] ?? name).toLowerCase();
}

function Hud() {
  const [wp, setWp] = useState<Wallpaper | null>(null);
  const [pctrl, setPctrl] = useState<ProgramCtrl>({
    playing: true,
    speed: 1,
    autoRotate: false,
    clip: "",
    cameraRev: 0,
    posX: 0,
    posY: 0,
    rotY: 0,
    scale: 1,
  });
  const [vctrl, setVctrl] = useState<VideoCtrl>({ playing: true, muted: true, volume: 100 });
  const [clips, setClips] = useState<ClipEntry[]>([]);
  const [group, setGroup] = useState<string>("");
  const [query, setQuery] = useState("");
  const [pickerOpen, setPickerOpen] = useState(false);
  const [modelOpen, setModelOpen] = useState(false);
  const [opsOpen, setOpsOpen] = useState(false);
  const [ops, setOps] = useState<OperatorItem[]>([]);
  const [switching, setSwitching] = useState("");
  const [switchErr, setSwitchErr] = useState("");
  const [collapsed, setCollapsed] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);

  const isProgram = wp?.kind === "program";
  const isVideo = wp?.kind === "video";

  useEffect(() => {
    document.documentElement.style.background = "transparent";
    document.body.style.background = "transparent";
    let alive = true;

    const loadClips = (path: string) => {
      void invoke<ClipEntry[]>("program_clips_list", { path })
        .then((list) => {
          if (alive) setClips((list ?? []).filter((c) => !!c.name));
        })
        .catch(() => undefined);
    };

    const onWallpaper = (next: Wallpaper) => {
      setWp(next);
      if (next.kind === "program") loadClips(next.path);
      if (next.kind !== "program" && next.kind !== "video") {
        // 没有可控制的东西就收起窗口，别在桌面上留一块吃点击的区域。
        void invoke("hud_sync").catch(() => undefined);
      }
    };

    void invoke<Wallpaper>("wallpaper_current")
      .then((w) => {
        if (alive) onWallpaper(w);
      })
      .catch(() => undefined);
    void invoke<ProgramCtrl>("wallpaper_program_get")
      .then((c) => {
        if (alive) setPctrl(c);
      })
      .catch(() => undefined);
    void invoke<VideoCtrl>("wallpaper_video_get")
      .then((c) => {
        if (alive) setVctrl(c);
      })
      .catch(() => undefined);

    const un = [
      listen<Wallpaper>("wallpaper://changed", (e) => onWallpaper(e.payload)),
      listen<ProgramCtrl>("wallpaper://program", (e) => setPctrl(e.payload)),
      listen<VideoCtrl>("wallpaper://video", (e) => setVctrl(e.payload)),
    ];
    return () => {
      alive = false;
      for (const u of un) void u.then((f) => f()).catch(() => undefined);
    };
  }, []);

  /** 窗口尺寸跟着内容走：收起只有一颗圆钮，展开是整条胶囊，面板展开再往上长。 */
  useLayoutEffect(() => {
    const el = rootRef.current;
    if (!el) return;
    const push = () => {
      const w = Math.ceil(el.offsetWidth) + 8;
      const h = Math.ceil(el.offsetHeight) + 8;
      void invoke("hud_resize", { width: w, height: h }).catch(() => undefined);
    };
    push();
    const ro = new ResizeObserver(push);
    ro.observe(el);
    return () => ro.disconnect();
  }, [collapsed, pickerOpen, modelOpen, opsOpen, wp?.kind, clips.length, ops.length, switching, switchErr]);

  const patchProgram = (patch: {
    playing?: boolean;
    speed?: number;
    rotate?: boolean;
    clip?: string;
    reset?: boolean;
    posX?: number;
    posY?: number;
    rotY?: number;
    scale?: number;
    persist?: boolean;
  }) => {
    setPctrl((p) => ({
      ...p,
      ...(patch.playing !== undefined ? { playing: patch.playing } : {}),
      ...(patch.speed !== undefined ? { speed: patch.speed } : {}),
      ...(patch.rotate !== undefined ? { autoRotate: patch.rotate } : {}),
      ...(patch.clip !== undefined ? { clip: patch.clip } : {}),
      ...(patch.posX !== undefined ? { posX: patch.posX } : {}),
      ...(patch.posY !== undefined ? { posY: patch.posY } : {}),
      ...(patch.rotY !== undefined ? { rotY: patch.rotY } : {}),
      ...(patch.scale !== undefined ? { scale: patch.scale } : {}),
    }));
    void invoke<ProgramCtrl>("wallpaper_program_set", patch)
      .then(setPctrl)
      .catch(() => undefined);
  };

  /** 拖动模型滑块：实时预览不写盘，松手/失焦时再持久化一次。 */
  const slideModel = (key: "posX" | "posY" | "rotY" | "scale", raw: string, persist = false) => {
    const value = Number(raw);
    if (!Number.isFinite(value)) return;
    const patch: {
      posX?: number;
      posY?: number;
      rotY?: number;
      scale?: number;
      persist?: boolean;
    } = { persist };
    patch[key] = value;
    patchProgram(patch);
  };
  const commitModel = (key: "posX" | "posY" | "rotY" | "scale", raw: string) =>
    slideModel(key, raw, true);

  const patchVideo = (patch: { playing?: boolean; muted?: boolean; volume?: number }) => {
    setVctrl((v) => ({ ...v, ...patch }));
    void invoke<VideoCtrl>("wallpaper_video_set", patch)
      .then(setVctrl)
      .catch(() => undefined);
  };

  const loadOps = () => {
    setSwitchErr("");
    void invoke<{ sequence: Array<Omit<OperatorItem, "index">>; currentIndex: number }>("library_scan")
      .then((cfg) => {
        const list: OperatorItem[] = (cfg.sequence ?? [])
          .map((it, index) => ({ ...it, index }))
          .filter((it) => it.kind === "program");
        list.sort(
          (a, b) =>
            (b.rarity ?? 0) - (a.rarity ?? 0) ||
            a.name.localeCompare(b.name, "zh-Hans-CN"),
        );
        setOps(list);
      })
      .catch(() => setSwitchErr("读取干员列表失败"));
  };

  const toggleOps = () => {
    const next = !opsOpen;
    setOpsOpen(next);
    if (next) {
      setPickerOpen(false);
      setModelOpen(false);
      loadOps();
    }
  };

  const switchOp = async (op: OperatorItem) => {
    if (switching) return;
    if (op.path === wp?.path) {
      setOpsOpen(false);
      return;
    }
    setSwitching(op.path);
    setSwitchErr("");
    try {
      await invoke("sequence_set_index", { index: op.index });
      setOpsOpen(false);
    } catch (e) {
      setSwitchErr(typeof e === "string" ? e : "切换干员失败");
    } finally {
      setSwitching("");
    }
  };

  const groups = useMemo(() => {
    const counts = new Map<string, number>();
    for (const c of clips) {
      const g = entryGroup(c);
      counts.set(g, (counts.get(g) ?? 0) + 1);
    }
    return [...counts.entries()]
      .sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0], "zh-Hans-CN"))
      .slice(0, 10);
  }, [clips]);

  const shownClips = useMemo(() => {
    const ranked = [...clips].sort((a, b) => {
      const featured = (b.featured ? 1 : 0) - (a.featured ? 1 : 0);
      if (featured) return featured;
      const idle = (IDLE_HINT_RE.test(a.name) ? 0 : 1) - (IDLE_HINT_RE.test(b.name) ? 0 : 1);
      if (idle) return idle;
      return clipLabel(a).localeCompare(clipLabel(b), "zh-Hans-CN");
    });
    const byGroup = group ? ranked.filter((c) => entryGroup(c) === group) : ranked;
    const q = query.trim().toLowerCase();
    const list = q ? byGroup.filter((c) => c.name.toLowerCase().includes(q)) : byGroup;
    return list.slice(0, 240);
  }, [clips, group, query]);

  if (!isProgram && !isVideo) return <div ref={rootRef} />;

  const iconPlay = (
    <svg width="14" height="14" viewBox="0 0 16 16" aria-hidden="true">
      <path d="M5 3.2l7 4.8-7 4.8V3.2z" fill="currentColor" />
    </svg>
  );
  const currentOp = ops.find((o) => o.path === wp?.path);
  const iconPause = (
    <svg width="14" height="14" viewBox="0 0 16 16" aria-hidden="true">
      <rect x="4" y="3" width="3" height="10" rx="1" fill="currentColor" />
      <rect x="9" y="3" width="3" height="10" rx="1" fill="currentColor" />
    </svg>
  );

  return (
    <div ref={rootRef} className="hud-root">
      <div className="pw-stage">
        <div className={`pw-hud pw-hud--dock${collapsed ? " pw-hud--collapsed" : ""}`}>
          {collapsed ? (
            <button
              type="button"
              className="pw-round"
              title="展开壁纸控件"
              aria-label="展开壁纸控件"
              onClick={() => setCollapsed(false)}
            >
              <svg width="16" height="16" viewBox="0 0 18 18" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                <path d="M4 11.5l5-5 5 5" />
              </svg>
            </button>
          ) : (
            <>
              {isProgram && modelOpen && (
                <div className="pw-picker pw-picker--dock pw-model" role="dialog" aria-label="调整模型">
                  <div className="pw-picker__head">
                    <span>模型姿态</span>
                    <button
                      type="button"
                      className="pw-model__reset"
                      title="恢复默认位置、旋转和缩放"
                      onClick={() => patchProgram({ posX: 0, posY: 0, rotY: 0, scale: 1, persist: true })}
                    >
                      恢复默认
                    </button>
                  </div>
                  <label className="pw-model__row">
                    <span className="pw-model__label">水平位置</span>
                    <input
                      type="range"
                      min={-1.5}
                      max={1.5}
                      step={0.01}
                      value={pctrl.posX}
                      onChange={(e) => slideModel("posX", e.target.value)}
                      onPointerUp={(e) => commitModel("posX", e.currentTarget.value)}
                      onKeyUp={(e) => commitModel("posX", e.currentTarget.value)}
                      onBlur={(e) => commitModel("posX", e.currentTarget.value)}
                      aria-label="模型水平位置"
                    />
                    <span className="pw-model__val">{pctrl.posX >= 0 ? "+" : ""}{pctrl.posX.toFixed(2)}</span>
                  </label>
                  <label className="pw-model__row">
                    <span className="pw-model__label">垂直位置</span>
                    <input
                      type="range"
                      min={-1.5}
                      max={1.5}
                      step={0.01}
                      value={pctrl.posY}
                      onChange={(e) => slideModel("posY", e.target.value)}
                      onPointerUp={(e) => commitModel("posY", e.currentTarget.value)}
                      onKeyUp={(e) => commitModel("posY", e.currentTarget.value)}
                      onBlur={(e) => commitModel("posY", e.currentTarget.value)}
                      aria-label="模型垂直位置"
                    />
                    <span className="pw-model__val">{pctrl.posY >= 0 ? "+" : ""}{pctrl.posY.toFixed(2)}</span>
                  </label>
                  <label className="pw-model__row">
                    <span className="pw-model__label">旋转</span>
                    <input
                      type="range"
                      min={-180}
                      max={180}
                      step={1}
                      value={pctrl.rotY}
                      onChange={(e) => slideModel("rotY", e.target.value)}
                      onPointerUp={(e) => commitModel("rotY", e.currentTarget.value)}
                      onKeyUp={(e) => commitModel("rotY", e.currentTarget.value)}
                      onBlur={(e) => commitModel("rotY", e.currentTarget.value)}
                      aria-label="模型旋转角度"
                    />
                    <span className="pw-model__val">{Math.round(pctrl.rotY)}°</span>
                  </label>
                  <label className="pw-model__row">
                    <span className="pw-model__label">缩放</span>
                    <input
                      type="range"
                      min={0.4}
                      max={2.4}
                      step={0.01}
                      value={pctrl.scale}
                      onChange={(e) => slideModel("scale", e.target.value)}
                      onPointerUp={(e) => commitModel("scale", e.currentTarget.value)}
                      onKeyUp={(e) => commitModel("scale", e.currentTarget.value)}
                      onBlur={(e) => commitModel("scale", e.currentTarget.value)}
                      aria-label="模型缩放"
                    />
                    <span className="pw-model__val">{pctrl.scale.toFixed(2)}×</span>
                  </label>
                  <div className="pw-model__hint">拖动即时生效，松手后自动记住当前壁纸的摆放</div>
                </div>
              )}

              {isProgram && opsOpen && (
                <div className="pw-picker pw-picker--dock pw-ops" role="dialog" aria-label="选择干员">
                  <div className="pw-picker__head">
                    <span>干员</span>
                    <span className="pw-picker__count">
                      {ops.length ? `${ops.length} 位 · 六星优先` : "扫描中…"}
                    </span>
                  </div>
                  {switchErr && <div className="pw-ops__err">{switchErr}</div>}
                  <div className="pw-ops__grid">
                    {ops.map((op) => {
                      const active = op.path === wp?.path;
                      const busy = switching === op.path;
                      return (
                        <button
                          type="button"
                          key={op.id}
                          className={`pw-op${active ? " on" : ""}${busy ? " busy" : ""}`}
                          title={`${op.name}${op.rarity ? ` · ${op.rarity}★` : ""}`}
                          disabled={!!switching && !busy}
                          onClick={() => void switchOp(op)}
                        >
                          <span className="pw-op__thumb">
                            {op.thumb ? (
                              <img
                                src={convertFileSrc(op.thumb)}
                                alt=""
                                loading="lazy"
                                decoding="async"
                                draggable={false}
                              />
                            ) : (
                              <em className="pw-op__initial">{op.name.slice(0, 1)}</em>
                            )}
                            {op.rarity ? (
                              <i className="pw-op__star">{op.rarity}★</i>
                            ) : null}
                            {busy && <span className="pw-op__spin" aria-hidden="true" />}
                            {active && <span className="pw-op__check" aria-hidden="true">✓</span>}
                          </span>
                          <span className="pw-op__name">{op.name}</span>
                        </button>
                      );
                    })}
                    {ops.length === 0 && !switchErr && (
                      <div className="pw-picker__empty">正在扫描程序壁纸…</div>
                    )}
                  </div>
                </div>
              )}

              {isProgram && pickerOpen && (
                <div className="pw-picker pw-picker--dock" role="dialog" aria-label="选择动作">
                  <div className="pw-picker__head">
                    <span>动作</span>
                    <span className="pw-picker__count">{clips.length} 个</span>
                  </div>
                  <input
                    className="pw-search"
                    autoFocus
                    value={query}
                    onChange={(e) => setQuery(e.target.value)}
                    placeholder="搜索动作，例如 idle / battle…"
                    aria-label="搜索动作"
                  />
                  <div className="pw-chips">
                    <button
                      type="button"
                      className={`pw-chip${group === "" ? " on" : ""}`}
                      onClick={() => setGroup("")}
                    >
                      全部
                    </button>
                    {groups.map(([g, n]) => (
                      <button
                        type="button"
                        key={g}
                        className={`pw-chip${group === g ? " on" : ""}`}
                        onClick={() => setGroup(g)}
                      >
                        {g}
                        <span>{n}</span>
                      </button>
                    ))}
                  </div>
                  <div className="pw-picker__list">
                    <button
                      type="button"
                      className={`pw-clip${pctrl.clip === "" ? " on" : ""}`}
                      onClick={() => {
                        patchProgram({ clip: "" });
                        setPickerOpen(false);
                      }}
                    >
                      <span className="pw-clip__name">自动待机</span>
                      <span className="pw-clip__meta">按站姿优先级挑选</span>
                    </button>
                    {shownClips.map((c) => (
                      <button
                        type="button"
                        key={c.file || c.name}
                        className={`pw-clip${pctrl.clip === c.name ? " on" : ""}`}
                        title={c.name}
                        onClick={() => {
                          patchProgram({ clip: c.name });
                          setPickerOpen(false);
                        }}
                      >
                        <span className="pw-clip__name">{clipLabel(c)}</span>
                        <span className="pw-clip__meta">
                          {(c.duration ?? 0) > 0 ? `${(c.duration ?? 0).toFixed(1)}s` : ""}
                          {c.loop ? " · 循环" : ""}
                        </span>
                      </button>
                    ))}
                    {shownClips.length === 0 && (
                      <div className="pw-picker__empty">
                        {clips.length === 0 ? "这个壁纸没有动作库" : "没有匹配的动作"}
                      </div>
                    )}
                  </div>
                </div>
              )}

              <div className="pw-bar">
                {isProgram ? (
                  <>
                    <button
                      type="button"
                      className="pw-btn pw-btn--primary"
                      title={pctrl.playing ? "暂停动画" : "播放动画"}
                      aria-label={pctrl.playing ? "暂停动画" : "播放动画"}
                      onClick={() => patchProgram({ playing: !pctrl.playing })}
                    >
                      {pctrl.playing ? iconPause : iconPlay}
                    </button>
                    <button
                      type="button"
                      className={`pw-toolbtn pw-toolbtn--ops${opsOpen ? " open" : ""}`}
                      title="切换干员（六星干员模型）"
                      aria-label="切换干员"
                      aria-pressed={opsOpen}
                      onClick={toggleOps}
                    >
                      <svg width="14" height="14" viewBox="0 0 18 18" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                        <circle cx="6" cy="5.4" r="2.2" />
                        <path d="M2.4 14.2c.3-2.4 1.7-3.8 3.6-3.8s3.3 1.4 3.6 3.8" />
                        <circle cx="12.4" cy="6.4" r="1.8" />
                        <path d="M10.6 14c.2-1.8 1.1-2.9 2.4-2.9 1.2 0 2.1 1.1 2.3 2.9" />
                      </svg>
                      <span>{currentOp?.name ?? "干员"}</span>
                    </button>
                    <button
                      type="button"
                      className={`pw-clipbtn${pickerOpen ? " open" : ""}`}
                      title="选择动作"
                      onClick={() => {
                        setPickerOpen((v) => !v);
                        setModelOpen(false);
                        setOpsOpen(false);
                        setQuery("");
                      }}
                    >
                      <span className="pw-clipbtn__label">动作</span>
                      <span className="pw-clipbtn__name">
                        {pctrl.clip
                          ? clipLabel(clips.find((c) => c.name === pctrl.clip) ?? { file: "", name: pctrl.clip })
                          : "自动待机"}
                      </span>
                      <svg width="10" height="6" viewBox="0 0 10 6" aria-hidden="true">
                        <path d="M1 1l4 4 4-4" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" />
                      </svg>
                    </button>
                    <button
                      type="button"
                      className={`pw-toolbtn${modelOpen ? " open" : ""}`}
                      title="调整模型位置、旋转和缩放"
                      aria-label="调整模型位置、旋转和缩放"
                      aria-pressed={modelOpen}
                      onClick={() => {
                        setModelOpen((v) => !v);
                        setPickerOpen(false);
                        setOpsOpen(false);
                      }}
                    >
                      <svg width="14" height="14" viewBox="0 0 18 18" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                        <path d="M9 2.4l5.4 3.1v7L9 15.6l-5.4-3.1v-7L9 2.4z" />
                        <path d="M3.6 5.5L9 8.6l5.4-3.1M9 8.6v7" />
                      </svg>
                      <span>模型</span>
                    </button>
                    <span className="pw-sep" aria-hidden="true" />
                    <label className="pw-speed" title="动画速度">
                      <span>速度</span>
                      <input
                        type="range"
                        min={0.25}
                        max={2}
                        step={0.05}
                        value={pctrl.speed}
                        onChange={(e) => patchProgram({ speed: Number(e.target.value) })}
                        aria-label="动画速度"
                      />
                      <span className="pw-speed__val">{pctrl.speed.toFixed(2)}×</span>
                    </label>
                    <span className="pw-sep" aria-hidden="true" />
                    <button
                      type="button"
                      className={`pw-btn${pctrl.autoRotate ? " active" : ""}`}
                      title={pctrl.autoRotate ? "停止自动旋转" : "自动旋转镜头"}
                      aria-label="自动旋转镜头"
                      aria-pressed={pctrl.autoRotate}
                      onClick={() => patchProgram({ rotate: !pctrl.autoRotate })}
                    >
                      <svg width="15" height="15" viewBox="0 0 18 18" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                        <path d="M14.5 8.2A5.8 5.8 0 0 1 4 11.6" />
                        <path d="M3.5 9.8A5.8 5.8 0 0 1 14 6.4" />
                        <path d="M14 3.4v3h-3M4 14.6v-3h3" />
                      </svg>
                    </button>
                    <button
                      type="button"
                      className="pw-btn"
                      title="重置镜头"
                      aria-label="重置镜头"
                      onClick={() => patchProgram({ reset: true })}
                    >
                      <svg width="15" height="15" viewBox="0 0 18 18" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" aria-hidden="true">
                        <circle cx="9" cy="9" r="2.2" />
                        <path d="M9 2.5v2.2M9 13.3v2.2M2.5 9h2.2M13.3 9h2.2" />
                        <circle cx="9" cy="9" r="5.6" strokeOpacity=".55" />
                      </svg>
                    </button>
                  </>
                ) : (
                  <>
                    <button
                      type="button"
                      className="pw-btn pw-btn--primary"
                      title={vctrl.playing ? "暂停视频" : "播放视频"}
                      aria-label={vctrl.playing ? "暂停视频" : "播放视频"}
                      onClick={() => patchVideo({ playing: !vctrl.playing })}
                    >
                      {vctrl.playing ? iconPause : iconPlay}
                    </button>
                    <button
                      type="button"
                      className="pw-btn"
                      title={vctrl.muted ? "取消静音" : "静音"}
                      aria-label={vctrl.muted ? "取消静音" : "静音"}
                      onClick={() => patchVideo({ muted: !vctrl.muted })}
                    >
                      <svg width="16" height="16" viewBox="0 0 18 18" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                        <path d="M3 7.2h2.6L9 4.4v9.2L5.6 10.8H3z" />
                        {vctrl.muted ? (
                          <path d="M12 6.6l3.4 3.4M15.4 6.6L12 10" />
                        ) : (
                          <path d="M11.6 6.6a2.8 2.8 0 0 1 0 3.8M13.4 5a5 5 0 0 1 0 7" />
                        )}
                      </svg>
                    </button>
                    <span className="pw-sep" aria-hidden="true" />
                    <label className="pw-speed" title="视频音量">
                      <span>音量</span>
                      <input
                        type="range"
                        min={0}
                        max={100}
                        value={vctrl.volume}
                        disabled={vctrl.muted}
                        onChange={(e) => patchVideo({ volume: Number(e.target.value) })}
                        aria-label="视频音量"
                      />
                      <span className="pw-speed__val">
                        {vctrl.muted ? "静音" : `${vctrl.volume}%`}
                      </span>
                    </label>
                  </>
                )}
                <span className="pw-sep" aria-hidden="true" />
                <button
                  type="button"
                  className="pw-btn pw-btn--muted"
                  title="收起控件"
                  aria-label="收起控件"
                  onClick={() => {
                    setPickerOpen(false);
                    setModelOpen(false);
                    setOpsOpen(false);
                    setCollapsed(true);
                  }}
                >
                  <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true">
                    <path d="M2 6h8" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
                  </svg>
                </button>
              </div>
            </>
          )}
        </div>
      </div>
    </div>
  );
}

createRoot(document.getElementById("root")!).render(<Hud />);