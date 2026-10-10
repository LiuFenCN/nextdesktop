import { createRoot } from "react-dom/client";
import { useCallback, useEffect, useState } from "react";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { BoxesManager } from "./boxes-manager";
import { ZoneEditor } from "./zone-editor";
import "./glass.css";

type FileItem = { name: string; path: string; isDir: boolean };

const VIDEO_EXT = /\.(mp4|webm|mov|mkv)$/i;
const IMAGE_EXT = /\.(png|jpe?g|gif|webp|bmp|avif|ico)$/i;
/// 只有这两类能当壁纸；文件页是通用浏览器，其余类型必须交给系统默认程序。
const WALLPAPER_EXT = /\.(mp4|webm|mov|mkv|png|jpe?g|gif|webp|bmp|avif|ico)$/i;

function glyph(it: FileItem): string {
  if (it.isDir) return "📁";
  if (VIDEO_EXT.test(it.name)) return "🎞️";
  if (IMAGE_EXT.test(it.name)) return "🖼️";
  return "📄";
}

function Panel() {
  const [tab, setTab] = useState<"files" | "boxes" | "zones">("files");
  const [dir, setDir] = useState("");
  const [items, setItems] = useState<FileItem[]>([]);
  const [msg, setMsg] = useState(
    "Ctrl+Alt+F 呼出 · 左下角热角也可 · Ctrl+Alt+D 或双击桌面空白切换图标",
  );
  // Zones are baked onto whatever is applied right now, and the pre-bake
  // snapshot stores a path, not bytes — so read it when the tab opens, not at
  // mount: the user may have applied a different wallpaper from this panel.
  const [wallpaperPath, setWallpaperPath] = useState("");

  const loadFiles = useCallback(async (d: string) => {
    try {
      const r = await invoke<{ items: FileItem[] }>("folder_list", { path: d });
      setItems(r.items || []);
      setDir(d);
      setMsg(`${d} · ${r.items?.length ?? 0} 项`);
    } catch (e) {
      setMsg(String(e));
    }
  }, []);

  useEffect(() => {
    // Resolve the user's real desktop at mount — never assume a fixed path.
    invoke<string>("desktop_dir")
      .then((d) => {
        setDir(d);
        void loadFiles(d);
      })
      .catch((e) => setMsg(`获取桌面目录失败：${String(e)}`));
    const un = listen("desktop://icons", (e) => {
      const p = e.payload as { hidden: boolean };
      setMsg(p.hidden ? "桌面图标已隐藏" : "桌面图标已显示");
    });
    return () => {
      void un.then((f) => f());
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const openZones = async () => {
    try {
      const v = await invoke<{ kind?: string; path?: string }>("wallpaper_current");
      setWallpaperPath(v.path || "");
      setMsg(
        v.path
          ? `分区将烘焙到当前壁纸：${v.path}`
          : "当前没有图片壁纸（视频/渐变）：烘焙前不会生成快照，一键还原将无内容可用"
      );
    } catch (e) {
      setWallpaperPath("");
      setMsg(`读取当前壁纸失败：${String(e)}`);
    }
    setTab("zones");
  };

  const openItem = async (it: FileItem) => {
    if (it.isDir) {
      await loadFiles(it.path);
      return;
    }
    try {
      if (!WALLPAPER_EXT.test(it.name)) {
        // 之前这里对所有文件一律 wallpaper_apply：点一个 PDF 会去「设壁纸」并失败。
        await invoke("shell_open", { path: it.path });
        setMsg(`已打开：${it.name}`);
        return;
      }
      await invoke("wallpaper_apply", {
        request: {
          kind: VIDEO_EXT.test(it.name) ? "video" : "image",
          path: it.path,
        },
      });
      setMsg(`已应用壁纸：${it.name}`);
    } catch (e) {
      setMsg(String(e));
    }
  };

  return (
    <div
      style={{
        margin: 8,
        borderRadius: 14,
        overflow: "hidden",
        background: "rgba(14,20,30,0.92)",
        border: "1px solid rgba(255,255,255,0.12)",
        color: "#e8eef7",
        fontFamily:
          '"Segoe UI","PingFang SC","Microsoft YaHei",system-ui,sans-serif',
        height: "calc(100% - 16px)",
        display: "flex",
        flexDirection: "column",
      }}
    >
      {/* The window has no title bar, so this row is what the user grabs. */}
      <div
        data-tauri-drag-region
        style={{
          padding: "10px 12px",
          display: "flex",
          gap: 8,
          alignItems: "center",
          borderBottom: "1px solid rgba(255,255,255,0.08)",
        }}
      >
        <strong style={{ fontSize: 13 }}>NexDesk</strong>
        <button
          onClick={() => setTab("files")}
          style={tabBtn(tab === "files")}
        >
          文件
        </button>
        <button
          onClick={() => setTab("boxes")}
          style={tabBtn(tab === "boxes")}
        >
          盒子
        </button>
        <button onClick={openZones} style={tabBtn(tab === "zones")}>
          分区
        </button>
        <button
          onClick={() =>
            invoke("desktop_icons_toggle")
              .then(() => setMsg("已切换桌面图标"))
              .catch((e) => setMsg(`切换桌面图标失败：${String(e)}`))
          }
          style={tabBtn(false)}
        >
          隐藏/显示图标
        </button>
        <button
          onClick={() => invoke("hide_panel_window")}
          style={tabBtn(false)}
        >
          收起
        </button>
      </div>
      <div style={{ padding: "6px 12px", fontSize: 11, opacity: 0.75 }}>
        {msg}
      </div>

      {tab === "files" ? (
        <>
          <div style={{ padding: "0 12px 8px", display: "flex", gap: 8 }}>
            <button
              style={tabBtn(false)}
              onClick={async () => {
                const d = await open({ directory: true });
                if (typeof d === "string") await loadFiles(d);
              }}
            >
              选择目录…
            </button>
            <button style={tabBtn(false)} onClick={() => loadFiles(dir)}>
              刷新
            </button>
            <button
              style={tabBtn(false)}
              onClick={async () => {
                const d = await invoke<string>("public_desktop_dir");
                await loadFiles(d);
              }}
            >
              公共桌面
            </button>
          </div>
          <div
            style={{
              flex: 1,
              overflow: "auto",
              display: "grid",
              gridTemplateColumns: "repeat(auto-fill,minmax(88px,1fr))",
              gap: 8,
              padding: "0 12px 12px",
            }}
          >
            {items.map((it) => (
              <button
                key={it.path}
                onClick={() => openItem(it)}
                style={{
                  border: "1px solid rgba(255,255,255,0.1)",
                  borderRadius: 10,
                  background: "rgba(255,255,255,0.04)",
                  color: "inherit",
                  padding: 8,
                  cursor: "pointer",
                  textAlign: "left",
                }}
              >
                <div
                  style={{
                    height: 36,
                    display: "flex",
                    alignItems: "center",
                    justifyContent: "center",
                    fontSize: 20,
                  }}
                >
                  {glyph(it)}
                </div>
                <div
                  style={{
                    fontSize: 10,
                    opacity: 0.85,
                    overflow: "hidden",
                    textOverflow: "ellipsis",
                    whiteSpace: "nowrap",
                  }}
                >
                  {it.name}
                </div>
              </button>
            ))}
          </div>
        </>
      ) : tab === "boxes" ? (
        <div style={{ padding: 12, flex: 1, overflow: "auto" }}>
          <BoxesManager onLog={setMsg} />
        </div>
      ) : (
        <div style={{ flex: 1, minHeight: 0, overflow: "auto" }}>
          <ZoneEditor wallpaperPath={wallpaperPath} onLog={setMsg} />
        </div>
      )}
    </div>
  );
}

function tabBtn(active: boolean): React.CSSProperties {
  return {
    border: active
      ? "1px solid #3b7af0"
      : "1px solid rgba(255,255,255,0.12)",
    background: active ? "rgba(59,122,240,0.35)" : "rgba(255,255,255,0.06)",
    color: "#e8eef7",
    borderRadius: 8,
    padding: "5px 10px",
    cursor: "pointer",
    fontSize: 12,
  };
}

createRoot(document.getElementById("root")!).render(<Panel />);
