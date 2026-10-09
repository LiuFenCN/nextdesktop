import { createRoot } from "react-dom/client";
import { useCallback, useEffect, useState } from "react";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

type Box = {
  id: string;
  title: string;
  folder: string;
  x: number;
  y: number;
  w: number;
  h: number;
  layout: string;
  visible: boolean;
};
type FileItem = { name: string; path: string; isDir: boolean };

function BoxesDesktop() {
  const [boxes, setBoxes] = useState<Box[]>([]);
  const [files, setFiles] = useState<Record<string, FileItem[]>>({});
  const [dragId, setDragId] = useState<string | null>(null);

  // WebView2 transparent windows are opaque white — force a dark surface.
  useEffect(() => {
    document.documentElement.style.background = "#0e141c";
    document.body.style.background = "#0e141c";
    document.body.style.margin = "0";
    document.body.style.color = "#e8eef7";
  }, []);

  const refresh = useCallback(async () => {
    const r = await invoke<{ boxes: Box[] }>("boxes_get");
    const list = (r.boxes || []).filter((b) => b.visible !== false);
    setBoxes(list);
    for (const b of list) {
      if (!b.folder) continue;
      void invoke<{ items: FileItem[] }>("folder_list", { path: b.folder })
        .then((fr) => {
          setFiles((prev) => ({
            ...prev,
            [b.id]: (fr.items || []).slice(0, 24),
          }));
        })
        .catch(() => undefined);
    }
  }, []);

  useEffect(() => {
    void refresh();
    const un = listen("boxes://changed", () => void refresh());
    return () => {
      void un.then((f) => f());
    };
  }, [refresh]);

  const onMove = (id: string, x: number, y: number) => {
    setBoxes((bs) =>
      bs.map((b) =>
        b.id === id
          ? {
              ...b,
              x: Math.max(0, x),
              y: Math.max(0, y),
            }
          : b,
      ),
    );
    const next = boxes.map((b) =>
      b.id === id ? { ...b, x: Math.max(0, x), y: Math.max(0, y) } : b,
    );
    void invoke("boxes_save", { boxes: { boxes: next } });
  };

  return (
    <div style={{ position: "relative", width: "100%", height: "100%" }}>
      {boxes.map((b) => (
        <div
          key={b.id}
          style={{
            position: "absolute",
            left: b.x,
            top: b.y,
            width: b.w,
            height: b.h,
            borderRadius: 14,
            background:
              "linear-gradient(150deg, rgba(255,255,255,0.12) 0%, rgba(22,30,46,0.40) 45%, rgba(10,16,26,0.50) 100%)",
            border: "1px solid rgba(255,255,255,0.22)",
            backdropFilter: "blur(10px)",
            overflow: "hidden",
            boxShadow:
              "inset 0 1px 0 rgba(255,255,255,0.28), 0 8px 28px rgba(0,0,0,0.35)",
            cursor: "default",
            userSelect: "none",
          }}
        >
          <div
            onPointerDown={(e) => {
              const sx = e.clientX - b.x;
              const sy = e.clientY - b.y;
              setDragId(b.id);
              const mv = (ev: PointerEvent) => {
                onMove(b.id, ev.clientX - sx, ev.clientY - sy);
              };
              const up = () => {
                setDragId(null);
                window.removeEventListener("pointermove", mv);
                window.removeEventListener("pointerup", up);
              };
              window.addEventListener("pointermove", mv);
              window.addEventListener("pointerup", up);
            }}
            style={{
              height: 32,
              display: "flex",
              alignItems: "center",
              padding: "0 12px",
              fontSize: 13,
              fontWeight: 600,
              background: "rgba(255,255,255,0.08)",
              cursor: "grab",
            }}
          >
            {b.title}
            <span style={{ marginLeft: "auto", opacity: 0.6, fontSize: 11 }}>
              {b.folder.split(/[\\/]/).pop()}
            </span>
          </div>
          <div
            style={{
              display: "flex",
              flexWrap: "wrap",
              gap: 8,
              padding: 10,
              overflow: "auto",
              maxHeight: b.h - 40,
            }}
          >
            {(files[b.id] || []).length === 0 && (
              <div style={{ padding: 12, fontSize: 12, opacity: 0.55 }}>
                {b.folder ? "文件夹为空或无法读取" : "未绑定文件夹"}
              </div>
            )}
            {(files[b.id] || []).map((f) => (
              <div
                key={f.path}
                style={{
                  width: 72,
                  textAlign: "center",
                  fontSize: 10,
                }}
                title={f.path}
              >
                {f.isDir ? (
                  <div style={{ fontSize: 28 }}>📁</div>
                ) : /\.(png|jpe?g|webp|gif|bmp)$/i.test(f.name) ? (
                  <img
                    src={convertFileSrc(f.path)}
                    alt=""
                    style={{
                      width: 64,
                      height: 40,
                      objectFit: "cover",
                      borderRadius: 6,
                      display: "block",
                      margin: "0 auto",
                    }}
                  />
                ) : (
                  <div style={{ fontSize: 28 }}>📄</div>
                )}
                <div
                  style={{
                    overflow: "hidden",
                    textOverflow: "ellipsis",
                    whiteSpace: "nowrap",
                    opacity: 0.9,
                  }}
                >
                  {f.name}
                </div>
              </div>
            ))}
          </div>
        </div>
      ))}
      {boxes.length === 0 && (
        <div
          style={{
            position: "absolute",
            inset: 0,
            display: "flex",
            alignItems: "center",
            justifyContent: "center",
            color: "rgba(255,255,255,0.35)",
            fontSize: 14,
          }}
        >
          在 NexDesk 主界面 →「桌面盒子」中添加盒子
        </div>
      )}
    </div>
  );
}

createRoot(document.getElementById("root")!).render(<BoxesDesktop />);
