import { useCallback, useEffect, useRef, useState } from "react";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import {
  accentFor,
  cellRectToPx,
  createFromDrag,
  drawZoneOnCanvas,
  firstFreeArea,
  gridForBounds,
  makeZone,
  moveZone,
  orientationOfGrid,
  presetsForOrientation,
  projectPreset,
  resizeZone,
  type HandleId,
  type ZoneDto,
  type ZoneMaterial,
  type ZonePreset,
  type ZoneRect,
  type ZoneTitleStyle,
  type ZonesFile,
} from "@nexdesk/shared";

type Props = {
  wallpaperPath: string;
  onLog: (msg: string) => void;
};

const MATERIALS: { value: ZoneMaterial; label: string }[] = [
  { value: "Frost", label: "磨砂玻璃" },
  { value: "Outline", label: "描边" },
  { value: "Paper", label: "素笺" },
  { value: "Brushed", label: "拉丝金属" },
  { value: "Fluted", label: "棱纹玻璃" },
  { value: "LiquidGlass", label: "流体玻璃" },
];

const TITLE_STYLES: { value: ZoneTitleStyle; label: string }[] = [
  { value: "Chip", label: "胶囊标题" },
  { value: "Etched", label: "蚀刻标题" },
  { value: "Bar", label: "顶栏标题" },
  { value: "Bare", label: "裸文字" },
  { value: "None", label: "无标题" },
];

type DragMode =
  | { kind: "create"; sx: number; sy: number }
  | { kind: "move"; id: string; sx: number; sy: number; orig: ZoneRect }
  | {
      kind: "resize";
      id: string;
      handle: HandleId;
      sx: number;
      sy: number;
      orig: ZoneRect;
    };

const HANDLE_IDS: HandleId[] = ["nw", "n", "ne", "w", "e", "sw", "s", "se"];

