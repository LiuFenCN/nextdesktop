// Launcher widget — Rainmeter's "shortcuts" / GameHUB idea, simplified to a
// tile grid of real file paths. Icons are glyphed by extension because the
// layer must not block on a shell icon extraction per tile.
import { invoke } from "@tauri-apps/api/core";
import type { BodyProps } from "./Panel";

type Item = { label: string; path: string };

function extOf(p: string): string {
  const i = p.lastIndexOf(".");
  return i >= 0 ? p.slice(i + 1).toLowerCase() : "";
}

function glyphOf(p: string): string {
  const e = extOf(p);
  if (["png", "jpg", "jpeg", "webp", "gif", "bmp", "svg"].includes(e)) return "🖼";
  if (["mp4", "mkv", "mov", "webm", "avi"].includes(e)) return "🎬";
  if (["mp3", "wav", "flac", "ogg", "m4a"].includes(e)) return "🎵";
  if (e === "exe" || e === "lnk" || e === "msi") return "⚙";
  if (["pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt", "md"].includes(e)) return "📄";
  if (["zip", "7z", "rar", "tar", "gz", "iso"].includes(e)) return "🗜";
  return "▣";
}

function nameOf(p: string): string {
  const base = p.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || p;
  return base.replace(/\.[^.]+$/, "");
}

export function LauncherWidget({ widget, onOptions }: BodyProps) {
  const items: Item[] = Array.isArray(widget.options.items)
    ? (widget.options.items as Item[]).filter((i) => i && typeof i.path === "string")
    : [];

  const add = async () => {
    try {
      const { open } = await import("@tauri-apps/plugin-dialog");
      const picked = await open({ multiple: true, title: "选择要放进启动器的文件" });
      if (!picked) return;
      const list = Array.isArray(picked) ? picked : [picked];
      const next = [
        ...items,
        ...list.map((p) => ({ label: nameOf(String(p)), path: String(p) })),
      ];
      onOptions({ items: next });
    } catch {
      /* cancelled */
    }
  };

  const remove = (path: string) => {
    onOptions({ items: items.filter((i) => i.path !== path) });
  };

  const launch = (path: string) => {
    void invoke("shell_open", { path }).catch(() => undefined);
  };

  return (
    <div className="nw-launch">
      <div className="nw-launch-grid">
        {items.map((it) => (
          <div key={it.path} className="nw-tile-wrap">
            <button
              className="nw-tile"
              data-no-drag
              title={it.path}
              onClick={() => launch(it.path)}
            >
              <span className="nw-tile-glyph">{glyphOf(it.path)}</span>
              <span className="nw-tile-label">{it.label || nameOf(it.path)}</span>
            </button>
            <button
              className="nw-tile-remove"
              data-no-drag
              title="移出启动器"
              onClick={() => remove(it.path)}
            >
              ×
            </button>
          </div>
        ))}
        <button className="nw-tile nw-tile-add" data-no-drag onClick={() => void add()}>
          <span className="nw-tile-glyph">＋</span>
          <span className="nw-tile-label">添加</span>
        </button>
      </div>
      {items.length === 0 ? <div className="nw-launch-hint">点「添加」挑文件或程序</div> : null}
    </div>
  );
}
