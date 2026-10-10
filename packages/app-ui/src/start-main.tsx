// NexDesk Start — 精灵盒子面板(酷呆式):打开即桌面的完整区块。
// 一个独立窗口:所有盒子的真实文件网格 + 创建入口 + 电源。
// 液态玻璃质感(窗口真透明,页面自绘半透明深色玻璃)。
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { FileIcon } from "./boxes-layer";
import "./glass.css";

void invoke("page_log", { msg: "module executed" }).catch(() => {});
window.onerror = (m, src2, line) => {
  void invoke("page_log", { msg: `onerror ${m} @${src2}:${line}` }).catch(() => {});
};
window.onunhandledrejection = (e) => {
  void invoke("page_log", { msg: `unhandledrejection ${e.reason}` }).catch(() => {});
};
import { createRoot } from "react-dom/client";
import { useEffect, useState } from "react";

type BoxEntry = {
  id: string;
  title: string;
  folder: string;
  accent: string;
  visible: boolean;
  tabs?: { title: string; folder: string }[];
};

type FileEntry = {
  name: string;
  path: string;
  isDir: boolean;
};

function openPath(path: string) {
  // Hide first, then launch — the menu must close instantly on click even
  // if the shell open is slow.
  void getCurrentWebviewWindow().hide();
  void invoke("shell_open", { path }).catch(() => undefined);
}

async function hideMenu() {
  await getCurrentWebviewWindow().hide();
}

function BoxPanel({ box, files }: { box: BoxEntry; files: FileEntry[] }) {
  const dot = /^#[0-9a-fA-F]{6}$/.test(box.accent) ? box.accent : "#9aa3ad";
  const labels =
    box.tabs && box.tabs.length > 0
      ? box.tabs
      : [{ title: box.title, folder: box.folder }];
  return (
    <div
      style={{
        borderRadius: 14,
        border: "1px solid rgba(255,255,255,.12)",
        background:
          "linear-gradient(160deg, rgba(255,255,255,.07) 0%, rgba(255,255,255,.02) 50%, rgba(0,0,0,.08) 100%)",
        boxShadow: "inset 0 1px 0 rgba(255,255,255,.10)",
        overflow: "hidden",
      }}
    >
      <div
        style={{
          display: "flex",
          alignItems: "center",
          gap: 8,
          padding: "10px 12px",
          background: `linear-gradient(180deg, ${dot}30, transparent)`,
          borderBottom: "1px solid rgba(255,255,255,.08)",
        }}
      >
        <span
          style={{
            width: 8,
            height: 8,
            borderRadius: 99,
            background: dot,
            boxShadow: `0 0 6px ${dot}`,
            flexShrink: 0,
          }}
        />
        <span
          style={{
            fontSize: 12.5,
            fontWeight: 600,
            color: "#f2f4f8",
            overflow: "hidden",
            textOverflow: "ellipsis",
            whiteSpace: "nowrap",
            flex: 1,
          }}
          title={box.folder}
        >
          {box.title}
        </span>
        <span style={{ fontSize: 10.5, opacity: 0.55 }}>{files.length} 项</span>
        <button
          className="sbtn"
          onClick={() => openPath(box.folder)}
          style={{ padding: "3px 9px", fontSize: 11 }}
        >
          打开
        </button>
      </div>
      {labels.length > 1 && (
        <div
          style={{
            display: "flex",
            gap: 4,
            flexWrap: "wrap",
            padding: "6px 10px 0",
          }}
        >
          {labels.map((t) => {
            const active = t.folder === box.folder;
            return (
              <button
                key={t.folder}
                className="sbtn"
                onClick={() => openPath(t.folder)}
                title={t.folder}
                style={{
                  padding: "2px 9px",
                  fontSize: 10.5,
                  opacity: active ? 1 : 0.6,
                  borderColor: active ? "rgba(255,255,255,.35)" : undefined,
                }}
              >
                {t.title}
              </button>
            );
          })}
        </div>
      )}
      <div
        style={{
          display: "grid",
          gridTemplateColumns: "repeat(auto-fill, minmax(64px, 1fr))",
          gap: 4,
          padding: 8,
          minHeight: 88,
        }}
      >
        {files.length === 0 && (
          <div
            style={{
              gridColumn: "1 / -1",
              padding: 14,
              fontSize: 11.5,
              opacity: 0.45,
              textAlign: "center",
            }}
          >
            空文件夹 — 从桌面或资源管理器拖入文件
          </div>
        )}
        {files.map((it) => (
          <button
            key={it.path}
            onClick={() => openPath(it.path)}
            title={it.path}
            style={{
              display: "flex",
              flexDirection: "column",
              alignItems: "center",
              gap: 5,
              padding: 6,
              borderRadius: 8,
              border: "1px solid transparent",
              background: "transparent",
              color: "#f2f4f8",
              cursor: "pointer",
              fontSize: 10.5,
            }}
            onMouseEnter={(e) => {
              e.currentTarget.style.background = "rgba(255,255,255,.08)";
            }}
            onMouseLeave={(e) => {
              e.currentTarget.style.background = "transparent";
            }}
          >
            <FileIcon name={it.name} isDir={it.isDir} path={it.path} size={30} />
            <span
              style={{
                width: "100%",
                overflow: "hidden",
                textOverflow: "ellipsis",
                whiteSpace: "nowrap",
                textAlign: "center",
                opacity: 0.9,
              }}
            >
              {it.name}
            </span>
          </button>
        ))}
      </div>
    </div>
  );
}

