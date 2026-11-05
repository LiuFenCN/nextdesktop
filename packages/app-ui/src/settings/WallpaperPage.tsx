import { convertFileSrc } from "@tauri-apps/api/core";
import type { SequenceLike } from "@nexdesk/shared";
import { CHECK_ROW, INTERVALS, type AppConfig } from "./types";

type VideoState = {
  isVideo: boolean;
  playing: boolean;
  muted: boolean;
  volume: number;
};

type VideoPatch = Partial<Pick<VideoState, "playing" | "muted" | "volume">>;

type Props = {
  cfg: AppConfig;
  busy: boolean;
  video: VideoState;
  onApplyNext: () => void;
  onShuffle: () => void;
  onImport: () => void;
  onIntervalChange: (sec: number) => void;
  onApplyIndex: (index: number) => void;
  onDeleteItem: (item: SequenceLike) => void;
  onRandomChange: (on: boolean) => void;
  onFillChange: (fill: string) => void;
  onPatchVideo: (patch: VideoPatch) => void;
};

export function WallpaperPage(props: Props) {
  const { cfg, video } = props;
  return (
    <section className="card">
      <h2>壁纸序列</h2>
      <div className="row">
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
          导入壁纸(移入目录)
        </button>
        <label className="field">
          自动切换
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
        </label>
        <span className="path">
          {cfg.sequence[cfg.currentIndex]
            ? `当前 [${cfg.currentIndex + 1}] ${cfg.sequence[cfg.currentIndex].name}`
            : "空"}
        </span>
      </div>
      <div className="row" style={{ marginTop: 8 }}>
        <label className="field">
          填充方式
          <select
            value={cfg.wallpaperFill}
            onChange={(e) => props.onFillChange(e.target.value)}
          >
            <option value="fill">填充(裁切铺满)</option>
            <option value="fit">适应(完整显示)</option>
            <option value="stretch">拉伸</option>
            <option value="center">居中</option>
            <option value="tile">平铺</option>
          </select>
        </label>
        <label className="field" style={CHECK_ROW}>
          <input
            type="checkbox"
            checked={cfg.sequenceRandom === true}
            onChange={(e) => props.onRandomChange(e.target.checked)}
          />
          随机顺序
        </label>
        <span className="hint">
          序列共 {cfg.sequence.length} 张 · 子目录里的壁纸已一并计入
        </span>
      </div>
      <div className="seq">
        {cfg.sequence.map((it, i) => (
          <div key={it.id} className={`seq-card ${i === cfg.currentIndex ? "on" : ""}`}>
            <button className="thumb-btn" onClick={() => props.onApplyIndex(i)} title={it.path}>
              {it.thumb ? (
                <img
                  className="thumb"
                  src={convertFileSrc(it.thumb)}
                  alt=""
                  loading="lazy"
                  decoding="async"
                />
              ) : (
                <div className="thumb video">
                  <span>{it.kind === "video" ? "VID" : "…"}</span>
                </div>
              )}
              <span className="thumb-name">{it.name}</span>
            </button>
            <button
              className="del"
              onClick={() => props.onDeleteItem(it)}
              title="移到回收站"
            >
              ×
            </button>
          </div>
        ))}
      </div>
      {video.isVideo && (
        <div className="row" style={{ alignItems: "center", marginTop: 10 }}>
          <button onClick={() => props.onPatchVideo({ playing: !video.playing })}>
            {video.playing ? "暂停视频" : "播放视频"}
          </button>
          <button onClick={() => props.onPatchVideo({ muted: !video.muted })}>
            {video.muted ? "取消静音" : "静音"}
          </button>
          <input
            type="range"
            min={0}
            max={100}
            value={video.volume}
            disabled={video.muted}
            onChange={(e) => props.onPatchVideo({ volume: Number(e.target.value) })}
            style={{ width: 130 }}
          />
          <span className="hint">
            {video.volume}%{video.muted ? "（当前静音）" : ""}
          </span>
        </div>
      )}
      <p className="hint">
        缩略图点击即应用；「导入」把文件移入已设目录；删除进回收站。自动切换由后台线程执行,主窗口隐藏也照常工作。
      </p>
    </section>
  );
}