export function ZoneEditor({ wallpaperPath, onLog }: Props) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const wrapRef = useRef<HTMLDivElement | null>(null);
  const [zones, setZones] = useState<ZoneDto[]>([]);
  const [selected, setSelected] = useState<string | null>(null);
  const [snap, setSnap] = useState<ZonesFile | null>(null);
  const [gridSize, setGridSize] = useState({ w: 1280, h: 720 });
  const dragRef = useRef<DragMode | null>(null);
  const [bgReady, setBgReady] = useState(0);

  const loadZones = useCallback(async () => {
    try {
      const r = await invoke<ZonesFile>("zones_get");
      setZones(r.zones || []);
      setSnap(r);
    } catch {
      /* first run */
    }
  }, []);

  useEffect(() => {
    void loadZones();
  }, [loadZones]);

  // Size canvas to container
  useEffect(() => {
    const wrap = wrapRef.current;
    if (!wrap) return;
    const ro = new ResizeObserver(() => {
      const w = wrap.clientWidth || 960;
      const h = Math.round(w * 0.5625);
      setGridSize({ w, h });
    });
    ro.observe(wrap);
    return () => ro.disconnect();
  }, []);

  // Paint wallpaper + zones
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const { w, h } = gridSize;
    const dpr = Math.min(2, window.devicePixelRatio || 1);
    canvas.width = w * dpr;
    canvas.height = h * dpr;
    canvas.style.width = `${w}px`;
    canvas.style.height = `${h}px`;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, w, h);

    const paintZones = (bg?: CanvasImageSource | null) => {
      if (bg) {
        ctx.drawImage(bg, 0, 0, w, h);
      } else {
        const g = ctx.createLinearGradient(0, 0, w, h);
        g.addColorStop(0, "#2a3340");
        g.addColorStop(1, "#1a222c");
        ctx.fillStyle = g;
        ctx.fillRect(0, 0, w, h);
      }
      const grid = gridForBounds({ x: 0, y: 0, w, h });
      zones.forEach((z, i) => {
        const rect = cellRectToPx(z, grid);
        drawZoneOnCanvas(ctx, z, rect, accentFor(i, z), bg || null, { w, h });
        if (z.id === selected) {
          ctx.save();
          ctx.strokeStyle = "#7cc4ff";
          ctx.lineWidth = 2;
          ctx.setLineDash([6, 4]);
          ctx.strokeRect(rect.left, rect.top, rect.width, rect.height);
          ctx.restore();
          // resize handles
          const hs = 8;
          for (const hid of HANDLE_IDS) {
            const hp = handlePoint(hid, rect);
            ctx.fillStyle = "#7cc4ff";
            ctx.fillRect(hp.x - hs / 2, hp.y - hs / 2, hs, hs);
          }
        }
      });
    };

    if (wallpaperPath) {
      const img = new Image();
      img.crossOrigin = "anonymous";
      img.onload = () => {
        paintZones(img);
        setBgReady((n) => n + 1);
      };
      img.onerror = () => paintZones(null);
      try {
        img.src = wallpaperPath.startsWith("http")
          ? wallpaperPath
          : convertFileSrc(wallpaperPath);
      } catch {
        img.src = convertFileSrc(wallpaperPath);
      }
    } else {
      paintZones(null);
    }
  }, [zones, selected, gridSize, wallpaperPath, bgReady]);

  const persist = useCallback(async (next: ZoneDto[]) => {
    setZones(next);
    try {
      await invoke("zones_save", { zones: next });
    } catch (e) {
      onLog(String(e));
    }
  }, [onLog]);

  const pxToCell = (e: React.MouseEvent) => {
    const canvas = canvasRef.current!;
    const rect = canvas.getBoundingClientRect();
    const x = e.clientX - rect.left;
    const y = e.clientY - rect.top;
    const grid = gridForBounds({
      x: 0,
      y: 0,
      w: rect.width,
      h: rect.height,
    });
    return {
      cx: (x - grid.originX) / grid.cellWidth,
      cy: (y - grid.originY) / grid.cellHeight,
      x,
      y,
      grid,
      rect,
    };
  };

  const hitHandle = (e: React.MouseEvent): HandleId | null => {
    const { x, y, rect } = pxToCell(e);
    const grid = gridForBounds({ x: 0, y: 0, w: rect.width, h: rect.height });
    const z = zones.find((v) => v.id === selected);
    if (!z) return null;
    const r = cellRectToPx(z, grid);
    for (const hid of HANDLE_IDS) {
      const hp = handlePoint(hid, r);
      if (Math.abs(x - hp.x) <= 10 && Math.abs(y - hp.y) <= 10) return hid;
    }
    return null;
  };

  const hitZone = (e: React.MouseEvent): ZoneDto | null => {
    const { x, y, rect } = pxToCell(e);
    const grid = gridForBounds({ x: 0, y: 0, w: rect.width, h: rect.height });
    for (let i = zones.length - 1; i >= 0; i--) {
      const r = cellRectToPx(zones[i], grid);
      if (
        x >= r.left &&
        x <= r.left + r.width &&
        y >= r.top &&
        y <= r.top + r.height
      ) {
        return zones[i];
      }
    }
    return null;
  };

  const onMouseDown = (e: React.MouseEvent) => {
    const handle = hitHandle(e);
    const { cx, cy } = pxToCell(e);
    if (handle && selected) {
      const z = zones.find((v) => v.id === selected)!;
      dragRef.current = {
        kind: "resize",
        id: z.id,
        handle,
        sx: cx,
        sy: cy,
        orig: { cellX: z.cellX, cellY: z.cellY, cellsWide: z.cellsWide, cellsTall: z.cellsTall },
      };
      return;
    }
    const hit = hitZone(e);
    if (hit) {
      setSelected(hit.id);
      dragRef.current = {
        kind: "move",
        id: hit.id,
        sx: cx,
        sy: cy,
        orig: {
          cellX: hit.cellX,
          cellY: hit.cellY,
          cellsWide: hit.cellsWide,
          cellsTall: hit.cellsTall,
        },
      };
      return;
    }
    setSelected(null);
    dragRef.current = { kind: "create", sx: cx, sy: cy };
  };

  const onMouseMove = (e: React.MouseEvent) => {
    const drag = dragRef.current;
    if (!drag) return;
    const { cx, cy, rect } = pxToCell(e);
    const grid = gridForBounds({ x: 0, y: 0, w: rect.width, h: rect.height });

    if (drag.kind === "create") {
      const r = createFromDrag(
        { cx: drag.sx, cy: drag.sy },
        { cx, cy },
        grid.columns,
        grid.rows,
      );
      // live preview via temp zone
      const preview = makeZone({
        ...r,
        title: "新分区",
        id: "__preview__",
      });
      setZones((prev) => {
        const without = prev.filter((z) => z.id !== "__preview__");
        return [...without, preview];
      });
      return;
    }

    const dx = cx - drag.sx;
    const dy = cy - drag.sy;
    setZones((prev) =>
      prev.map((z) => {
        if (z.id !== drag.id) return z;
        if (drag.kind === "move") {
          const moved = moveZone(drag.orig, dx, dy, grid.columns, grid.rows);
          return { ...z, ...moved };
        }
        const resized = resizeZone(
          drag.orig,
          drag.handle,
          dx,
          dy,
          grid.columns,
          grid.rows,
        );
        return { ...z, ...resized };
      }),
    );
  };

  const onMouseUp = async (e: React.MouseEvent) => {
    const drag = dragRef.current;
    dragRef.current = null;
    if (!drag) return;
    const { cx, cy, rect } = pxToCell(e);
    const grid = gridForBounds({ x: 0, y: 0, w: rect.width, h: rect.height });

    if (drag.kind === "create") {
      const r = createFromDrag(
        { cx: drag.sx, cy: drag.sy },
        { cx, cy },
        grid.columns,
        grid.rows,
      );
      // too small → click adds a default zone at free area
      if (Math.abs(cx - drag.sx) < 0.4 && Math.abs(cy - drag.sy) < 0.4) {
        const free = firstFreeArea(grid, zones, 6, 4);
        const z = makeZone({ ...free, title: `分区 ${zones.length + 1}` });
        await persist([...zones.filter((v) => v.id !== "__preview__"), z]);
        setSelected(z.id);
        return;
      }
      const z = makeZone({ ...r, title: `分区 ${zones.length + 1}` });
      await persist([...zones.filter((v) => v.id !== "__preview__"), z]);
      setSelected(z.id);
      return;
    }
    await persist(zones.filter((v) => v.id !== "__preview__"));
  };

  const selectedZone = zones.find((z) => z.id === selected) || null;

  const patchSelected = async (patch: Partial<ZoneDto>) => {
    if (!selectedZone) return;
    const next = zones.map((z) =>
      z.id === selectedZone.id ? { ...z, ...patch } : z,
    );
    await persist(next);
  };

  const applyPreset = async (preset: ZonePreset) => {
    const grid = gridForBounds({ x: 0, y: 0, w: gridSize.w, h: gridSize.h });
    const projected = projectPreset(preset, grid);
    await persist(projected);
    setSelected(null);
    onLog(`已套用预设「${preset.name}」— ${projected.length} 个分区`);
  };

  const addZone = async () => {
    const grid = gridForBounds({ x: 0, y: 0, w: gridSize.w, h: gridSize.h });
    const free = firstFreeArea(grid, zones, 6, 4);
    const z = makeZone({ ...free, title: `分区 ${zones.length + 1}` });
    await persist([...zones, z]);
    setSelected(z.id);
  };

  const removeSelected = async () => {
    if (!selectedZone) return;
    const next = zones.filter((z) => z.id !== selectedZone.id);
    await persist(next);
    setSelected(null);
  };

  const bakeAndApply = async () => {
    // Bake at full wallpaper resolution (not the preview CSS size).
    const W = 1920;
    const H = 1080;
    const off = document.createElement("canvas");
    off.width = W;
    off.height = H;
    const ctx = off.getContext("2d");
    if (!ctx) return;

    let bgImg: HTMLImageElement | null = null;
    if (wallpaperPath) {
      try {
        const img = new Image();
        img.crossOrigin = "anonymous";
        await new Promise<void>((res, rej) => {
          img.onload = () => res();
          img.onerror = () => rej(new Error("bg"));
          img.src = wallpaperPath.startsWith("http")
            ? wallpaperPath
            : convertFileSrc(wallpaperPath);
        });
        bgImg = img;
        ctx.drawImage(img, 0, 0, W, H);
      } catch {
        const g = ctx.createLinearGradient(0, 0, W, H);
        g.addColorStop(0, "#2a3340");
        g.addColorStop(1, "#1a222c");
        ctx.fillStyle = g;
        ctx.fillRect(0, 0, W, H);
      }
    } else {
      const g = ctx.createLinearGradient(0, 0, W, H);
      g.addColorStop(0, "#2a3340");
      g.addColorStop(1, "#1a222c");
      ctx.fillStyle = g;
      ctx.fillRect(0, 0, W, H);
    }
    const grid = gridForBounds({ x: 0, y: 0, w: W, h: H });
    zones
      .filter((z) => z.id !== "__preview__")
      .forEach((z, i) => {
        drawZoneOnCanvas(ctx, z, cellRectToPx(z, grid), accentFor(i, z), bgImg, {
          w: W,
          h: H,
        });
      });

    const blob = await new Promise<Blob | null>((res) =>
      off.toBlob(res, "image/png"),
    );
    if (!blob) {
      onLog("导出合成壁纸失败");
      return;
    }
    const buf = new Uint8Array(await blob.arrayBuffer());
    try {
      if (wallpaperPath) {
        await invoke("zones_capture_snapshot", {
          currentWallpaper: wallpaperPath,
        });
      }
      const r = await invoke<{ ok: boolean; note?: string }>(
        "wallpaper_apply_baked",
        { bytes: buf },
      );
      onLog(`分区已写入壁纸 · ${r.note || "完成"}`);
    } catch (e) {
      onLog(String(e));
    }
  };

  const restore = async () => {
    try {
      const r = await invoke<{ restored?: string | null }>("zones_restore");
      onLog(
        r.restored
          ? `已还原到快照壁纸 · ${r.restored}`
          : "已清除分区状态（无快照）",
      );
    } catch (e) {
      onLog(String(e));
    }
  };

  const presets = presetsForOrientation(
    orientationOfGrid({
      screenWidth: gridSize.w,
      screenHeight: gridSize.h,
    }),
  );

  return (
    <div>
      <p style={{ opacity: 0.75, marginTop: 0 }}>
        对标 DeskMakeover：在壁纸上绘制整理分区（半格吸附 · 材质/标题 ·
        预设布局 · 动手前快照、一键还原）。拖空白框选新建，拖分区移动，角点缩放。
      </p>

      <div className="row" style={{ marginBottom: 8, flexWrap: "wrap", gap: 6 }}>
        {presets.map((p) => (
          <button key={p.id} disabled={false} onClick={() => void applyPreset(p)}>
            {p.name}
          </button>
        ))}
        <button onClick={() => void addZone()}>+ 添加分区</button>
        <button onClick={() => void removeSelected()} disabled={!selectedZone}>
          删除选中
        </button>
        <button className="primary" onClick={() => void bakeAndApply()}>
          应用到壁纸（烘焙分区）
        </button>
        <button onClick={() => void restore()}>一键还原</button>
      </div>

      <div
        ref={wrapRef}
        style={{
          position: "relative",
          width: "100%",
          borderRadius: 10,
          overflow: "hidden",
          border: "1px solid rgba(255,255,255,0.12)",
          cursor: "crosshair",
          userSelect: "none",
        }}
      >
        <canvas
          ref={canvasRef}
          onMouseDown={onMouseDown}
          onMouseMove={onMouseMove}
          onMouseUp={onMouseUp}
          onMouseLeave={onMouseUp}
        />
      </div>

      {selectedZone && (
        <div
          className="row"
          style={{
            marginTop: 10,
            flexWrap: "wrap",
            gap: 8,
            alignItems: "flex-end",
          }}
        >
          <label className="field">
            标题
            <input
              className="input"
              value={selectedZone.title}
              onChange={(e) => void patchSelected({ title: e.target.value })}
            />
          </label>
          <label className="field">
            Emoji
            <input
              className="input"
              style={{ width: 72 }}
              value={selectedZone.emoji || ""}
              onChange={(e) =>
                void patchSelected({ emoji: e.target.value || null })
              }
            />
          </label>
          <label className="field">
            材质
            <select
              className="input"
              value={selectedZone.material}
              onChange={(e) =>
                void patchSelected({ material: e.target.value as ZoneMaterial })
              }
            >
              {MATERIALS.map((m) => (
                <option key={m.value} value={m.value}>
                  {m.label}
                </option>
              ))}
            </select>
          </label>
          <label className="field">
            标题样式
            <select
              className="input"
              value={selectedZone.titleStyle}
              onChange={(e) =>
                void patchSelected({
                  titleStyle: e.target.value as ZoneTitleStyle,
                })
              }
            >
              {TITLE_STYLES.map((t) => (
                <option key={t.value} value={t.value}>
                  {t.label}
                </option>
              ))}
            </select>
          </label>
          <label className="field">
            圆角 {Math.round(selectedZone.cornerRadius)}
            <input
              type="range"
              min={0}
              max={60}
              value={selectedZone.cornerRadius}
              onChange={(e) =>
                void patchSelected({ cornerRadius: Number(e.target.value) })
              }
            />
          </label>
          <label className="field">
            透明度{" "}
            {Math.round(
              (selectedZone.fillOpacity ?? 0.76) * 100,
            )}
            %
            <input
              type="range"
              min={5}
              max={100}
              value={Math.round((selectedZone.fillOpacity ?? 0.76) * 100)}
              onChange={(e) =>
                void patchSelected({
                  fillOpacity: Number(e.target.value) / 100,
                })
              }
            />
          </label>
          <label className="field">
            色调
            <select
              className="input"
              value={selectedZone.tone}
              onChange={(e) =>
                void patchSelected({
                  tone: e.target.value as ZoneDto["tone"],
                })
              }
            >
              <option value="Auto">自动</option>
              <option value="Light">浅色</option>
              <option value="Dark">深色</option>
            </select>
          </label>
          <label className="field">
            投影
            <input
              type="checkbox"
              checked={selectedZone.shadow}
              onChange={(e) => void patchSelected({ shadow: e.target.checked })}
            />
          </label>
        </div>
      )}

      {snap?.applied && (
        <div className="status" style={{ marginTop: 8 }}>
          分区已烘焙到壁纸。点「一键还原」可回到快照原壁纸。
        </div>
      )}

      {zones.filter((z) => z.id !== "__preview__").length > 0 && (
        <div className="seq" style={{ marginTop: 10 }}>
          {zones
            .filter((z) => z.id !== "__preview__")
            .map((z, i) => (
              <div
                key={z.id}
                className="seq-card"
                style={{
                  cursor: "pointer",
                  outline:
                    z.id === selected ? "2px solid #7cc4ff" : undefined,
                }}
                onClick={() => setSelected(z.id)}
              >
                <div className="thumb-name">
                  {z.emoji ? z.emoji + " " : ""}
                  {z.title || `分区 ${i + 1}`}
                </div>
                <div className="thumb-name" style={{ opacity: 0.7 }}>
                  {z.material} · {z.cellsWide}×{z.cellsTall} 格
                </div>
              </div>
            ))}
        </div>
      )}
    </div>
  );
}

function handlePoint(
  hid: HandleId,
  r: { left: number; top: number; width: number; height: number },
): { x: number; y: number } {
  const { left, top, width, height } = r;
  const cx = left + width / 2;
  const cy = top + height / 2;
  switch (hid) {
    case "nw":
      return { x: left, y: top };
    case "n":
      return { x: cx, y: top };
    case "ne":
      return { x: left + width, y: top };
    case "w":
      return { x: left, y: cy };
    case "e":
      return { x: left + width, y: cy };
    case "sw":
      return { x: left, y: top + height };
    case "s":
      return { x: cx, y: top + height };
    case "se":
      return { x: left + width, y: top + height };
  }
}
