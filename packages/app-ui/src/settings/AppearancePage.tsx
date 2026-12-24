/**
 * 外观 — the single page that manages every style the app has.
 *
 * Two layers, and the page shows them as two sections on purpose:
 *
 *   theme    — *what* the app is made of: a JSON document in
 *              `<config>/themes/` supplying ink colours, the glass base
 *              (tone / span / cool shift / alpha / rim / blur) and radius and
 *              motion scales. `theme_apply` makes one live everywhere.
 *   presets  — *how much* of it shows: material (how much wallpaper reads
 *              through), motion (how long anything takes), radius (one arc
 *              scale). They multiply the theme.
 *
 * The preview is the honesty check: it is a real `.nx-glass` plate reading the
 * same tokens the change just wrote, so what the card shows is what the dock
 * will look like — no separate approximation to go stale.
 */
import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

type Material = "graphite" | "clear" | "solid" | "wallpaper";
type Motion = "standard" | "calm" | "off";
type Radius = "tight" | "standard" | "round";

type Prefs = { material: Material; motion: Motion; radius: Radius };
type ThemeRow = { id: string; name: string; description: string; dark: boolean; accent: string };
/** The full document, round-tripped to `theme_save` when this page edits it. */
type ThemeDoc = {
  id: string;
  name: string;
  description: string;
  dark: boolean;
  color: Record<string, string>;
  material: Record<string, number>;
  motion: { scale: number };
  radius: { scale: number };
};
type Snapshot = {
  prefs: Prefs;
  theme: { id: string; name: string; dark: boolean };
  doc?: ThemeDoc;
  themes: ThemeRow[];
  tokens: Record<string, string>;
};

/** Ids whose JSON ships with the app; the delete button is hidden for them. */
const BUILTIN_IDS = ["graphite", "midnight", "violet"];

/** Apply a snapshot to this document. Tokens first — the rows below read
 *  `--accent` for their swatches, so the list repaints with the new theme in
 *  the same frame the choice lands. */
function applySnapshot(snap: Snapshot) {
  const root = document.documentElement;
  for (const [k, v] of Object.entries(snap.tokens || {})) {
    root.style.setProperty(k, v);
  }
  root.dataset.material = snap.prefs.material;
  root.dataset.motion = snap.prefs.motion;
  root.dataset.radius = snap.prefs.radius;
  if (snap.theme?.id) root.dataset.theme = snap.theme.id;
}

const MATERIALS: [Material, string, string][] = [
  ["graphite", "石墨玻璃", "默认。桌面亮度能透上来，白字仍然压得住。"],
  ["clear", "更透", "玻璃更薄、模糊更大，壁纸更明显。"],
  ["solid", "更实", "接近实心，亮壁纸下也稳；适合花花绿绿的背景。"],
  ["wallpaper", "跟随壁纸", "不再抽掉壁纸的颜色，玻璃带一点环境色。"],
];

const MOTIONS: [Motion, string, string][] = [
  ["standard", "标准", "当前节奏：浮层 168ms 入场、120ms 退场。"],
  ["calm", "克制", "约一半时长，形变一样，等待更少。"],
  ["off", "关闭", "不做动画，副屏 / 远程桌面下最安静。"],
];

const RADII: [Radius, string, string][] = [
  ["tight", "紧凑", "0.78×，边角更利落。"],
  ["standard", "标准", "Dock 22px、盒子 14px、小件 9px。"],
  ["round", "圆润", "1.25×，更软。"],
];

function Segmented<T extends string>({
  value,
  options,
  onChange,
}: {
  value: T;
  options: [T, string, string][];
  onChange: (v: T) => void;
}) {
  return (
    <div className="set-stack">
      <div className="segmented" role="radiogroup">
        {options.map(([id, label]) => (
          <button
            key={id}
            role="radio"
            aria-checked={value === id}
            className={value === id ? "on" : ""}
            onClick={() => onChange(id)}
          >
            {label}
          </button>
        ))}
      </div>
      <p className="set-row__desc" style={{ margin: 0 }}>
        {options.find(([id]) => id === value)?.[2]}
      </p>
    </div>
  );
}