function StartMenu() {
  const [userName, setUserName] = useState("");
  const [boxes, setBoxes] = useState<BoxEntry[]>([]);
  const [boxFiles, setBoxFiles] = useState<Record<string, FileEntry[]>>({});
  const [tick, setTick] = useState(0);

  useEffect(() => {
    void (async () => {
      try {
        setUserName((await invoke("user_name")) as string);
      } catch {
        setUserName("");
      }
    })();
  }, []);

  useEffect(() => {
    const w = getCurrentWebviewWindow();
    const unlistenB = w.listen("boxes://changed", () => setTick((t) => t + 1));
    const unlistenS = w.listen("nexdesk://start-refresh", () => setTick((t) => t + 1));
    return () => {
      void unlistenB.then((fn) => fn());
      void unlistenS.then((fn) => fn());
    };
  }, []);

  useEffect(() => {
    void (async () => {
      try {
        const r = await invoke<{ boxes: BoxEntry[] }>("boxes_get");
        const list = (r.boxes || []).filter((b) => b.visible !== false);
        setBoxes(list);
        const next: Record<string, FileEntry[]> = {};
        for (const b of list) {
          if (!b.folder) continue;
          try {
            const fr = await invoke<{ items: FileEntry[] }>("folder_list", {
              path: b.folder,
            });
            next[b.id] = (fr.items || []).slice(0, 12);
          } catch {
            next[b.id] = [];
          }
        }
        setBoxFiles(next);
      } catch {
        setBoxes([]);
      }
    })();
  }, [tick]);

  // Escape closes from anywhere.
  useEffect(() => {
    const h = (e: KeyboardEvent) => {
      if (e.key === "Escape") void hideMenu();
    };
    window.addEventListener("keydown", h);
    return () => window.removeEventListener("keydown", h);
  }, []);

  const createQuick = async () => {
    try {
      const desktop = await invoke<string>("desktop_dir");
      const t = new Date();
      const name = `新盒子 ${String(t.getHours()).padStart(2, "0")}:${String(
        t.getMinutes(),
      ).padStart(2, "0")}:${String(t.getSeconds()).padStart(2, "0")}`;
      await invoke("folder_create", { parent: desktop, name });
      const file = await invoke<{ boxes: BoxEntry[] }>("boxes_get");
      const root = desktop.replace(/[\\/]+$/, "");
      const n = file.boxes.length;
      await invoke("boxes_save", {
        boxes: {
          boxes: [
            ...file.boxes,
            {
              id: `box-${Date.now()}`,
              title: name,
              folder: `${root}\\${name}`,
              x: 60 + ((n * 48) % 400),
              y: 80 + ((n * 40) % 200),
              w: 320,
              h: 220,
              layout: "icons",
              visible: true,
              sortBy: "name",
              sortAsc: true,
              collapsed: false,
              accent: "",
            },
          ],
          layerEnabled: true,
        },
      });
      setTick((t2) => t2 + 1);
    } catch {
      /* ignore */
    }
  };

  const createMapped = async () => {
    try {
      const { open } = await import("@tauri-apps/plugin-dialog");
      const dir = await open({ directory: true });
      if (typeof dir !== "string" || !dir) return;
      const file = await invoke<{ boxes: BoxEntry[] }>("boxes_get");
      const n = file.boxes.length;
      const title = dir.split(/[\\/]/).filter(Boolean).pop() || "新盒子";
      await invoke("boxes_save", {
        boxes: {
          boxes: [
            ...file.boxes,
            {
              id: `box-${Date.now()}`,
              title,
              folder: dir,
              x: 60 + ((n * 48) % 400),
              y: 80 + ((n * 40) % 200),
              w: 320,
              h: 220,
              layout: "icons",
              visible: true,
              sortBy: "name",
              sortAsc: true,
              collapsed: false,
              accent: "",
            },
          ],
          layerEnabled: true,
        },
      });
      setTick((t2) => t2 + 1);
    } catch {
      /* cancelled */
    }
  };

  const openSettings = async () => {
    try {
      await invoke("open_settings");
    } catch {
      /* ignore */
    }
  };

  const power = async (action: string) => {
    try {
      await invoke("power_action", { action });
    } catch {
      /* ignore */
    }
  };

  return (
    <div>
      <style>{`
        @keyframes startIn {
          from { opacity: 0; transform: translateY(26px) scale(.985); }
          to { opacity: 1; transform: translateY(0) scale(1); }
        }
        .sbtn {
          padding: 6px 12px;
          border-radius: 999px;
          border: 1px solid rgba(255,255,255,.12);
          background: rgba(255,255,255,.06);
          color: #f2f4f8;
          cursor: pointer;
          font-size: 12px;
        }
        .sbtn:hover { background: rgba(255,255,255,.12); }
      `}</style>
      <div
        style={{
          width: "100vw",
          height: "100vh",
          display: "flex",
          flexDirection: "column",
          color: "#f2f4f8",
          fontFamily: '"Segoe UI Variable", "Segoe UI", "Microsoft YaHei", sans-serif',
          userSelect: "none",
          overflow: "hidden",
          animation: "startIn .22s cubic-bezier(.2,.9,.3,1)",
          background:
            "linear-gradient(158deg, rgba(30,33,38,.68) 0%, rgba(20,22,26,.74) 46%, rgba(13,14,17,.80) 100%)",
          boxShadow: "inset 0 1px 0 rgba(255,255,255,.10)",
          borderLeft: "1px solid rgba(255,255,255,.08)",
          borderRight: "1px solid rgba(255,255,255,.08)",
        }}
      >
        {/* 标题行 */}
        <div
          style={{
            display: "flex",
            alignItems: "center",
            gap: 10,
            padding: "16px 20px 10px",
          }}
        >
          <span style={{ fontSize: 15, fontWeight: 650 }}>桌面盒子</span>
          <span style={{ fontSize: 11.5, opacity: 0.5 }}>
            桌面的完整区块 · 点击文件直接打开
          </span>
          <span style={{ flex: 1 }} />
          <button className="sbtn" onClick={() => void createQuick()}>
            ＋ 新建快捷盒子
          </button>
          <button className="sbtn" onClick={() => void createMapped()}>
            ＋ 创建映射盒子
          </button>
          <button className="sbtn" onClick={() => void openSettings()}>
            设置中心
          </button>
        </div>

        {/* 盒子网格(桌面完整区块) */}
        <div
          style={{
            flex: 1,
            overflowY: "auto",
            padding: "4px 18px 10px",
            display: "grid",
            gridTemplateColumns: "repeat(auto-fill, minmax(330px, 1fr))",
            gap: 10,
            alignContent: "start",
          }}
        >
          {boxes.map((b) => (
            <BoxPanel key={b.id} box={b} files={boxFiles[b.id] || []} />
          ))}
          {boxes.length === 0 && (
            <div
              style={{
                gridColumn: "1 / -1",
                padding: 40,
                fontSize: 13,
                opacity: 0.5,
                textAlign: "center",
              }}
            >
              还没有盒子 — 用上方按钮创建,或桌面空白处右键
            </div>
          )}
        </div>

        {/* 底栏:账户 + 电源 */}
        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            padding: "12px 20px",
            borderTop: "1px solid rgba(255,255,255,.09)",
            background: "rgba(255,255,255,.04)",
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: 12, fontSize: 13 }}>
            <div
              style={{
                width: 34,
                height: 34,
                borderRadius: "50%",
                background: "linear-gradient(135deg,#5a6472,#8a94a2)",
                display: "flex",
                alignItems: "center",
                justifyContent: "center",
                fontWeight: 600,
                boxShadow: "inset 0 1px 0 rgba(255,255,255,.4)",
              }}
            >
              {(userName || "U").charAt(0).toUpperCase()}
            </div>
            {userName || "用户"}
          </div>
          <div style={{ display: "flex", gap: 6 }}>
            {[
              { key: "lock", label: "锁定", act: "lock" },
              { key: "reboot", label: "重启", act: "reboot" },
              { key: "shutdown", label: "关机", act: "shutdown" },
            ].map((b) => (
              <button key={b.key} className="sbtn" onClick={() => void power(b.act)}>
                {b.label}
              </button>
            ))}
          </div>
        </div>
      </div>
    </div>
  );
}

createRoot(document.getElementById("root")!).render(<StartMenu />);
