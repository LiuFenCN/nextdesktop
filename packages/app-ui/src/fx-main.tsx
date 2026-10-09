import { createRoot } from "react-dom/client";
import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  DEFAULT_FX_CONFIG,
  scaleOccludersToCss,
  startFxLoop,
  type FxConfig,
  type OccluderRect,
} from "@nexdesk/shared";

type OccludersPayload = {
  rects: OccluderRect[];
  taskbarHeight: number;
};

function FxCanvas() {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const configRef = useRef<FxConfig>(DEFAULT_FX_CONFIG);
  const [info, setInfo] = useState("fx window boot");

  useEffect(() => {
    void invoke<FxConfig>("fx_get_config")
      .then((c) => {
        configRef.current = { ...DEFAULT_FX_CONFIG, ...c };
      })
      .catch(() => undefined);

    const un = listen<FxConfig>("fx://config", (e) => {
      configRef.current = { ...DEFAULT_FX_CONFIG, ...e.payload };
    });

    const poll = window.setInterval(() => {
      if (configRef.current.overlayMode !== "immersive") {
        configRef.current = { ...configRef.current, occluders: [] };
        return;
      }
      void invoke<OccludersPayload>("weather_occluders")
        .then((o) => {
          const cssW = window.innerWidth || 1;
          const scaled = scaleOccludersToCss(
            o.rects ?? [],
            cssW,
            window.innerHeight || 1,
          );
          const scale = cssW / Math.max(1, scaled.physW);
          const tb = o.taskbarHeight
            ? Math.max(24, Math.min(80, o.taskbarHeight * scale))
            : scaled.taskbarHeight;
          configRef.current = {
            ...configRef.current,
            occluders: scaled.occluders,
            taskbarHeight: tb,
          };
        })
        .catch(() => undefined);
    }, 400);

    return () => {
      void un.then((f) => f());
      window.clearInterval(poll);
    };
  }, []);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    return startFxLoop(canvas, () => configRef.current, {
      onDebugInfo: setInfo,
    });
  }, []);

  return (
    <div
      style={{
        width: "100%",
        height: "100%",
        background: "transparent",
        position: "relative",
      }}
    >
      <canvas ref={canvasRef} />
      <div
        style={{
          position: "absolute",
          right: 10,
          top: 10,
          padding: "4px 8px",
          borderRadius: 6,
          background: "rgba(20, 40, 70, 0.35)",
          color: "rgba(220,235,255,0.85)",
          font: "11px ui-monospace, Consolas, monospace",
          pointerEvents: "none",
        }}
      >
        {info}
      </div>
    </div>
  );
}

createRoot(document.getElementById("root")!).render(<FxCanvas />);
