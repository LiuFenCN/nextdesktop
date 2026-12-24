// Widget gallery + layer controls. Everything here talks to the same
// nextdesktop-widgets.json the wallpaper layer renders from, so a change shows up
// on the desktop immediately (widgets://changed).
import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  DEFAULT_THEME,
  KIND_META,
  KIND_ORDER,
  accentOf,
  kindMeta,
  makeWidget,
  type DesktopWidget,
  type WidgetKind,
  type WidgetTheme,
  type WidgetsFile,
  type WidgetsPayload,
} from "../widgets/model";

type Props = {
  onLog: (line: string) => void;
};

const ROW_STYLE: React.CSSProperties = {
  display: "flex",
  alignItems: "center",
  gap: 10,
  fontSize: 12,
  margin: "6px 0",
};

const LABEL_STYLE: React.CSSProperties = { width: 86, opacity: 0.8 };

const emptyFile = (): WidgetsFile => ({
  layerEnabled: false,
  settings: DEFAULT_THEME,
  widgets: [],
});

export function WidgetsPage({ onLog }: Props) {
  const [file, setFile] = useState<WidgetsFile>(emptyFile);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    try {
      const r = await invoke<WidgetsPayload>("widgets_get");
      setFile({
        layerEnabled: r.layerEnabled === true,
        settings: { ...DEFAULT_THEME, ...(r.settings ?? {}) },
        widgets: r.widgets ?? [],
      });
    } catch {
      /* first run */
    }
  }, []);

  useEffect(() => {
    void load();
    const un = listen("widgets://changed", () => void load());
    return () => {
      void un.then((f) => f());
    };
  }, [load]);

  const commit = useCallback(
    async (next: WidgetsFile, line?: string) => {
      setFile(next);
      try {
        await invoke("widgets_save", { widgets: next });
        if (line) onLog(line);
      } catch (e) {
        onLog(`小组件保存失败：${String(e).slice(0, 80)}`);
      }
    },
    [onLog],
  );

  const toggleLayer = async (on: boolean) => {
    setBusy(true);
    try {
      const msg = on
        ? await invoke<string>("show_widgets_layer")
        : await invoke<string>("hide_widgets_layer");
      onLog(msg);
      await load();
    } catch (e) {
      onLog(`小组件层切换失败：${String(e).slice(0, 80)}`);
    } finally {
      setBusy(false);
    }
  };

  const patchWidget = (id: string, patch: Partial<DesktopWidget>) => {
    void commit({
      ...file,
      widgets: file.widgets.map((w) => (w.id === id ? { ...w, ...patch } : w)),
    });
  };

  const removeWidget = (id: string) => {
    const w = file.widgets.find((x) => x.id === id);
    void commit(
      { ...file, widgets: file.widgets.filter((x) => x.id !== id) },
      `已移除小组件${w ? `：${kindMeta(w.kind).label}` : ""}`,
    );
  };

  const addWidget = async (kind: WidgetKind) => {
    const next = makeWidget(kind, file.widgets.length);
    const list = [...file.widgets, next];
    const hadLayer = file.layerEnabled;
    setBusy(true);
    try {
      // Save first so `show_widgets_layer` does not seed the starter set on
      // top of the widget the user just asked for.
      await invoke("widgets_save", {
        widgets: { ...file, layerEnabled: true, widgets: list },
      });
      if (!hadLayer) await invoke<string>("show_widgets_layer");
      await load();
      onLog(`已添加小组件：${kindMeta(kind).label}`);
    } catch (e) {
      onLog(`添加失败：${String(e).slice(0, 80)}`);
    } finally {
      setBusy(false);
    }
  };

  const setTheme = async (patch: Partial<WidgetTheme>) => {
    const settings = { ...file.settings, ...patch };
    setFile((f) => ({ ...f, settings }));
    try {
      await invoke("widgets_theme_set", {
        opacity: settings.opacity,
        blur: settings.blur,
        shadow: settings.shadow,
        snap: settings.snap,
        labels: settings.labels,
      });
    } catch {
      /* best effort */
    }
  };

  const visibleCount = file.widgets.filter((w) => w.visible !== false).length;

  return (
    <>
      <section className="card">
        <h2>桌面小组件</h2>
        <p className="hint" style={{ marginTop: 0 }}>
          小组件画在引擎壁纸窗口里，和桌面盒子共用一套光标命中：移入组件可交互，移出即点击穿透。
          支持毛玻璃、吸附、固定、鼠标穿透与不透明度。
        </p>
        <div style={ROW_STYLE}>
          <label
            style={{ display: "flex", alignItems: "center", gap: 8, cursor: "pointer" }}
          >
            <input
              type="checkbox"
              checked={file.layerEnabled}
              disabled={busy}
              onChange={(e) => void toggleLayer(e.target.checked)}
            />
            <span style={{ fontSize: 12.5 }}>启用小组件层</span>
          </label>
          <span style={{ marginLeft: "auto", fontSize: 12, opacity: 0.7 }}>
            {file.layerEnabled ? `已启用 · 显示 ${visibleCount} 个` : "未启用"}
          </span>
        </div>
      </section>

      <section className="card">
        <h2>组件库</h2>
        <div
          style={{
            display: "grid",
            gridTemplateColumns: "repeat(auto-fill, minmax(180px, 1fr))",
            gap: 10,
          }}
        >
          {KIND_ORDER.map((kind) => {
            const meta = KIND_META[kind];
            return (
              <div
                key={kind}
                style={{
                  border: "1px solid var(--line, rgba(120,140,170,.22))",
                  borderRadius: 12,
                  padding: "10px 12px",
                  display: "flex",
                  flexDirection: "column",
                  gap: 6,
                  minHeight: 112,
                }}
              >
                <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                  <span style={{ fontSize: 20, opacity: 0.85 }}>{meta.glyph}</span>
                  <strong style={{ fontSize: 13 }}>{meta.label}</strong>
                  <span style={{ marginLeft: "auto", fontSize: 10, opacity: 0.55 }}>
                    {meta.w}×{meta.h}
                  </span>
                </div>
                <div style={{ fontSize: 11, opacity: 0.66, lineHeight: 1.45, flex: 1 }}>
                  {meta.hint}
                </div>
                <button
                  className="primary"
                  disabled={busy}
                  onClick={() => void addWidget(kind)}
                  style={{ alignSelf: "flex-start" }}
                >
                  ＋ 添加到桌面
                </button>
              </div>
            );
          })}
        </div>
      </section>

      <section className="card">
        <h2>已放置的组件</h2>
        {file.widgets.length === 0 ? (
          <p className="hint" style={{ marginTop: 0 }}>
            还没有组件。启用小组件层时会自动放置时钟、天气、系统监控三个默认组件，也可以从上面的组件库添加。
          </p>
        ) : null}
        {file.widgets.map((w) => {
          const meta = kindMeta(w.kind);
          return (
            <div
              key={w.id}
              style={{
                display: "flex",
                alignItems: "center",
                gap: 10,
                padding: "8px 0",
                borderBottom: "1px solid var(--line, rgba(120,140,170,.18))",
                flexWrap: "wrap",
              }}
            >
              <span style={{ fontSize: 18, width: 24, textAlign: "center" }}>{meta.glyph}</span>
              <div style={{ minWidth: 120 }}>
                <div style={{ fontSize: 12.5 }}>
                  {meta.label}
                  {w.visible === false ? (
                    <span style={{ fontSize: 10, opacity: 0.55, marginLeft: 6 }}>（已隐藏）</span>
                  ) : null}
                </div>
                <div style={{ fontSize: 10, opacity: 0.55 }}>
                  {Math.round(w.x)}, {Math.round(w.y)} · {Math.round(w.w)}×{Math.round(w.h)}
                  {w.accent ? ` · ${accentOf(w)}` : ""}
                </div>
              </div>
              <label
                style={{ display: "flex", alignItems: "center", gap: 5, fontSize: 11.5, cursor: "pointer" }}
              >
                <input
                  type="checkbox"
                  checked={w.visible !== false}
                  onChange={(e) => patchWidget(w.id, { visible: e.target.checked })}
                />
                显示
              </label>
              <label
                style={{ display: "flex", alignItems: "center", gap: 5, fontSize: 11.5, cursor: "pointer" }}
              >
                <input
                  type="checkbox"
                  checked={w.locked === true}
                  onChange={(e) => patchWidget(w.id, { locked: e.target.checked })}
                />
                固定
              </label>
              <label
                style={{ display: "flex", alignItems: "center", gap: 5, fontSize: 11.5, cursor: "pointer" }}
              >
                <input
                  type="checkbox"
                  checked={w.clickThrough === true}
                  onChange={(e) => patchWidget(w.id, { clickThrough: e.target.checked })}
                />
                鼠标穿透
              </label>
              <select
                value={String(w.opacity > 0 ? w.opacity : 0)}
                onChange={(e) => patchWidget(w.id, { opacity: Number(e.target.value) })}
                title="组件不透明度"
                style={{ fontSize: 11.5 }}
              >
                <option value="0">跟随主题</option>
                <option value="0.55">半透明</option>
                <option value="0.8">偏实</option>
                <option value="0.95">不透明</option>
              </select>
              {w.kind === "note" ? (
                <input
                  className="input"
                  style={{ flex: 1, minWidth: 160, fontSize: 11.5 }}
                  value={typeof w.options.text === "string" ? w.options.text : ""}
                  placeholder="便签内容"
                  onChange={(e) =>
                    patchWidget(w.id, {
                      options: { ...(w.options ?? {}), text: e.target.value },
                    })
                  }
                />
              ) : null}
              {w.kind === "launcher" ? (
                <span style={{ fontSize: 10.5, opacity: 0.6 }}>
                  {Array.isArray(w.options.items) ? `${(w.options.items as unknown[]).length} 个入口` : "0 个入口"}
                </span>
              ) : null}
              <button
                style={{ marginLeft: "auto", fontSize: 11.5 }}
                onClick={() => removeWidget(w.id)}
              >
                删除
              </button>
            </div>
          );
        })}
        {file.widgets.length > 0 ? (
          <div className="row" style={{ marginTop: 10 }}>
            <button
              onClick={() =>
                void commit(
                  {
                    ...file,
                    widgets: file.widgets.map((w, i) => ({
                      ...w,
                      x: 40 + ((i * 30) % 260),
                      y: 40 + ((i * 26) % 200),
                      visible: true,
                    })),
                  },
                  "已把组件排回左上角的默认列",
                )
              }
            >
              重排到默认位置
            </button>
            <button
              onClick={() =>
                void commit(
                  { ...file, widgets: file.widgets.map((w) => ({ ...w, visible: true })) },
                  "已显示全部组件",
                )
              }
            >
              全部显示
            </button>
          </div>
        ) : null}
      </section>

      <section className="card">
        <h2>外观</h2>
        <label style={ROW_STYLE}>
          <span style={LABEL_STYLE}>不透明度</span>
          <input
            type="range"
            min={0.2}
            max={0.98}
            step={0.02}
            value={file.settings.opacity}
            onChange={(e) => void setTheme({ opacity: Number(e.target.value) })}
            style={{ flex: 1 }}
          />
          <span style={{ width: 38, textAlign: "right", opacity: 0.8 }}>
            {Math.round(file.settings.opacity * 100)}%
          </span>
        </label>
        <label style={ROW_STYLE}>
          <span style={LABEL_STYLE}>毛玻璃模糊</span>
          <input
            type="range"
            min={0}
            max={40}
            step={1}
            value={file.settings.blur}
            onChange={(e) => void setTheme({ blur: Number(e.target.value) })}
            style={{ flex: 1 }}
          />
          <span style={{ width: 38, textAlign: "right", opacity: 0.8 }}>
            {file.settings.blur}px
          </span>
        </label>
        <label style={{ ...ROW_STYLE, cursor: "pointer" }}>
          <input
            type="checkbox"
            checked={file.settings.shadow}
            onChange={(e) => void setTheme({ shadow: e.target.checked })}
          />
          投影（组件与壁纸的层次感）
        </label>
        <label style={{ ...ROW_STYLE, cursor: "pointer" }}>
          <input
            type="checkbox"
            checked={file.settings.snap}
            onChange={(e) => void setTheme({ snap: e.target.checked })}
          />
          拖动吸附（8px 网格、屏幕边缘、相邻组件对齐）
        </label>
        <label style={{ ...ROW_STYLE, cursor: "pointer" }}>
          <input
            type="checkbox"
            checked={file.settings.labels}
            onChange={(e) => void setTheme({ labels: e.target.checked })}
          />
          悬停时显示组件类型小字
        </label>
      </section>
    </>
  );
}
