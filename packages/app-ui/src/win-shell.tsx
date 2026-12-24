// The settings window's own chrome.
//
// The window is frameless and per-pixel transparent (see `ensure_settings`),
// so everything the OS used to draw lives here: the liquid-glass shell, the
// traffic lights, the drag region and the eight resize edges. The glass is the
// same material as the desktop boxes — `--glass-*` tokens plus the current
// wallpaper, blurred, painted *inside* the rounded rect (a sibling would paint
// square corners over the desktop, which is the notch the launchpad hit).
import { useEffect, useState } from "react";
import type React from "react";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";

/** Current wallpaper as an asset URL, or "" when it is not an image. */
export function useWallpaperUrl(): string {
  const [url, setUrl] = useState("");
  useEffect(() => {
    let alive = true;
    const read = async () => {
      try {
        const wp = await invoke<{ kind: string; path: string }>("wallpaper_current");
        const path = wp?.path || "";
        const isImage = /\.(jpe?g|png|webp|bmp|gif)$/i.test(path);
        if (alive) setUrl(isImage ? convertFileSrc(path) : "");
      } catch {
        if (alive) setUrl("");
      }
    };
    void read();
    const un = listen("wallpaper://changed", () => void read()).catch(() => undefined);
    return () => {
      alive = false;
      void un.then((f) => f?.()).catch(() => undefined);
    };
  }, []);
  return url;
}

const EDGES: Array<[string, string]> = [
  ["n", "North"],
  ["s", "South"],
  ["w", "West"],
  ["e", "East"],
  ["nw", "NorthWest"],
  ["ne", "NorthEast"],
  ["sw", "SouthWest"],
  ["se", "SouthEast"],
];

function TitleBar({ maxed }: { maxed: boolean }) {
  const win = getCurrentWebviewWindow();
  const run = (act: "close" | "min" | "max") => {
    if (act === "close") void win.close().catch(() => undefined);
    else if (act === "min") void win.minimize().catch(() => undefined);
    else void win.toggleMaximize().catch(() => undefined);
  };
  // macOS-style traffic lights on the left, title centred — Apple System
  // Settings language. Glyphs stay hidden until the group is hovered.
  return (
    <div className="tb" data-tauri-drag-region>
      <div className="tb-captions" data-tauri-drag-region>
        <button
          type="button"
          className="cp cp-close"
          title="关闭"
          aria-label="关闭"
          onClick={(e) => {
            e.stopPropagation();
            run("close");
          }}
        >
          <svg width="7" height="7" viewBox="0 0 8 8" aria-hidden="true">
            <path d="M1.5 1.5l5 5M6.5 1.5l-5 5" stroke="currentColor" strokeWidth="1.2" strokeLinecap="round" />
          </svg>
        </button>
        <button
          type="button"
          className="cp cp-min"
          title="最小化"
          aria-label="最小化"
          onClick={(e) => {
            e.stopPropagation();
            run("min");
          }}
        >
          <svg width="7" height="7" viewBox="0 0 8 8" aria-hidden="true">
            <path d="M1.5 4h5" stroke="currentColor" strokeWidth="1.2" strokeLinecap="round" />
          </svg>
        </button>
        <button
          type="button"
          className="cp cp-max"
          title={maxed ? "还原" : "最大化"}
          aria-label={maxed ? "还原" : "最大化"}
          onClick={(e) => {
            e.stopPropagation();
            run("max");
          }}
        >
          <svg width="7" height="7" viewBox="0 0 8 8" aria-hidden="true">
            {maxed ? (
              <path d="M2 4.5h3.5V2M6 3.5H2.5V6" fill="none" stroke="currentColor" strokeWidth="1.1" strokeLinejoin="round" />
            ) : (
              <path d="M1.8 4.2h4.4M4 1.8v4.4" stroke="currentColor" strokeWidth="1.2" strokeLinecap="round" />
            )}
          </svg>
        </button>
      </div>
      <div className="tb-title" data-tauri-drag-region>
        NextDesktop 设置
      </div>
    </div>
  );
}

export function WindowShell({ children }: { children: React.ReactNode }) {
  const url = useWallpaperUrl();
  const [maxed, setMaxed] = useState(false);
  const win = getCurrentWebviewWindow();

  useEffect(() => {
    const read = () => void win.isMaximized().then(setMaxed).catch(() => undefined);
    read();
    let un: (() => void) | undefined;
    void win.onResized(read).then((f) => {
      un = f;
    });
    return () => un?.();
  }, [win]);

  return (
    <div className={maxed ? "nx-win maxed" : "nx-win"}>
      <div
        className="nx-win__backdrop"
        aria-hidden="true"
        style={url ? { backgroundImage: `url("${url}")` } : undefined}
      />
      <div className="nx-win__tint" aria-hidden="true" />
      <TitleBar maxed={maxed} />
      <div className="nx-win__body">{children}</div>
      {EDGES.map(([cls, dir]) => (
        <div
          key={cls}
          className={`rz rz-${cls}`}
          onPointerDown={(e) => {
            e.preventDefault();
            // The frameless window has no non-client area to grab, so the page
            // hands the drag back to the OS resize loop.
            void win
              .startResizeDragging(dir as Parameters<typeof win.startResizeDragging>[0])
              .catch(() => undefined);
          }}
        />
      ))}
    </div>
  );
}