export function AppearancePage({ onLog }: { onLog?: (line: string) => void }) {
  const [prefs, setPrefs] = useState<Prefs>({
    material: "graphite",
    motion: "standard",
    radius: "standard",
  });
  const [theme, setTheme] = useState<{ id: string; name: string; dark: boolean } | null>(null);
  const [doc, setDoc] = useState<ThemeDoc | null>(null);
  const [themes, setThemes] = useState<ThemeRow[]>([]);
  const [dirPath, setDirPath] = useState("");
  const [busy, setBusy] = useState(false);

  const adopt = (snap: Snapshot) => {
    applySnapshot(snap);
    setPrefs(snap.prefs);
    setTheme(snap.theme ?? null);
    setDoc(snap.doc ?? null);
    setThemes(snap.themes ?? []);
  };

  useEffect(() => {
    void invoke<Snapshot>("theme_get")
      .then(adopt)
      .catch(() => undefined);
  }, []);

  const patch = async (p: Partial<Prefs>) => {
    const next = { ...prefs, ...p };
    setPrefs(next); // optimistic: the token write is what the preview reads
    setBusy(true);
    try {
      const snap = await invoke<Snapshot>("theme_set", { prefs: next });
      adopt(snap);
      onLog?.(`外观已切换：${snap.prefs.material} / ${snap.prefs.motion} / ${snap.prefs.radius}`);
    } catch (e) {
      setPrefs(prefs);
      onLog?.(`外观切换失败：${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const pick = async (id: string) => {
    if (id === theme?.id) return;
    setBusy(true);
    try {
      const snap = await invoke<Snapshot>("theme_apply", { id });
      adopt(snap);
      onLog?.(`主题已切换：${snap.theme?.name ?? id}`);
    } catch (e) {
      onLog?.(`主题切换失败：${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const reload = async () => {
    setBusy(true);
    try {
      const snap = await invoke<Snapshot>("theme_reload");
      adopt(snap);      onLog?.(`主题已从磁盘重新读取：${snap.theme?.name ?? ""}`);
    } catch (e) {
      onLog?.(`主题重新读取失败：${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const openDir = async () => {
    try {
      setDirPath(await invoke<string>("theme_open_dir"));
    } catch (e) {
      onLog?.(`打开主题文件夹失败：${String(e)}`);
    }
  };

  /** Accent edit: write the whole document back. The backend applies it when
   *  the id is the live one, so dragging the picker repaints the app as you go —
   *  and the change lands in the same file you would hand-edit. */
  const setAccent = async (accent: string) => {
    if (!doc) return;
    const next: ThemeDoc = { ...doc, color: { ...doc.color, accent } };
    setDoc(next); // optimistic: the swatch and the preview read the tokens
    setBusy(true);
    try {
      const snap = await invoke<Snapshot>("theme_save", { doc: next });
      adopt(snap);
      onLog?.(`强调色已保存：${accent}`);
    } catch (e) {
      setDoc(doc);
      onLog?.(`强调色保存失败：${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const duplicate = async () => {
    if (!theme) return;
    setBusy(true);
    try {
      const snap = await invoke<Snapshot>("theme_duplicate", { id: theme.id });
      adopt(snap);
      onLog?.(`已复制主题：${theme.name}`);
    } catch (e) {
      onLog?.(`复制主题失败：${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const remove = async () => {
    if (!theme || BUILTIN_IDS.includes(theme.id)) return;
    setBusy(true);
    try {
      const snap = await invoke<Snapshot>("theme_delete", { id: theme.id });
      adopt(snap);
      onLog?.(`已删除主题：${theme.name}`);
    } catch (e) {
      onLog?.(`删除主题失败：${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <section className="card">
        <h2>主题</h2>
        <div className="theme-list">
          {themes.map((t) => {
            const active = t.id === theme?.id;
            return (
              <button
                key={t.id}
                className={`theme-item${active ? " on" : ""}`}
                onClick={() => void pick(t.id)}
              >
                <span
                  aria-hidden
                  className="theme-swatch"
                  style={{ background: t.accent || "#0a84ff" }}
                />
                <span className="theme-text">
                  <span className="theme-name">
                    {t.name}
                    <span className="theme-id">{t.id}</span>
                  </span>
                  <span className="set-row__desc">{t.description}</span>
                </span>
                <span className="theme-state">{active ? "使用中" : ""}</span>
              </button>
            );
          })}
        </div>
        {doc && (
          <div className="set-row" style={{ marginTop: 6 }}>
            <span className="set-row__text">
              <span className="set-row__title">强调色</span>
              <span className="set-row__desc">
                {doc.color?.accent} · 直接写进 {doc.id}.json
              </span>
            </span>
            <span className="set-row__control">
              <input
                type="color"
                className="theme-color"
                value={doc.color?.accent ?? "#3B82F6"}
                disabled={busy}
                onChange={(e) => void setAccent(e.target.value)}
              />
            </span>
          </div>
        )}

        <div className="set-actions" style={{ marginTop: 12 }}>
          <button onClick={() => void reload()} disabled={busy} className="primary">
            重新读取
          </button>
          <button onClick={() => void openDir()}>打开主题文件夹</button>
          <button onClick={() => void duplicate()} disabled={busy || !theme}>
            复制为自定义
          </button>
          {theme && !BUILTIN_IDS.includes(theme.id) && (
            <button onClick={() => void remove()} disabled={busy}>
              删除此主题
            </button>
          )}
        </div>
        <p className="hint" style={{ marginBottom: 0 }}>
          主题是 <code>themes/&lt;id&gt;.json</code> 里的一份文档：颜色、玻璃的底色/透明度/模糊、圆角与动效倍率。
          只写要改的字段即可，缺的字段回落到石墨默认值，例如
          {" "}
          <code>{`{"id":"ink","name":"墨","color":{"accent":"#7C5CFF"}}`}</code>
          。改完点「重新读取」立即生效，不用重启。
          {dirPath ? ` 当前目录：${dirPath}` : ""}
        </p>
      </section>

      <section className="card">
        <h2>材质 · 动效 · 圆角</h2>
        <div style={{ display: "grid", gap: 18 }}>
          <label className="field grow">
            材质
            <Segmented
              value={prefs.material}
              options={MATERIALS}
              onChange={(v) => void patch({ material: v })}
            />
          </label>
          <label className="field grow">
            动效
            <Segmented value={prefs.motion} options={MOTIONS} onChange={(v) => void patch({ motion: v })} />
          </label>
          <label className="field grow">
            圆角
            <Segmented value={prefs.radius} options={RADII} onChange={(v) => void patch({ radius: v })} />
          </label>
        </div>
        <p className="hint">
          这三个开关是全局的：Dock 胶囊、悬停预览卡、右侧系统键浮层、桌面盒子、设置窗口都读同一套令牌，
          改一次全部跟着变。它们乘在主题之上——主题决定玻璃是什么颜色，这里决定露出多少。
          {busy ? "（写入中…）" : ""}
        </p>
      </section>

      <section className="card">
        <h2>预览</h2>
        <div
          className="nx-glass"
          style={{
            padding: 16,
            display: "grid",
            gap: 10,
            maxWidth: 420,
          }}
        >
          <div style={{ fontSize: 13, fontWeight: 600 }}>
            玻璃预览
            <span
              style={{
                marginLeft: 8,
                padding: "1px 8px",
                borderRadius: 999,
                fontSize: 11,
                background: "rgba(var(--accent-rgb), .9)",
                color: "#fff",
              }}
            >
              {theme?.name ?? "石墨"}
            </span>
          </div>
          <div style={{ fontSize: 12, opacity: 0.78, lineHeight: 1.5 }}>
            这张卡用的就是当前材质令牌：底板透明度、模糊、边缘亮线、圆角全部来自同一组 `--mat-*`。
          </div>
        </div>
      </section>
    </>
  );
}
