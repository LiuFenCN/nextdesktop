import { useEffect, useState } from "react";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { extOf, fileEmoji, type FileItem } from "./model";

const iconUrlCache = new Map<string, string>();
/** Extensions whose shell call failed — no cache entry, so this stops every
 *  remount from re-asking for an icon that will never come. */
const iconDead = new Set<string>();
/** Rows sharing an extension used to fire one `icon_for_lnk` each: 300 .docx
 *  files meant 300 identical IPCs on first paint. In-flight calls are shared. */
const iconInflight = new Map<string, Promise<string>>();

/** Shortcuts and executables carry their own icon, so two `.lnk` files must
 *  never share a cache slot. Documents still cache by extension (300 `.docx`
 *  rows = one shell call), which is the whole point of the key. */
function iconKey(name: string, isDir: boolean, path: string): string {
  if (isDir) return "dir";
  const ext = extOf(name).toLowerCase();
  return ext === "lnk" || ext === "url" || ext === "exe" || ext === "ico" || ext === "appref-ms"
    ? `path:${path}`
    : ext || "file";
}

function shellIconUrl(key: string, samplePath: string): Promise<string> {
  const cached = iconUrlCache.get(key);
  if (cached !== undefined) return Promise.resolve(cached);
  if (iconDead.has(key)) return Promise.resolve("");
  const running = iconInflight.get(key);
  if (running) return running;
  const p = invoke<string>("icon_for_lnk", { path: samplePath })
    .then((r) => {
      if (!r) {
        iconDead.add(key);
        return "";
      }
      const u = convertFileSrc(r);
      iconUrlCache.set(key, u);
      return u;
    })
    .catch(() => {
      iconDead.add(key);
      return "";
    })
    .finally(() => {
      iconInflight.delete(key);
    });
  iconInflight.set(key, p);
  return p;
}

export function FileIcon({ name, isDir, path, size }: { name: string; isDir: boolean; path: string; size: number }) {
  const key = iconKey(name, isDir, path);
  const [url, setUrl] = useState(() => iconUrlCache.get(key) || "");
  useEffect(() => {
    if (url) return;
    let cancelled = false;
    void shellIconUrl(key, path).then((u) => {
      if (!cancelled && u) setUrl(u);
    });
    return () => {
      cancelled = true;
    };
  }, [key, path, url]);
  if (url) {
    return (
      <img
        src={url}
        alt=""
        draggable={false}
        style={{ width: size, height: size, objectFit: "contain", display: "block" }}
      />
    );
  }
  return <span style={{ fontSize: size * 0.95, lineHeight: 1 }}>{fileEmoji({ name, isDir } as FileItem)}</span>;
}

