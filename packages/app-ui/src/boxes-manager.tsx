// Boxes management card for the main window (DeskBox parity controls).
import { useCallback, useEffect, useState } from "react";
import type React from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { listen } from "@tauri-apps/api/event";
import type { DesktopBox } from "./boxes-layer";

type BoxesFileDto = {
  layerEnabled: boolean;
  hideIcons: boolean;
  boxes: DesktopBox[];
};

type OrganizeCategory = {
  category: string;
  count: number;
  sample: string[];
};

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

export function BoxesManager({ onLog }: { onLog: (msg: string) => void }) {
  const [layerOn, setLayerOn] = useState(false);
  const [hideIcons, setHideIcons] = useState(true);
  const [boxes, setBoxes] = useState<DesktopBox[]>([]);
  const [preview, setPreview] = useState<{
    categories: OrganizeCategory[];
    desktop: string;
  } | null>(null);
  const [destRoot, setDestRoot] = useState("");
  const [busy, setBusy] = useState(false);

  const reload = useCallback(async () => {
    try {
      const r = await invoke<BoxesFileDto>("boxes_get");
      setBoxes(r.boxes || []);
      setLayerOn(r.layerEnabled === true);
      setHideIcons(r.hideIcons !== false);
    } catch {
      /* first run */
    }
  }, []);

  useEffect(() => {
    void reload();
    const un = listen("boxes://changed", () => void reload());
    return () => {
      void un.then((f) => f());
    };
  }, [reload]);

  const save = useCallback(
    async (next: {
      layerEnabled?: boolean;
      boxes?: DesktopBox[];
      hideIcons?: boolean;
    }) => {
      const file = await invoke<BoxesFileDto>("boxes_get");
      const payload: BoxesFileDto = {
        layerEnabled: next.layerEnabled ?? file.layerEnabled,
        hideIcons: next.hideIcons ?? file.hideIcons ?? true,
        boxes: next.boxes ?? file.boxes,
      };
      await invoke("boxes_save", { boxes: payload });
    },
    [],
  );

  const toggleHideIcons = useCallback(
    async (next: boolean) => {
      setHideIcons(next);
      try {
        await save({ hideIcons: next });
        if (layerOn) {
          await invoke("desktop_icons_set", { hidden: next });
        }
        onLog(next ? "盒子层开启时将隐藏桌面图标" : "保留桌面图标显示");
      } catch (e) {
        onLog(String(e));
      }
    },
    [layerOn, onLog, save],
  );

  const toggleLayer = useCallback(async () => {
    setBusy(true);
    try {
      if (layerOn) {
        const msg = await invoke<string>("hide_boxes_window");
        onLog(msg);
        setLayerOn(false);
      } else {
        const msg = await invoke<string>("show_boxes_window");
        onLog(msg);
        setLayerOn(true);
      }
      await reload();
    } catch (e) {
      onLog(String(e));
    } finally {
      setBusy(false);
    }
  }, [layerOn, onLog, reload]);

  const addBox = useCallback(async () => {
    try {
      const dir = await open({ directory: true });
      if (typeof dir !== "string") return;
      const file = await invoke<BoxesFileDto>("boxes_get");
      const box: DesktopBox = {
        id: `box-${Date.now()}`,
        title: dir.split(/[\\/]/).filter(Boolean).pop() || "新盒子",
        folder: dir,
        x: 60 + ((file.boxes.length * 48) % 400),
        y: 80 + ((file.boxes.length * 40) % 200),
        w: 320,
        h: 220,
        layout: "icons",
        visible: true,
        sortBy: "name",
        sortAsc: true,
        collapsed: false,
        accent: "",
      };
      await save({ boxes: [...file.boxes, box] });
      if (!layerOn) await invoke("show_boxes_window").catch(() => undefined);
      onLog(`已添加盒子:${box.title}`);
      await reload();
    } catch (e) {
      onLog(String(e));
    }
  }, [layerOn, onLog, reload, save]);

  const removeBox = useCallback(
    async (id: string) => {
      try {
        const file = await invoke<BoxesFileDto>("boxes_get");
        await save({ boxes: file.boxes.filter((b) => b.id !== id) });
        onLog("盒子已删除");
      } catch (e) {
        onLog(String(e));
      }
    },
    [onLog, save],
  );

  const renameBox = useCallback(
    async (box: DesktopBox) => {
      const t = window.prompt("盒子名称", box.title);
      if (!t || !t.trim()) return;
      try {
        const file = await invoke<BoxesFileDto>("boxes_get");
        await save({
          boxes: file.boxes.map((b) => (b.id === box.id ? { ...b, title: t.trim() } : b)),
        });
      } catch (e) {
        onLog(String(e));
      }
    },
    [onLog, save],
  );

  const doPreview = useCallback(async () => {
    setBusy(true);
    try {
      const desktop = await invoke<string>("desktop_dir");
      const r = await invoke<{
        ok: boolean;
        desktop: string;
        categories?: OrganizeCategory[];
        error?: string;
      }>("organize_preview", { desktopDir: desktop });
      if (!r.ok) {
        onLog(r.error || "预览失败");
        setPreview(null);
        return;
      }
      setPreview({ categories: r.categories || [], desktop: r.desktop });
      if (!destRoot) setDestRoot(`${r.desktop}\\已整理`);
      onLog(
        `预览:${(r.categories || []).map((c) => `${c.category}×${c.count}`).join("、") || "无可整理文件"}`,
      );
    } catch (e) {
      onLog(String(e));
    } finally {
      setBusy(false);
    }
  }, [destRoot, onLog]);

  const doOrganize = useCallback(async () => {
    if (!destRoot.trim()) {
      onLog("请先填写整理目标目录");
      return;
    }
    setBusy(true);
    try {
      const desktop = await invoke<string>("desktop_dir");
      const r = await invoke<{
        ok: boolean;
        moved?: number;
        errors?: string[];
        error?: string;
      }>("organize_desktop", {
        desktopDir: desktop,
        destRoot,
        mode: "apply",
      });
      if (!r.ok) {
        onLog(r.error || "整理失败");
        return;
      }
      onLog(`整理完成:移动 ${r.moved ?? 0} 个文件${r.errors?.length ? `,失败 ${r.errors.length}` : ""}`);
      setPreview(null);
    } catch (e) {
      onLog(String(e));
    } finally {
      setBusy(false);
    }
  }, [destRoot, onLog]);

  return (
    <div>
      <p style={{ fontSize: 12.5, opacity: 0.85, margin: "0 0 10px" }}>
        对标 DeskBox:盒子直接显示在壁纸层上,光标移入即可交互(打开/拖拽/重命名/回收站删除),
        移出则点击穿透到桌面图标。双击标题栏可折叠为胶囊。
      </p>
      <div style={{ display: "flex", gap: 8, flexWrap: "wrap", marginBottom: 12 }}>
        <button
          style={layerOn ? btnPrimary : btn}
          disabled={busy}
          onClick={() => void toggleLayer()}
        >
          {layerOn ? "● 盒子层已启用(点击关闭)" : "○ 盒子层已关闭(点击开启)"}
        </button>
        <button style={btn} onClick={() => void addBox()}>
          + 添加盒子(选择文件夹)
        </button>
        <button style={btn} disabled={busy} onClick={() => void doPreview()}>
          整理桌面:预览
        </button>
      </div>
      <label
        style={{
          display: "flex",
          alignItems: "center",
          gap: 6,
          fontSize: 12,
          opacity: 0.9,
          marginBottom: 12,
          cursor: "pointer",
        }}
      >
        <input
          type="checkbox"
          checked={hideIcons}
          onChange={(e) => void toggleHideIcons(e.target.checked)}
        />
        开启盒子层时隐藏桌面图标(文件仍可通过「桌面」盒子访问)
      </label>

      {preview && (
        <div
          style={{
            border: "1px solid rgba(var(--fg-rgb),0.12)",
            borderRadius: 10,
            padding: 10,
            marginBottom: 12,
            background: "rgba(var(--fg-rgb),0.04)",
          }}
        >
          <div style={{ fontSize: 12.5, fontWeight: 600, marginBottom: 6 }}>
            将整理 {preview.desktop} 下的文件:
          </div>
          <div style={{ fontSize: 12, opacity: 0.85, marginBottom: 8 }}>
            {preview.categories.map((c) => `${c.category}(${c.count})`).join("、") || "没有可移动的文件"}
          </div>
          <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
            <input
              value={destRoot}
              onChange={(e) => setDestRoot(e.target.value)}
              placeholder="分类文件夹目标目录"
              style={{
                flex: 1,
                fontSize: 12,
                padding: "5px 8px",
                borderRadius: 8,
                border: "1px solid rgba(var(--fg-rgb),0.16)",
                background: "rgba(0,0,0,0.35)",
                color: "var(--fg)",
              }}
            />
            <button style={btnPrimary} disabled={busy} onClick={() => void doOrganize()}>
              执行整理
            </button>
            <button style={btn} onClick={() => setPreview(null)}>
              取消
            </button>
          </div>
        </div>
      )}

      <div style={{ display: "grid", gap: 8 }}>
        {boxes.length === 0 && (
          <div style={{ fontSize: 12, opacity: 0.6 }}>
            还没有盒子 — 点「添加盒子」把常用文件夹放上桌面。
          </div>
        )}
        {boxes.map((b, i) => (
          <div
            key={b.id}
            style={{
              border: "1px solid rgba(var(--fg-rgb),0.1)",
              borderRadius: 10,
              padding: 10,
              background: "rgba(var(--fg-rgb),0.04)",
              display: "flex",
              alignItems: "center",
              gap: 10,
            }}
          >
            <span
              style={{
                width: 10,
                height: 10,
                borderRadius: 99,
                flexShrink: 0,
                background: /^#[0-9a-fA-F]{6}$/.test(b.accent) ? b.accent : "#3b82f6",
              }}
            />
            <div style={{ minWidth: 0, flex: 1 }}>
              <div style={{ fontSize: 13, fontWeight: 600 }}>
                {i + 1}. {b.title}
                {b.collapsed ? " · 胶囊" : ""}
              </div>
              <div
                style={{
                  fontSize: 11,
                  opacity: 0.7,
                  overflow: "hidden",
                  textOverflow: "ellipsis",
                  whiteSpace: "nowrap",
                }}
                title={b.folder}
              >
                {b.folder || "(未绑定)"}
              </div>
            </div>
            <button style={btn} onClick={() => void renameBox(b)}>
              重命名
            </button>
            <button style={btn} onClick={() => void removeBox(b.id)}>
              删除
            </button>
          </div>
        ))}
      </div>
    </div>
  );
}
