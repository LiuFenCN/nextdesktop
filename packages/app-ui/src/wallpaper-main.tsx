import { createRoot } from "react-dom/client";
import { useEffect, useMemo, useRef, useState } from "react";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  DEFAULT_FX_CONFIG,
  scaleOccludersToCss,
  startFxLoop,
  type FxConfig,
  type OccluderRect,
} from "@nexdesk/shared";
import { BoxesLayer } from "./boxes-layer";
import "./glass.css";

type WallpaperPayload = {
  kind: "none" | "image" | "video" | "web" | "gradient" | "system_image" | "color";
  path: string;
};

/** WebView cannot load raw file:// — use Tauri asset protocol. */
function toDisplaySrc(path: string): string {
  if (!path) return "";
  if (
    path.startsWith("http://") ||
    path.startsWith("https://") ||
    path.startsWith("asset:") ||
    path.startsWith("http://asset.localhost") ||
    path.startsWith("https://asset.localhost")
  ) {
    return path;
  }
  try {
    return convertFileSrc(path);
  } catch {
    return path;
  }
}

function WallpaperView() {
  // WebView pages render inside an 8px body margin by default — that margin
  // is exactly the "gap around the wallpaper" users reported. Kill it.
  useEffect(() => {
    document.documentElement.style.margin = "0";
    document.body.style.margin = "0";
    document.body.style.overflow = "hidden";
  }, []);
  // "none" until wallpaper_current answers: the previous "gradient" default drew
  // a full-screen blue wash over the user's real desktop for as long as the call
  // took — and forever if it failed.
  const [payload, setPayload] = useState<WallpaperPayload>({
    kind: "none",
    path: "",
  });
  const [imgError, setImgError] = useState<string>("");
  const [lightWallpaper, setLightWallpaper] = useState(false);
  const [fxInfo, setFxInfo] = useState("fx: boot");
  const [layerEnabled, setLayerEnabled] = useState(false);
  const fxConfigRef = useRef<FxConfig>(DEFAULT_FX_CONFIG);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const [videoCtrl, setVideoCtrl] = useState({
    playing: true,
    muted: true,
    volume: 100,
  });
  const [videoFrozen, setVideoFrozen] = useState(false);

  const mediaSrc = useMemo(() => toDisplaySrc(payload.path), [payload.path]);

  useEffect(() => {
    void invoke<WallpaperPayload>("wallpaper_current")
      .then(setPayload)
      .catch(() => undefined);
    void invoke<{ playing: boolean; muted: boolean; volume: number }>(
      "wallpaper_video_get",
    )
      .then(setVideoCtrl)
      .catch(() => undefined);
    void invoke<FxConfig>("fx_get_config")
      .then((c) => {
        fxConfigRef.current = { ...DEFAULT_FX_CONFIG, ...c };
      })
      .catch(() => undefined);
    void invoke<{ layerEnabled?: boolean }>("boxes_get")
      .then((r) => {
        void invoke("page_log", {
          msg: `[wallpaper-page] boxes_get layer=${r.layerEnabled}`,
        }).catch(() => {});
        setLayerEnabled(r.layerEnabled === true);
      })
      .catch((e) => {
        void invoke("page_log", {
          msg: `[wallpaper-page] boxes_get FAILED: ${String(e).slice(0, 120)}`,
        }).catch(() => {});
      });

    const unWp = listen<WallpaperPayload>("wallpaper://changed", (e) => {
      setPayload(e.payload);
      setImgError("");
    });
    const unFx = listen<FxConfig>("fx://config", (e) => {
      fxConfigRef.current = { ...DEFAULT_FX_CONFIG, ...e.payload };
    });
    const unBoxes = listen<{ layerEnabled?: boolean }>("boxes://state", (e) => {
      setLayerEnabled(e.payload.layerEnabled === true);
    });
    const unVideo = listen<{ playing: boolean; muted: boolean; volume: number }>(
      "wallpaper://video",
      (e) => setVideoCtrl(e.payload),
    );
    const unSuspend = listen<{ suspended: boolean }>("panel://suspend", (e) =>
      setVideoFrozen(e.payload?.suspended === true),
    );

    return () => {
      void unWp.then((f) => f());
      void unFx.then((f) => f());
      void unBoxes.then((f) => f());
      void unVideo.then((f) => f());
      void unSuspend.then((f) => f());
    };
  }, []);

  // Playback is driven from Rust so the panel, a reload of this webview and a
  // wallpaper switch all agree. `videoFrozen` is the auto-suspend signal: a
  // decoding video costs the most power of anything here, and pausing it must
  // not overwrite the user's own pause choice.
  useEffect(() => {
    const el = videoRef.current;
    if (!el || payload.kind !== "video") return;
    el.muted = videoCtrl.muted;
    el.volume = Math.min(1, Math.max(0, videoCtrl.volume / 100));
    if (videoCtrl.playing && !videoFrozen) {
      void el.play().catch(() => undefined);
    } else {
      el.pause();
    }
  }, [payload.kind, payload.path, videoCtrl, videoFrozen]);

  // Sample wallpaper luminance — boxes flip to light glass on bright images.
  useEffect(() => {
    if (payload.kind === "image" || payload.kind === "system_image") {
      // Transparent mode — the OS shows the wallpaper, nothing to sample.
      setLightWallpaper(false);
      return;
    }
    if (!mediaSrc) return;
    const img = new Image();
    img.crossOrigin = "anonymous";
    img.onload = () => {
      try {
        const c = document.createElement("canvas");
        c.width = 32;
        c.height = 32;
        const g = c.getContext("2d");
        if (!g) return;
        g.drawImage(img, 0, 0, 32, 32);
        const d = g.getImageData(0, 0, 32, 32).data;
        let lum = 0;
        for (let i = 0; i < d.length; i += 4) {
          lum += 0.2126 * d[i] + 0.7152 * d[i + 1] + 0.0722 * d[i + 2];
        }
        setLightWallpaper(lum / (32 * 32 * 255) > 0.62);
      } catch {
        /* tainted canvas — keep dark glass */
      }
    };
    img.src = mediaSrc;
  }, [mediaSrc, payload.kind]);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    return startFxLoop(canvas, () => fxConfigRef.current, {
      onDebugInfo: (info) =>
        setFxInfo(`${info} · 拉取${window.__occState ?? "…"}`),
    });
  }, []);

  // Report the WebView viewport to Rust — it joins the seam diagnostic line
  // (window rect vs viewport exposes WebView2 content-area lag).
  useEffect(() => {
    const report = () => {
      void invoke("wallpaper_report_viewport", {
        w: window.innerWidth,
        h: window.innerHeight,
        dpr: window.devicePixelRatio || 1,
      }).catch(() => undefined);
    };
    report();
    window.addEventListener("resize", report);
    return () => window.removeEventListener("resize", report);
  }, []);

  // Immersive mode needs window rectangles (window edges splash / drip /
  // puddle around open apps). Poll best-effort; desktop windows move often.
  useEffect(() => {
    let stopped = false;
    const pull = async () => {
      try {
        const r = await invoke<{
          rects: OccluderRect[];
          taskbarHeight: number;
        }>("weather_occluders");
        if (stopped) return;
        const scaled = scaleOccludersToCss(
          r.rects || [],
          window.innerWidth,
          window.innerHeight,
          r.taskbarHeight,
        );
        // Desktop boxes are solid panels on the wallpaper — rain digs them
        // out too and splashes on their top edges.
        const boxOccluders = (window.__nexdeskBoxRects || []).map((b) => ({
          x: b.x,
          y: b.y,
          w: b.w,
          h: b.h,
          kind: "box" as const,
          topEdges: [{ x1: b.x, x2: b.x + b.w }],
          bottomEdges: [{ x1: b.x, x2: b.x + b.w }],
        }));
        fxConfigRef.current = {
          ...fxConfigRef.current,
          occluders: [...scaled.occluders, ...boxOccluders],
          taskbarHeight: scaled.taskbarHeight,
        };
        window.__occState = `ok:${scaled.occluders.length}+${boxOccluders.length}`;
      } catch (e) {
        window.__occState = `err:${String(e).slice(0, 60)}`;
        /* occluders are best-effort */
      }
    };
    void pull();
    // Fast follow: window/box rects feed the immersive splash — refresh at
    // 500ms while an immersive effect is actually running, idle otherwise.
    const t = window.setInterval(() => {
      const c = fxConfigRef.current;
      if (c.overlayMode !== "immersive" || c.preset === "clear" || c.paused) return;
      void pull();
    }, 500);
    return () => {
      stopped = true;
      window.clearInterval(t);
    };
  }, []);

  return (
    <div
      style={{
        position: "relative",
        width: "100%",
        height: "100%",
        overflow: "hidden",
        background: "transparent",
      }}
    >
      {/* Non-occluding mode: for image wallpapers the OS desktop (SPI) is the
          visible background — desktop icons stay interactive. The engine only
          draws the transparent FX canvas and the boxes. Gradient/color/video
          still render here (they can't be expressed via SPI). */}
      {payload.kind === "none" ||
      payload.kind === "image" ||
      payload.kind === "system_image" ? null : payload.kind === "color" ? (
        // Seam-detection solid fill — edges turning red proves full coverage.
        <div
          style={{
            position: "absolute",
            inset: 0,
            background: payload.path || "#ff2d2d",
          }}
        />
      ) : payload.kind === "video" && mediaSrc ? (
        <video
          ref={videoRef}
          src={mediaSrc}
          autoPlay
          loop
          muted
          playsInline
          style={{
            position: "absolute",
            inset: 0,
            width: "100%",
            height: "100%",
            objectFit: "cover",
            transition: "opacity 0.25s ease",
          }}
        />
      ) : (
        <div
          style={{
            position: "absolute",
            inset: 0,
            background:
              "linear-gradient(145deg, #132033 0%, #1f3350 42%, #4b6d96 78%, #8aa0b8 100%)",
          }}
        />
      )}

      <canvas
        ref={canvasRef}
        style={{
          position: "absolute",
          inset: 0,
          width: "100%",
          height: "100%",
          pointerEvents: "none",
        }}
      />

      <BoxesLayer enabled={layerEnabled} light={lightWallpaper} />

      {/* 左上角常驻调试条换成「只在失败时出现」的错误条：fps/preset/遮挡物这些
          数字现在由 `--selftest` 和 %TEMP%\nexdesk-boxes-debug.log 提供，桌面上
          不该长期挂着开发读数；但壁纸加载失败必须让用户看见。 */}
      {imgError ? (
        <div
          role="status"
          style={{
            position: "absolute",
            left: 12,
            top: 12,
            maxWidth: "70%",
            padding: "6px 10px",
            borderRadius: 8,
            background: "rgba(60,0,0,0.62)",
            color: "#ffd9d9",
            font: "12px/1.4 ui-monospace, Consolas, monospace",
            pointerEvents: "none",
            zIndex: 2,
          }}
        >
          壁纸加载失败：{imgError}
          <div style={{ opacity: 0.75 }}>{fxInfo}</div>
        </div>
      ) : null}
    </div>
  );
}

// Frontend crashes used to be invisible (React unmounts the whole tree and
// the page's #000 body shows through as a "black wallpaper"). Surface them
// in the Rust debug log like the start page does.
window.onerror = (m, src, line) => {
  void invoke("page_log", { msg: `[wallpaper-page] onerror ${m} @${src}:${line}` }).catch(
    () => {},
  );
};

createRoot(document.getElementById("root")!).render(<WallpaperView />);

declare global {
  interface Window {
    __occState?: string;
  }
}
