import { useEffect, useMemo, useRef, useState } from "react";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import type { SequenceLike } from "@nextdesktop/shared";
import { renderProgramPreview } from "../program-preview";
import { INTERVALS, type AppConfig } from "./types";

type VideoState = {
  isVideo: boolean;
  playing: boolean;
  muted: boolean;
  volume: number;
};

type VideoPatch = Partial<Pick<VideoState, "playing" | "muted" | "volume">>;

type ProgramState = {
  isProgram: boolean;
  playing: boolean;
  speed: number;
  autoRotate: boolean;
  clip: string;
  cameraRev: number;
};

type ProgramClipOption = { name: string; duration: number; loop: boolean };

type ProgramPatch = {
  playing?: boolean;
  speed?: number;
  rotate?: boolean;
  clip?: string;
  reset?: boolean;
};

type Props = {
  cfg: AppConfig;
  busy: boolean;
  /** Kept for API compatibility; playback controls live on the wallpaper now. */
  video?: VideoState;
  program?: ProgramState;
  programClips?: ProgramClipOption[];
  onApplyNext: () => void;
  onShuffle: () => void;
  onImport: () => void;
  onIntervalChange: (sec: number) => void;
  onApplyIndex: (index: number) => void;
  onDeleteItem: (item: SequenceLike) => Promise<void> | void;
  onRandomChange: (on: boolean) => void;
  onFillChange: (fill: string) => void;
  onPatchVideo?: (patch: VideoPatch) => void;
  onPatchProgram?: (patch: ProgramPatch) => void;
};

const PAGE_SIZE = 60;

/** The three wallpaper families the user sees: 静态 / 动态 / 程序. */
type Category = "static" | "video" | "program";

const CATEGORIES: {
  id: Category;
  label: string;
  title: string;
  badge: string;
  empty: string;
}[] = [
  { id: "static", label: "静态", title: "静态壁纸", badge: "IMG", empty: "还没有静态壁纸，导入图片后会出现在这里。" },
  { id: "video", label: "动态", title: "动态壁纸", badge: "VID", empty: "还没有动态壁纸，导入视频后会出现在这里。" },
  { id: "program", label: "程序", title: "程序壁纸", badge: "3D", empty: "还没有程序壁纸，扫描包含 GLB 的程序目录后会出现在这里。" },
];

function categoryOf(kind: string): Category {
  if (kind === "video") return "video";
  if (kind === "program") return "program";
  return "static";
}

function badgeOf(kind: string): string {
  if (kind === "video") return "VID";
  if (kind === "program") return "3D";
  if (kind === "web") return "WEB";
  return "IMG";
}

export function WallpaperPage(props: Props) {
  const { cfg } = props;
  const initial = categoryOf(cfg.sequence[cfg.currentIndex]?.kind ?? "image");
  const [category, setCategory] = useState<Category>(initial);
  const [requestedPage, setPage] = useState(0);
  /** 二次确认的卡片：第一次点 × 只是把它选中，再点一次才真删。 */
  const [confirmId, setConfirmId] = useState<string | null>(null);
  const [pendingId, setPendingId] = useState<string | null>(null);
  /** 刚渲染好的预览（path → 缩略图文件），不必等下一次 config 回读。 */
  const [previews, setPreviews] = useState<Record<string, string>>({});

  const counts = useMemo(() => {
    const c: Record<Category, number> = { static: 0, video: 0, program: 0 };
    for (const it of cfg.sequence) c[categoryOf(it.kind)] += 1;
    return c;
  }, [cfg.sequence]);

  const filtered = useMemo(() => {
    const list = cfg.sequence
      .map((it, original) => ({ it, original }))
      .filter(({ it }) => categoryOf(it.kind) === category);
    if (category === "program") {
      // Six-star operators first, then alphabetical (Chinese locale-aware).
      list.sort(
        (a, b) =>
          (b.it.rarity ?? 0) - (a.it.rarity ?? 0) ||
          a.it.name.localeCompare(b.it.name, "zh-Hans-CN"),
      );
    }
    return list;
  }, [cfg.sequence, category]);

  const cat = CATEGORIES.find((c) => c.id === category)!;
  const pageCount = Math.max(1, Math.ceil(filtered.length / PAGE_SIZE));
  const page = Math.min(requestedPage, pageCount - 1);
  const start = page * PAGE_SIZE;
  const current = cfg.sequence[cfg.currentIndex];
  const visible = filtered.slice(start, start + PAGE_SIZE);

  // 3D 壁纸的真实预览：GLB 没有系统缩略图，这里离屏渲一帧存进缓存。
  // 只在“程序”分类可见时做，一次一个，结果落到 config 的 thumb 上。
  const renderQueue = useRef<Set<string>>(new Set());
  useEffect(() => {
    if (category !== "program") return;
    let cancelled = false;
    const missing = visible
      .filter(({ it }) => !it.thumb && !previews[it.path] && !renderQueue.current.has(it.path))
      .slice(0, 4);
    if (!missing.length) return;
    void (async () => {
      for (const { it } of missing) {
        if (cancelled) return;
        renderQueue.current.add(it.path);
        const dataUrl = await renderProgramPreview(it.path);
        if (cancelled || !dataUrl) continue;
        try {
          const thumb = await invoke<string>("program_preview_save", {
            path: it.path,
            dataUrl,
          });
          setPreviews((p) => ({ ...p, [it.path]: thumb }));
        } catch {
          /* 预览失败就保持占位块，不影响使用 */
        }
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [category, visible, previews]);

  const askDelete = async (it: SequenceLike) => {
    if (confirmId !== it.id) {
      setConfirmId(it.id);
      return;
    }
    setConfirmId(null);
    setPendingId(it.id);
    try {
      await props.onDeleteItem(it);
    } finally {
      setPendingId(null);
    }
  };

  return (
    <>
      <section className="card">
        <div className="wp-bar">
          <div className="segmented" role="tablist" aria-label="壁纸类别">
            {CATEGORIES.map((c) => (
              <button
                key={c.id}
                role="tab"
                aria-selected={category === c.id}
                className={category === c.id ? "on" : ""}
                onClick={() => {
                  setCategory(c.id);
                  setPage(0);
                }}
              >
                {c.label}
                <span className="seg-count">{counts[c.id]}</span>
              </button>
            ))}
          </div>
          <div className="wp-bar__info">
            <span className="dot" aria-hidden="true" />
            <span className="wp-current" title={current?.path}>
              {current ? `正在播放 · ${current.name}` : "尚未选择壁纸"}
            </span>
          </div>
        </div>
        <div className="set-actions" style={{ marginTop: 14 }}>
          <button
            className="primary"
            disabled={props.busy || cfg.sequence.length === 0}
            onClick={props.onApplyNext}
          >
            播放下一张
          </button>
          <button disabled={props.busy} onClick={props.onShuffle}>
            随机重排
          </button>
          <button disabled={props.busy} onClick={props.onImport}>
            导入壁纸…
          </button>
        </div>
      </section>

      <section className="card">
        <div className="wp-grid-head">
          <h2>
            {cat.title}
            <span className="seg-count" style={{ marginLeft: 8 }}>
              {filtered.length} 项
            </span>
          </h2>
          {pageCount > 1 && (
            <div className="wp-pager" style={{ marginTop: 0 }}>
              <button disabled={page === 0} onClick={() => setPage(page - 1)}>
                上一页
              </button>
              <span aria-live="polite">
                {page + 1} / {pageCount}
              </span>
              <button disabled={page + 1 >= pageCount} onClick={() => setPage(page + 1)}>
                下一页
              </button>
            </div>
          )}
        </div>
        {filtered.length === 0 ? (
          <div className="set-empty" style={{ marginTop: 10 }}>
            {cat.empty}
          </div>
        ) : (
          <div className="seq" key={`${page}-${category}`}>
            {visible.map(({ it, original }) => {
              const thumb = previews[it.path] || it.thumb;
              const isProgram = categoryOf(it.kind) === "program";
              const armed = confirmId === it.id;
              const busy = pendingId === it.id;
              const badge = isProgram && it.rarity ? `${it.rarity}★` : badgeOf(it.kind);
              return (
                <div
                  key={it.id}
                  className={`seq-card${original === cfg.currentIndex ? " on" : ""}${
                    armed ? " armed" : ""
                  }${pendingId ? " deleting" : ""}`}
                  title={it.path}
                >
                  <button
                    className="thumb-btn"
                    onClick={() => {
                      if (confirmId) {
                        setConfirmId(null);
                        return;
                      }
                      props.onApplyIndex(original);
                    }}
                  >
                    <span className={`thumb${isProgram ? " thumb--program" : ""}`}>
                      {thumb ? (
                        <img
                          src={convertFileSrc(thumb)}
                          alt=""
                          loading="lazy"
                          decoding="async"
                        />
                      ) : (
                        <span className="thumb-fallback">
                          <span>{badge}</span>
                          {isProgram ? <em>预览生成中…</em> : null}
                        </span>
                      )}
                    </span>
                    <span className="wp-badge">{badge}</span>
                    <span className="thumb-name">{it.name}</span>
                  </button>
                  <button
                    className={`del${armed ? " armed" : ""}`}
                    disabled={busy}
                    onClick={(e) => {
                      e.stopPropagation();
                      void askDelete(it);
                    }}
                    title={armed ? "再点一次确认移除" : "移到回收站"}
                    aria-label={`移除 ${it.name}`}
                  >
                    {busy ? (
                      <span className="spinner" aria-hidden="true" />
                    ) : armed ? (
                      "确认"
                    ) : (
                      "×"
                    )}
                  </button>
                </div>
              );
            })}
          </div>
        )}
        {pageCount > 1 && (
          <div className="wp-pager">
            <button disabled={page === 0} onClick={() => setPage(page - 1)}>
              上一页
            </button>
            <span aria-live="polite">
              第 {page + 1} / {pageCount} 页
            </span>
            <button disabled={page + 1 >= pageCount} onClick={() => setPage(page + 1)}>
              下一页
            </button>
          </div>
        )}
      </section>

      <section className="card">
        <h2>播放设置</h2>
        <div className="set-row">
          <span className="set-row__text">
            <span className="set-row__title">自动切换</span>
            <span className="set-row__desc">后台线程也会照常轮换，主窗口隐藏不影响。</span>
          </span>
          <span className="set-row__control">
            <select
              value={cfg.switchIntervalSec}
              onChange={(e) => props.onIntervalChange(Number(e.target.value))}
            >
              {INTERVALS.map((i) => (
                <option key={i.v} value={i.v}>
                  {i.label}
                </option>
              ))}
            </select>
          </span>
        </div>
        <div className="set-row">
          <span className="set-row__text">
            <span className="set-row__title">填充方式</span>
            <span className="set-row__desc">静态壁纸在桌面上的缩放方式。</span>
          </span>
          <span className="set-row__control">
            <select
              value={cfg.wallpaperFill}
              onChange={(e) => props.onFillChange(e.target.value)}
            >
              <option value="fill">填充（裁切铺满）</option>
              <option value="fit">适应（完整显示）</option>
              <option value="stretch">拉伸</option>
              <option value="center">居中</option>
              <option value="tile">平铺</option>
            </select>
          </span>
        </div>
        <label className="set-row">
          <span className="set-row__text">
            <span className="set-row__title">随机顺序</span>
            <span className="set-row__desc">切换时从序列里随机抽取而不是依次播放。</span>
          </span>
          <input
            type="checkbox"
            checked={cfg.sequenceRandom === true}
            onChange={(e) => props.onRandomChange(e.target.checked)}
          />
        </label>
        <div className="wp-note" style={{ marginTop: 12 }}>
          <span>
            <strong>壁纸操作：</strong>点击缩略图立即应用；删除要连点两次（第一次只是把 × 变成“确认”），文件会移到回收站。
          </span>
          <span>
            <strong>动态与程序的播放/动作/镜头控件浮在桌面底部中间</strong>，直接对着壁纸操作，不再占用设置界面。
          </span>
        </div>
      </section>
    </>
  );
}