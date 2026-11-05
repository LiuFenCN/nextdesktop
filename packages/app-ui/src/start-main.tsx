// NexDesk Launchpad — the dock's start button opens this full app grid:
// search, add, pages, drag-to-reorder, plus the box/mapping entries that used
// to live on the old start page. Rendered in the prewarmed transparent window
// (`start`) with its own liquid-glass panel.
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type React from "react";

import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { open } from "@tauri-apps/plugin-dialog";
import { toneOfLuma } from "@nexdesk/shared";
import { createRoot } from "react-dom/client";
import "./glass.css";
import "./launchpad.css";

void invoke("page_log", { msg: "launchpad module executed" }).catch(() => {});
window.onerror = (m, src2, line) => {
  void invoke("page_log", { msg: `onerror ${m} @${src2}:${line}` }).catch(() => {});
};
window.onunhandledrejection = (e) => {
  void invoke("page_log", { msg: `unhandledrejection ${e.reason}` }).catch(() => {});
};

type LauncherItem = { name: string; path: string; icon: string };
type MenuApp = { name: string; path: string };
type LaunchpadTab = { title: string; folder: string };
type LaunchpadBox = {
  id: string;
  title: string;
  folder: string;
  items: LauncherItem[];
  tabs?: LaunchpadTab[];
  parentId?: string;
};
type BoxEntry = {
  name: string;
  path: string;
  isDir: boolean;
  icon?: string;
};
/** The desktop tiles Rust captures from under the launchpad's corners. */
type CornerPayload = {
  /** Tile edge length in *device* pixels. */
  tile: number;
  /** Each tile's top-left inside the client area, in device pixels. */
  tiles: { x: number; y: number; url: string }[];
  /** Blurred snapshot of the desktop behind the whole window, device px. */
  behind?: {
    x: number;
    y: number;
    w: number;
    h: number;
    margin: number;
    url: string;
    /** Mean luma (0-255) of that snapshot: the wallpaper's brightness. */
    luma?: number;
  };
};

const PAGE_COLS = 7;
const PAGE_SIZE = PAGE_COLS * 5;

function basename(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts.length ? parts[parts.length - 1] : "";
}

function entriesFromItems(items: LauncherItem[]): BoxEntry[] {
  return items.map((it) => ({
    name: it.name,
    path: it.path,
    isDir: false,
    icon: it.icon,
  }));
}

function parentOf(path: string): string {
  const idx = Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/"));
  return idx > 0 ? path.slice(0, idx) : path;
}

function hueOf(text: string): number {
  let h = 0;
  for (let i = 0; i < text.length; i += 1) h = (h * 31 + text.charCodeAt(i)) % 360;
  return h;
}

function pad2(n: number): string {
  return String(n).padStart(2, "0");
}

/** Extracted shell icon, with a letter tile when extraction failed. */
function AppIcon({ item, size }: { item: LauncherItem; size: number }) {
  const [retry, setRetry] = useState("");
  const [broken, setBroken] = useState(false);

  useEffect(() => {
    setRetry("");
    setBroken(false);
  }, [item.path]);

  useEffect(() => {
    if (item.icon || broken) return;
    let live = true;
    void invoke<string>("icon_for_lnk", { path: item.path })
      .then((p) => {
        if (live && p) setRetry(p);
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [item.icon, item.path, broken]);

  const src = item.icon || retry;
  if (src && !broken) {
    return (
      <img
        src={convertFileSrc(src)}
        alt=""
        draggable={false}
        onError={() => setBroken(true)}
        style={{ width: size, height: size, objectFit: "contain" }}
      />
    );
  }
  const hue = hueOf(item.name || item.path);
  return (
    <span
      style={{
        width: size,
        height: size,
        borderRadius: Math.round(size * 0.28),
        background: `linear-gradient(145deg, hsl(${hue} 55% 46%), hsl(${(hue + 40) % 360} 58% 30%))`,
        color: "#fff",
        display: "flex",
        alignItems: "center",
        justifyContent: "center",
        fontSize: Math.round(size * 0.42),
        fontWeight: 600,
        boxShadow: "inset 0 1px 0 rgba(255,255,255,.28), 0 3px 8px rgba(0,0,0,.3)",
      }}
    >
      {(item.name || "?").charAt(0).toUpperCase()}
    </span>
  );
}

function FolderGlyph({ size = 48 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 48 48" aria-hidden="true">
      <defs>
        <linearGradient id="lpFolder" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor="#8fb8ff" />
          <stop offset="1" stopColor="#4f7fd8" />
        </linearGradient>
      </defs>
      <path
        d="M6 14a4 4 0 0 1 4-4h9l4 4h15a4 4 0 0 1 4 4v18a4 4 0 0 1-4 4H10a4 4 0 0 1-4-4V14Z"
        fill="url(#lpFolder)"
        stroke="rgba(255,255,255,.55)"
        strokeWidth="1"
      />
      <path d="M10 22h28v14a2 2 0 0 1-2 2H12a2 2 0 0 1-2-2V22Z" fill="rgba(9,16,30,.18)" />
      <g fill="rgba(255,255,255,.9)">
        <rect x="15" y="26" width="5" height="5" rx="1.2" />
        <rect x="22" y="26" width="5" height="5" rx="1.2" />
        <rect x="29" y="26" width="5" height="5" rx="1.2" />
        <rect x="15" y="33" width="5" height="3" rx="1.2" opacity=".65" />
        <rect x="22" y="33" width="5" height="3" rx="1.2" opacity=".65" />
        <rect x="29" y="33" width="5" height="3" rx="1.2" opacity=".65" />
      </g>
    </svg>
  );
}

/**
 * The launchpad's corner radius, read from the page's own token.
 *
 * The corner tiles Rust captures off the screen have to cover the whole
 * corner notch, and the notch is a square of this radius — so the two must
 * agree. Rust uses the same number (platform::LAUNCHPAD_CORNER_RADIUS_CSS).
 */
function glassRadius(): number {
  const raw = getComputedStyle(document.documentElement)
    .getPropertyValue("--glass-radius")
    .trim();
  const n = Number.parseFloat(raw);
  return Number.isFinite(n) && n > 0 ? n : 22;
}

export function Launchpad() {  const [items, setItems] = useState<LauncherItem[]>([]);
  const [query, setQuery] = useState("");
  const [page, setPage] = useState(0);
  const [status, setStatus] = useState("");
  const [addOpen, setAddOpen] = useState(false);
  const [pickerOpen, setPickerOpen] = useState(false);
  const [pickerApps, setPickerApps] = useState<MenuApp[]>([]);
  const [pickerQuery, setPickerQuery] = useState("");
  const [ctx, setCtx] = useState<{ x: number; y: number; path: string } | null>(null);
  const [dragFrom, setDragFrom] = useState<number | null>(null);
  const [dragOver, setDragOver] = useState<number | null>(null);
  const [dropActive, setDropActive] = useState(false);
  const [boxes, setBoxes] = useState<LaunchpadBox[]>([]);
  const [openBox, setOpenBox] = useState<LaunchpadBox | null>(null);
  const [boxPath, setBoxPath] = useState("");
  const [boxStack, setBoxStack] = useState<string[]>([]);
  const [boxTrail, setBoxTrail] = useState<LaunchpadBox[]>([]);
  const [boxEntries, setBoxEntries] = useState<BoxEntry[]>([]);
  const [boxPage, setBoxPage] = useState(0);
  const [boxAddOpen, setBoxAddOpen] = useState(false);
  const [boxCtx, setBoxCtx] = useState<{ x: number; y: number; box: LaunchpadBox } | null>(
    null,
  );
  const [corners, setCorners] = useState<CornerPayload | null>(null);
  const [entryCtx, setEntryCtx] = useState<{
    x: number;
    y: number;
    entry: BoxEntry;
    box: LaunchpadBox;
  } | null>(null);

  const inputRef = useRef<HTMLInputElement>(null);
  const addRef = useRef<HTMLDivElement>(null);
  const boxAddRef = useRef<HTMLDivElement>(null);
  const ctxRef = useRef<HTMLDivElement>(null);
  const boxCtxRef = useRef<HTMLDivElement>(null);
  const entryCtxRef = useRef<HTMLDivElement>(null);
  const statusTimer = useRef<number | null>(null);
  const wheelLock = useRef(0);
  const wheelAcc = useRef(0);

  const toast = useCallback((msg: string) => {
    setStatus(msg);
    if (statusTimer.current !== null) window.clearTimeout(statusTimer.current);
    statusTimer.current = window.setTimeout(() => setStatus(""), 2800);
  }, []);

  const reload = useCallback(async () => {
    try {
      const [r, b] = await Promise.all([
        invoke<LauncherItem[]>("launchpad_get"),
        invoke<LaunchpadBox[]>("launchpad_boxes_get"),
      ]);
      setItems(r || []);
      setBoxes(b || []);
    } catch (e) {
      toast(String(e));
    }
  }, [toast]);

  // The four desktop tiles under the launchpad's rounded corners.
  //
  // A WebView2 windowed controller cannot be per-pixel transparent on Windows:
  // wherever the page is transparent, the *host window's own painted surface*
  // shows through, and Tauri paints that surface opaque black. Measured on the
  // real window, the pixels outside the 22px arc read a flat rgb(3,4,6)
  // against a desktop that read rgb(31,31,31) right next to it — and with
  // DWM's blur-behind on, four *different* acrylic plates (rgb(18,19,21),
  // rgb(13,14,16), rgb(15,17,19), rgb(20,22,23)), i.e. the "直角" and the
  // "四个角各不相同".
  //
  // So Rust grabs the four corner squares off the screen while the launchpad
  // is still hidden, and the page drops them back in under the glass. The
  // window's black surface is then covered by real desktop pixels and the
  // corner reads as a clean cut-out.
  useEffect(() => {
    let alive = true;
    const un = listen<CornerPayload>("launchpad://corners", (e) => {
      if (alive && e.payload?.tiles?.length) setCorners(e.payload);
    });
    // The page may mount after the last capture (the launchpad is prewarmed
    // at launch, so normally it does not) — ask for the stored one too.
    void invoke<CornerPayload | null>("launchpad_corners")
      .then((c) => {
        if (alive && c?.tiles?.length) setCorners(c);
      })
      .catch(() => undefined);
    return () => {
      alive = false;
      void un.then((f) => f());
    };
  }, []);

  const search = query.trim().toLowerCase();
  // Rust captures the corner tiles in *device* pixels; the page lays them out
  // in CSS pixels, so everything is divided by this.
  const dpr = window.devicePixelRatio || 1;
  const filtered = useMemo(() => {
    if (!search) return items;
    return items.filter(
      (it) =>
        it.name.toLowerCase().includes(search) ||
        it.path.toLowerCase().includes(search),
    );
  }, [items, search]);
  const visibleBoxes = useMemo(() => {
    const roots = boxes.filter((b) => !b.parentId);
    if (!search) return roots;
    return roots.filter((b) => b.title.toLowerCase().includes(search));
  }, [boxes, search]);
  const childBoxes = useMemo(() => {
    if (!openBox) return [];
    return boxes.filter((b) => b.parentId === openBox.id);
  }, [boxes, openBox]);

  const pages = Math.max(1, Math.ceil(filtered.length / PAGE_SIZE));
  const safePage = Math.min(page, pages - 1);
  const pageItems = filtered.slice(safePage * PAGE_SIZE, safePage * PAGE_SIZE + PAGE_SIZE);
  const offset = search ? 0 : safePage * PAGE_SIZE;
  const boxFiltered = useMemo(() => {
    if (!search) return boxEntries;
    return boxEntries.filter(
      (e) =>
        e.name.toLowerCase().includes(search) ||
        e.path.toLowerCase().includes(search),
    );
  }, [boxEntries, search]);
  const boxPages = Math.max(1, Math.ceil(boxFiltered.length / PAGE_SIZE));
  const safeBoxPage = Math.min(boxPage, boxPages - 1);
  const boxPageItems = boxFiltered.slice(
    safeBoxPage * PAGE_SIZE,
    safeBoxPage * PAGE_SIZE + PAGE_SIZE,
  );

  useEffect(() => {
    if (boxPage > boxPages - 1) setBoxPage(boxPages - 1);
  }, [boxPage, boxPages]);

  useEffect(() => {
    setQuery("");
    setBoxPage(0);
    setBoxAddOpen(false);
  }, [openBox?.id, boxPath]);

  useEffect(() => {
    if (page > pages - 1) setPage(pages - 1);
  }, [page, pages]);

  useEffect(() => {
    void reload();
  }, [reload]);

  // macOS-style entrance: the window is prewarmed and only toggled visible, so
  // a CSS `animation` on the panel would run once at warm-up and never again.
  // Re-arm the class on every show (forcing a reflow so the animation restarts)
  // and let the cascade in launchpad.css do the staggering.
  const rootRef = useRef<HTMLDivElement | null>(null);
  const playEnter = useCallback(() => {
    const el = rootRef.current;
    if (!el) return;
    el.classList.remove("lp-in");
    void el.offsetWidth;
    el.classList.add("lp-in");
    window.setTimeout(() => el.classList.remove("lp-in"), 620);
  }, []);

  // The dock's start button asks for a fresh view every time it shows us.
  useEffect(() => {
    const un = getCurrentWebviewWindow().listen("nexdesk://start-refresh", () => {
      playEnter();
      setQuery("");
      setPage(0);
      setBoxPage(0);
      setAddOpen(false);
      setBoxAddOpen(false);
      setCtx(null);
      setBoxCtx(null);
      setBoxTrail([]);
      setEntryCtx(null);
      setPickerOpen(false);
      void reload();
      window.setTimeout(() => inputRef.current?.focus(), 80);
    });
    return () => {
      void un.then((f) => f());
    };
  }, [reload, playEnter]);

  // The window is prewarmed and hidden; refresh + refocus whenever it comes
  // back, including the first GPU paint after a cold warm-up.
  useEffect(() => {
    const focus = () => window.setTimeout(() => inputRef.current?.focus(), 60);
    const onVis = () => {
      if (document.visibilityState === "visible") {
        void reload();
        focus();
      }
    };
    document.addEventListener("visibilitychange", onVis);
    const un = getCurrentWebviewWindow().onFocusChanged(({ payload }) => {
      if (payload) {
        void reload();
        focus();
      }
    });
    return () => {
      document.removeEventListener("visibilitychange", onVis);
      void un.then((f) => f());
    };
  }, [reload]);

  const addPaths = useCallback(
    async (paths: string[]) => {
      if (!paths.length) return;
      try {
        const kinds = await Promise.all(
          paths.map((path) =>
            invoke<boolean>("path_is_dir", { path }).catch(() => false),
          ),
        );
        const folders = paths.filter((_, i) => kinds[i]);
        const files = paths.filter((_, i) => !kinds[i]);
        const known = [...boxes];
        const created: LaunchpadBox[] = [];
        let opened: LaunchpadBox | null = null;
        let reused = 0;
        for (const folder of folders) {
          const existing = known.find(
            (b) => b.folder.toLowerCase() === folder.toLowerCase(),
          );
          if (existing) {
            opened = existing;
            reused += 1;
            continue;
          }
          const r = await invoke<{ box: LaunchpadBox }>("launchpad_box_add", {
            folder,
            title: basename(folder) || "新盒子",
          });
          known.push(r.box);
          created.push(r.box);
          opened = r.box;
        }
        if (created.length) {
          setBoxes((prev) => [...prev, ...created]);
        }
        if (files.length) {
          const r = await invoke<{ added: number; total: number }>("launchpad_add", {
            paths: files,
          });
          if (r.added === 0 && !opened) {
            toast("这些项目已经在启动台里了");
          }
        }
        if (opened) {
          setBoxCtx(null);
          setEntryCtx(null);
          setOpenBox(opened);
          setBoxStack([]);
          setBoxTrail([]);
          setBoxPath(opened.folder);
          try {
            const r = await invoke<{ items: BoxEntry[] }>("folder_list", {
              path: opened.folder,
            });
            setBoxEntries(r.items || []);
          } catch {
            setBoxEntries([]);
          }
        }
        await reload();
        if (opened) {
          toast(
            reused > 0 && created.length === 0
              ? `已打开文件夹盒子「${opened.title}」`
              : `已创建 ${created.length} 个文件夹盒子${reused ? `（复用 ${reused} 个）` : ""}`,
          );
        } else if (files.length) {
          toast(`已添加 ${files.length} 项到启动台`);
        }
      } catch (e) {
        toast(String(e));
      }
    },
    [boxes, reload, toast],
  );

  // Files/folders dragged in from Explorer. Tauri delivers these through its
  // own drag-drop event, not the DOM's.
  useEffect(() => {
    const un = getCurrentWebviewWindow().onDragDropEvent((e) => {
      if (e.payload.type === "enter" || e.payload.type === "over") {
        setDropActive(true);
      } else if (e.payload.type === "leave") {
        setDropActive(false);
      } else if (e.payload.type === "drop") {
        setDropActive(false);
        void addPaths(e.payload.paths);
      }
    });
    return () => {
      void un.then((f) => f());
    };
  }, [addPaths]);

  // Dismiss the add menu / context menu on any click outside them.
  useEffect(() => {
    const h = (e: MouseEvent) => {
      const t = e.target as Node | null;
      if (!t) return;
      if (addRef.current && addRef.current.contains(t)) return;
      setAddOpen(false);
      if (boxAddRef.current && boxAddRef.current.contains(t)) return;
      setBoxAddOpen(false);
      if (ctxRef.current && ctxRef.current.contains(t)) return;
      setCtx(null);
      if (boxCtxRef.current && boxCtxRef.current.contains(t)) return;
      setBoxCtx(null);
      if (entryCtxRef.current && entryCtxRef.current.contains(t)) return;
      setEntryCtx(null);
    };
    window.addEventListener("mousedown", h);
    return () => window.removeEventListener("mousedown", h);
  }, []);

  const closeWindow = useCallback(() => {
    void getCurrentWebviewWindow().hide();
  }, []);

  // Clicking empty glass inside the panel deliberately does NOT close the
  // launchpad — the user's semantics are "close = click OUTSIDE it", and the
  // desktop outside is NexDesk's own non-activating wallpaper window, so the
  // Rust focus guard watches for button-downs outside the window rect
  // (foreground alone never changes there).
  const openItem = useCallback((it: LauncherItem) => {
    setCtx(null);
    void getCurrentWebviewWindow().hide();
    void invoke("shell_open", { path: it.path }).catch(() => undefined);
  }, []);

  const browseApps = useCallback(async () => {
    setAddOpen(false);
    await invoke("start_menu_hold", { on: true }).catch(() => undefined);
    try {
      const picked = await open({
        multiple: true,
        filters: [{ name: "应用", extensions: ["exe", "lnk", "bat", "cmd", "url"] }],
      });
      const paths = Array.isArray(picked) ? picked : picked ? [picked] : [];
      if (paths.length) await addPaths(paths);
    } catch (e) {
      toast(String(e));
    } finally {
      await invoke("start_menu_hold", { on: false }).catch(() => undefined);
    }
  }, [addPaths, toast]);

  const openStartMenuPicker = useCallback(async () => {
    setAddOpen(false);
    try {
      const r = await invoke<MenuApp[]>("start_menu_apps");
      setPickerApps(r || []);
      setPickerQuery("");
      setPickerOpen(true);
    } catch (e) {
      toast(String(e));
    }
  }, [toast]);

  const importFromDock = useCallback(async () => {
    setAddOpen(false);
    try {
      const r = await invoke<{ items: LauncherItem[] }>("dock_get");
      const paths = (r.items || []).map((i) => i.path);
      if (!paths.length) {
        toast("Dock 还没有固定应用");
        return;
      }
      await addPaths(paths);
    } catch (e) {
      toast(String(e));
    }
  }, [addPaths, toast]);

  const pinToDock = useCallback(
    async (path: string, name: string) => {
      try {
        // `dock_add` already re-reads the native strip, so no extra reload.
        await invoke("dock_add", { paths: [path] });
        toast(`已固定「${name}」到 Dock`);
      } catch (e) {
        toast(String(e));
      }
    },
    [toast],
  );

  const loadBoxEntries = useCallback(async (path: string) => {
    try {
      const r = await invoke<{ items: BoxEntry[] }>("folder_list", { path });
      setBoxEntries(r.items || []);
    } catch {
      setBoxEntries([]);
    }
  }, []);

  const openBoxView = useCallback(
    async (box: LaunchpadBox) => {
      setBoxCtx(null);
      setEntryCtx(null);
      setOpenBox(box);
      setBoxStack([]);
      setBoxTrail([]);
      if (box.folder) {
        setBoxPath(box.folder);
        await loadBoxEntries(box.folder);
      } else {
        setBoxPath("");
        setBoxEntries(entriesFromItems(box.items));
      }
    },
    [loadBoxEntries],
  );

  const openChildBox = useCallback(
    async (box: LaunchpadBox, parent: LaunchpadBox | null) => {
      setBoxCtx(null);
      setEntryCtx(null);
      setOpenBox(box);
      setBoxStack([]);
      setBoxTrail((prev) => (parent ? [...prev, parent] : prev));
      if (box.folder) {
        setBoxPath(box.folder);
        await loadBoxEntries(box.folder);
      } else {
        setBoxPath("");
        setBoxEntries(entriesFromItems(box.items));
      }
    },
    [loadBoxEntries],
  );

  const goBackBox = useCallback(async () => {
    if (boxStack.length > 0) {
      const next = boxStack.slice(0, -1);
      const parent = boxStack[boxStack.length - 1];
      setBoxStack(next);
      setBoxPath(parent);
      await loadBoxEntries(parent);
      return;
    }
    const parent = boxTrail[boxTrail.length - 1];
    if (!parent) return;
    setBoxTrail(boxTrail.slice(0, -1));
    setOpenBox(parent);
    setBoxPath(parent.folder);
    if (parent.folder) await loadBoxEntries(parent.folder);
    else setBoxEntries(entriesFromItems(parent.items));
  }, [boxStack, boxTrail, loadBoxEntries]);

  // The launchpad *is* the open box. Keep one active whenever boxes exist so
  // there is no tile/empty page between the user and the box contents.
  useEffect(() => {
    if (boxes.length === 0) {
      if (openBox) setOpenBox(null);
      window.localStorage.removeItem("nexdesk.launchpad.activeBox");
      return;
    }
    if (openBox && boxes.some((b) => b.id === openBox.id)) return;
    let remembered = "";
    try {
      remembered = window.localStorage.getItem("nexdesk.launchpad.activeBox") || "";
    } catch {
      remembered = "";
    }
    const next =
      boxes.find((b) => b.id === remembered) ||
      boxes.find((b) => !b.parentId) ||
      boxes[0];
    if (next) void openBoxView(next);
  }, [boxes, openBox, openBoxView]);

  useEffect(() => {
    if (!openBox) return;
    try {
      window.localStorage.setItem("nexdesk.launchpad.activeBox", openBox.id);
    } catch {
      // localStorage can be disabled; the first box is still a sane fallback.
    }
  }, [openBox]);

  const mergeBox = useCallback((next: LaunchpadBox) => {
    setBoxes((prev) => prev.map((b) => (b.id === next.id ? next : b)));
    setOpenBox((prev) => (prev && prev.id === next.id ? next : prev));
  }, []);

  const createBox = useCallback(
    async (folder: string, title: string): Promise<LaunchpadBox> => {
      const r = await invoke<{ box: LaunchpadBox }>("launchpad_box_add", { folder, title });
      setBoxes((prev) => [...prev, r.box]);
      toast(`已创建启动台盒子「${r.box.title}」`);
      return r.box;
    },
    [toast],
  );

  const createQuickBox = useCallback(async () => {
    try {
      const t = new Date();
      const name = `新盒子 ${pad2(t.getHours())}-${pad2(t.getMinutes())}-${pad2(t.getSeconds())}`;
      const box = await createBox("", name);
      await openBoxView(box);
    } catch (e) {
      toast(String(e));
    }
  }, [createBox, openBoxView, toast]);

  /// One-way import: every desktop box with a folder becomes a launchpad box.
  /// Nothing stays linked — later edits on either side are independent.
  const mergeDesktopBoxes = useCallback(async () => {
    setAddOpen(false);
    try {
      const r = await invoke<{ added: number; skipped: number }>(
        "launchpad_import_desktop_boxes",
      );
      await reload();
      toast(
        r.added > 0
          ? `已合并 ${r.added} 个桌面盒子${r.skipped ? `,${r.skipped} 个已在启动台` : ""}`
          : r.skipped > 0
            ? `桌面盒子都已在启动台(${r.skipped} 个)`
            : "桌面上没有带文件夹的盒子",
      );
    } catch (e) {
      toast(String(e));
    }
  }, [reload, toast]);

  const createMappedBox = useCallback(
    async (folder?: string) => {
      let dir = folder;
      if (!dir) {
        await invoke("start_menu_hold", { on: true }).catch(() => undefined);
        try {
          const picked = await open({ directory: true });
          if (typeof picked !== "string" || !picked) return;
          dir = picked;
        } catch (e) {
          toast(String(e));
          return;
        } finally {
          await invoke("start_menu_hold", { on: false }).catch(() => undefined);
        }
      }
      try {
        const box = await createBox(dir, basename(dir) || "新盒子");
        await openBoxView(box);
      } catch (e) {
        toast(String(e));
      }
    },
    [createBox, openBoxView, toast],
  );

  const createChildBox = useCallback(
    async (
      parent: LaunchpadBox,
      folder?: string,
      title?: string,
    ): Promise<LaunchpadBox | null> => {
      let dir = folder;
      if (!dir) {
        await invoke("start_menu_hold", { on: true }).catch(() => undefined);
        try {
          const picked = await open({ directory: true });
          if (typeof picked !== "string" || !picked) return null;
          dir = picked;
        } catch (e) {
          toast(String(e));
          return null;
        } finally {
          await invoke("start_menu_hold", { on: false }).catch(() => undefined);
        }
      }
      try {
        const r = await invoke<{ box: LaunchpadBox }>("launchpad_box_add_child", {
          parentId: parent.id,
          folder: dir,
          title: title ?? basename(dir) ?? "新盒子",
        });
        setBoxes((prev) => [...prev, r.box]);
        toast(`已在「${parent.title}」里创建「${r.box.title}」`);
        return r.box;
      } catch (e) {
        toast(String(e));
        return null;
      }
    },
    [toast],
  );

  const addTabToBox = useCallback(
    async (box: LaunchpadBox, folder: string) => {
      try {
        const r = await invoke<{ box: LaunchpadBox }>("launchpad_box_add_tab", {
          id: box.id,
          folder,
          title: basename(folder),
        });
        mergeBox(r.box);
        if (openBox?.id === r.box.id) {
          setBoxPath(folder);
          setBoxStack([]);
          await loadBoxEntries(folder);
        }
        toast(`已添加标签页「${basename(folder)}」`);
      } catch (e) {
        toast(String(e));
      }
    },
    [loadBoxEntries, mergeBox, openBox?.id, toast],
  );

  const pickTabForBox = useCallback(
    async (box: LaunchpadBox) => {
      await invoke("start_menu_hold", { on: true }).catch(() => undefined);
      try {
        const picked = await open({ directory: true });
        if (typeof picked === "string" && picked) {
          await addTabToBox(box, picked);
        }
      } catch (e) {
        toast(String(e));
      } finally {
        await invoke("start_menu_hold", { on: false }).catch(() => undefined);
      }
    },
    [addTabToBox, toast],
  );

  const removeTab = useCallback(
    async (box: LaunchpadBox, folder: string) => {
      if (!window.confirm(`删除标签页「${basename(folder)}」？`)) return;
      try {
        const r = await invoke<{ box: LaunchpadBox }>("launchpad_box_remove_tab", {
          id: box.id,
          folder,
        });
        mergeBox(r.box);
        if (openBox?.id === r.box.id) {
          setBoxStack([]);
          setBoxPath(r.box.folder);
          if (r.box.folder) await loadBoxEntries(r.box.folder);
          else setBoxEntries(entriesFromItems(r.box.items));
        }
      } catch (e) {
        toast(String(e));
      }
    },
    [loadBoxEntries, mergeBox, openBox?.id, toast],
  );

  const addAppsToBox = useCallback(
    async (box: LaunchpadBox, paths: string[]) => {
      if (!paths.length) return;
      try {
        const r = await invoke<{ box: LaunchpadBox }>("launchpad_box_add_items", {
          id: box.id,
          paths,
        });
        setBoxes((prev) => prev.map((b) => (b.id === r.box.id ? r.box : b)));
        if (openBox?.id === r.box.id) {
          setOpenBox(r.box);
          setBoxEntries(entriesFromItems(r.box.items));
        }
        toast(`已放入「${r.box.title}」`);
      } catch (e) {
        toast(String(e));
      }
    },
    [openBox?.id, toast],
  );

  const pickAppsForBox = useCallback(async () => {
    if (!openBox) return;
    const box = openBox;
    await invoke("start_menu_hold", { on: true }).catch(() => undefined);
    try {
      const picked = await open({
        multiple: true,
        filters: [{ name: "应用", extensions: ["exe", "lnk", "bat", "cmd", "url"] }],
      });
      const paths = Array.isArray(picked) ? picked : picked ? [picked] : [];
      await addAppsToBox(box, paths);
    } catch (e) {
      toast(String(e));
    } finally {
      await invoke("start_menu_hold", { on: false }).catch(() => undefined);
    }
  }, [addAppsToBox, openBox, toast]);

  const removeBox = useCallback(
    async (box: LaunchpadBox) => {
      setBoxCtx(null);
      try {
        await invoke("launchpad_box_remove", { id: box.id });
        await reload();
        if (openBox?.id === box.id || openBox?.parentId === box.id) {
          setOpenBox(null);
          setBoxTrail([]);
        }
        toast(`已删除盒子「${box.title}」`);
      } catch (e) {
        toast(String(e));
      }
    },
    [openBox?.id, openBox?.parentId, reload, toast],
  );

  const renameBox = useCallback(
    async (box: LaunchpadBox) => {
      setBoxCtx(null);
      const title = window.prompt("盒子名称", box.title);
      if (title === null || !title.trim()) return;
      try {
        const r = await invoke<{ box: LaunchpadBox }>("launchpad_box_rename", {
          id: box.id,
          title: title.trim(),
        });
        setBoxes((prev) => prev.map((b) => (b.id === r.box.id ? r.box : b)));
        if (openBox?.id === r.box.id) setOpenBox(r.box);
      } catch (e) {
        toast(String(e));
      }
    },
    [openBox?.id, toast],
  );

  const removeAt = useCallback(
    async (index: number) => {
      setCtx(null);
      try {
        await invoke("launchpad_remove", { index });
        setItems((prev) => prev.filter((_, i) => i !== index));
        toast("已从启动台移除");
      } catch (e) {
        toast(String(e));
      }
    },
    [toast],
  );

  const reorder = useCallback(
    async (from: number, to: number) => {
      if (from === to || search) return;
      const next = [...items];
      const [moved] = next.splice(from, 1);
      if (!moved) return;
      next.splice(to, 0, moved);
      setItems(next);
      try {
        await invoke("launchpad_reorder", { paths: next.map((i) => i.path) });
      } catch (e) {
        toast(String(e));
        await reload();
      }
    },
    [items, reload, search, toast],
  );

  const flipPage = useCallback(
    (dir: number) => {
      setPage((p) => Math.min(Math.max(0, Math.min(p, pages - 1) + dir), pages - 1));
    },
    [pages],
  );

  const flipBoxPage = useCallback(
    (dir: number) => {
      setBoxPage((p) =>
        Math.min(Math.max(0, Math.min(p, boxPages - 1) + dir), boxPages - 1),
      );
    },
    [boxPages],
  );

  // Tab / Shift+Tab cycles the folder tabs of the open box ("App | Work |
  // Game"), the same rows the user clicks. Only meaningful when a box with
  // more than one tab is open; returns false so the caller can fall back to
  // the browser's own focus traversal.
  const cycleBoxTab = useCallback(
    (dir: number) => {
      const tabs = openBox?.tabs ?? [];
      if (tabs.length < 2) return false;
      const cur = tabs.findIndex((t) => t.folder === boxPath);
      const from = cur < 0 ? 0 : cur;
      const next = (from + dir + tabs.length) % tabs.length;
      setBoxStack([]);
      setBoxPath(tabs[next].folder);
      void loadBoxEntries(tabs[next].folder);
      return true;
    },
    [boxPath, loadBoxEntries, openBox],
  );

  // Cross-page drag: dropping a tile on the left/right edge inserts it at the
  // first slot of the neighbour page and follows it there.
  const moveToPage = useCallback(
    (from: number, dir: number) => {
      if (search) return;
      const targetPage = safePage + dir;
      if (targetPage < 0 || targetPage >= pages) return;
      const to = Math.min(targetPage * PAGE_SIZE, items.length - 1);
      setPage(targetPage);
      void reorder(from, to);
    },
    [items.length, pages, reorder, safePage, search],
  );

  // Wheel pages from anywhere in the window, not just over the grid.
  //
  // This used to be React's `onWheel` on `.lp-body`, which silently ignored the
  // wheel over the search bar, the tab strip, the footer pager and the gutters
  // — i.e. everywhere the pointer actually sits when the user flicks the wheel
  // to turn a page. A window-level non-passive listener covers the whole panel.
  //
  // Trackpads emit a long tail of small deltas, so the gesture is accumulated
  // and committed at 40px instead of per event; a 300ms lock keeps one flick
  // from turning three pages.
  useEffect(() => {
    const onWheelEvent = (e: WheelEvent) => {
      const activePages = openBox ? boxPages : pages;
      if (search || activePages <= 1) return;
      const target = e.target as HTMLElement | null;
      // Anything with its own scrollbar keeps its wheel.
      if (target?.closest?.("[data-wheel-passthrough]")) return;
      const now = Date.now();
      if (now - wheelLock.current < 300) {
        e.preventDefault();
        return;
      }
      wheelAcc.current += e.deltaY;
      if (Math.abs(wheelAcc.current) < 40) return;
      const dir = wheelAcc.current > 0 ? 1 : -1;
      wheelAcc.current = 0;
      wheelLock.current = now;
      e.preventDefault();
      if (openBox) flipBoxPage(dir);
      else flipPage(dir);
    };
    window.addEventListener("wheel", onWheelEvent, { passive: false });
    return () => window.removeEventListener("wheel", onWheelEvent);
  }, [boxPages, flipBoxPage, flipPage, openBox, pages, search]);

  useEffect(() => {
    const h = (e: KeyboardEvent) => {
      const tag = (e.target as HTMLElement | null)?.tagName?.toLowerCase();
      const typing = tag === "input" || tag === "textarea";
      if (e.key === "Escape") {
        if (boxCtx) {
          setBoxCtx(null);
          return;
        }
        if (pickerOpen) {
          setPickerOpen(false);
          return;
        }
        if (addOpen) {
          setAddOpen(false);
          return;
        }
        if (boxAddOpen) {
          setBoxAddOpen(false);
          return;
        }
        if (ctx) {
          setCtx(null);
          return;
        }
        closeWindow();
        return;
      }
      if (typing) return;
      // Tab / Shift+Tab walk the open box's folder tabs ("App | Work | Game"),
      // the strip the user otherwise clicks. Only swallowed when a multi-tab
      // box is open, so Tab still moves focus everywhere else.
      if (e.key === "Tab" && !e.ctrlKey && !e.altKey && !e.metaKey) {
        if (cycleBoxTab(e.shiftKey ? -1 : 1)) {
          e.preventDefault();
          return;
        }
      }
      if (e.key === "ArrowRight" || e.key === "PageDown") {
        e.preventDefault();
        if (openBox) flipBoxPage(1);
        else flipPage(1);
      } else if (e.key === "ArrowLeft" || e.key === "PageUp") {
        e.preventDefault();
        if (openBox) flipBoxPage(-1);
        else flipPage(-1);
      } else if (e.key === "/") {
        e.preventDefault();
        inputRef.current?.focus();
      }
    };
    window.addEventListener("keydown", h);
    return () => window.removeEventListener("keydown", h);
  }, [addOpen, boxAddOpen, boxCtx, closeWindow, ctx, cycleBoxTab, flipBoxPage, flipPage, openBox, pickerOpen]);

  useEffect(() => {
    return () => {
      if (statusTimer.current !== null) window.clearTimeout(statusTimer.current);
    };
  }, []);

  const pickerFiltered = useMemo(() => {
    const q = pickerQuery.trim().toLowerCase();
    if (!q) return pickerApps;
    return pickerApps.filter(
      (a) => a.name.toLowerCase().includes(q) || a.path.toLowerCase().includes(q),
    );
  }, [pickerApps, pickerQuery]);

  const hasPath = useCallback(
    (p: string) => items.some((i) => i.path.toLowerCase() === p.toLowerCase()),
    [items],
  );

  // The glass keeps the desktop's true brightness, so on a bright wallpaper it
  // renders lighter than mid-grey and white 12.5px labels stop reading. Flip
  // the whole material to light ink when the captured backdrop is bright —
  // this is the automatic day/night the panel never had. The crossover lives in
  // shared so the dock, the boxes and this panel flip together.
  const tone = toneOfLuma(corners?.behind?.luma);

  return (
    <div className={openBox ? "lp-root boxopen" : "lp-root"} data-tone={tone} ref={rootRef}>
      {/* The desktop under the launchpad's four rounded corners.

          The window itself cannot be per-pixel transparent on Windows — the
          host window's own painted surface shows wherever the page is
          transparent, and Tauri paints that surface opaque black. These tiles
          are the real desktop pixels, captured by Rust while the launchpad was
          still hidden, dropped back in exactly where the corner notch is. The
          panel's glass is opaque, so the tiles are only ever visible outside
          the 22px arc — which is the whole point. */}
      {corners
        ? corners.tiles.map((t, i) => {
            // The panel is translucent glass now, so a whole 26px desktop
            // tile under it read as a grey wedge at the corner ("缺角").
            // The tile is only ever *needed* in the ~2px band between the
            // CSS arc (radius r) and the window-region arc (r+2) — mask
            // everything inside the arc away and the glass hides the rest.
            const tileCss = corners.tile / dpr;
            const r = glassRadius();
            const cx = t.x === 0 ? r : tileCss - r;
            const cy = t.y === 0 ? r : tileCss - r;
            const mask = `radial-gradient(circle at ${cx}px ${cy}px, transparent ${
              r - 1
            }px, #000 ${r + 1}px)`;
            return (
              <img
                key={`${i}-${t.url.length}`}
                className="lp-corner"
                src={t.url}
                alt=""
                draggable={false}
                style={{
                  left: t.x / dpr,
                  top: t.y / dpr,
                  width: tileCss,
                  height: tileCss,
                  maskImage: mask,
                  WebkitMaskImage: mask,
                }}
              />
            );
          })
        : null}
      <div
        className={openBox ? "lp-panel boxopen" : "lp-panel"}
        onContextMenu={(e) => e.preventDefault()}
      >
        {/* Two glass children, both clipped by the panel's rounded `overflow:
            hidden` — the snapshot underneath, the tint material on top. The
            content itself is at z-index 2 (`.lp-panel > *`).

            The snapshot is an <img>, not a CSS background: see the note on
            `.lp-behind` in launchpad.css for the `var()` failure this avoids. */}
        {corners?.behind ? (
          <img
            className="lp-behind"
            src={corners.behind.url}
            alt=""
            draggable={false}
            style={{
              left: -corners.behind.margin / dpr,
              top: -corners.behind.margin / dpr,
              width: corners.behind.w / dpr,
              height: corners.behind.h / dpr,
            }}
          />
        ) : null}
        {!openBox ? <div className="lp-glass" /> : null}
        <header className="lp-head">
          <div className="lp-search">
            <svg width="17" height="17" viewBox="0 0 24 24" fill="none" aria-hidden="true">
              <circle cx="11" cy="11" r="6.4" stroke="currentColor" strokeWidth="1.8" />
              <path d="M16 16l4.2 4.2" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />
            </svg>
            <input
              ref={inputRef}
              value={query}
              spellCheck={false}
              placeholder="搜索应用、文件或文件夹"
              onChange={(e) => {
                setQuery(e.target.value);
                setPage(0);
              }}
            />
            {query && (
              <button
                className="lp-clear"
                title="清空"
                onClick={() => {
                  setQuery("");
                  setPage(0);
                  inputRef.current?.focus();
                }}
              >
                ×
              </button>
            )}
          </div>

          <div className="lp-tools" ref={addRef}>
            <div className="lp-addwrap">
              <button
                className={addOpen ? "lp-btn lp-btn-add on" : "lp-btn lp-btn-add"}
                onClick={() => setAddOpen((v) => !v)}
              >
                <span className="lp-plus">＋</span>
                添加
              </button>
              {addOpen && (
                <div className="lp-menu" onContextMenu={(e) => e.preventDefault()}>
                  <button onClick={() => void browseApps()}>浏览应用文件…</button>
                  <button onClick={() => void openStartMenuPicker()}>从开始菜单选择</button>
                  <button onClick={() => void importFromDock()}>导入 Dock 固定项</button>
                  <div className="sep" />
                  <button onClick={() => void createQuickBox()}>新建空盒子</button>
                  <button onClick={() => void createMappedBox()}>创建映射盒子</button>
                  <button onClick={() => void mergeDesktopBoxes()}>合并桌面盒子</button>
                </div>
              )}
            </div>
            <button className="lp-btn" onClick={() => void createQuickBox()}>
              新建盒子
            </button>
            <button className="lp-btn" onClick={() => void createMappedBox()}>
              映射盒子
            </button>
          </div>
        </header>

        <main className="lp-body">
          <div className="lp-main">
          {visibleBoxes.length > 0 && (
            <div className="lp-boxrow">
              {visibleBoxes.map((box) => (
                <button
                  key={box.id}
                  className="lp-boxtile"
                  title={box.folder || box.title}
                  onClick={() => void openBoxView(box)}
                  onContextMenu={(e) => {
                    e.preventDefault();
                    e.stopPropagation();
                    setAddOpen(false);
                    setCtx(null);
                    setBoxCtx({ x: e.clientX, y: e.clientY, box });
                  }}
                  onDragOver={(e) => {
                    if (dragFrom === null || box.folder) return;
                    e.preventDefault();
                    e.dataTransfer.dropEffect = "copy";
                  }}
                  onDrop={(e) => {
                    if (box.folder) return;
                    e.preventDefault();
                    e.stopPropagation();
                    const raw = e.dataTransfer.getData("text/plain");
                    const from = Number(raw);
                    setDragFrom(null);
                    setDragOver(null);
                    const it = items[from];
                    if (raw !== "" && Number.isFinite(from) && it) {
                      void addAppsToBox(box, [it.path]);
                    }
                  }}
                >
                  <span className="lp-boxico">
                    <FolderGlyph size={46} />
                  </span>
                  <span className="lp-label">{box.title}</span>
                  <span className="lp-boxmeta">
                    {box.tabs?.length
                      ? `${box.tabs.length} 个标签`
                      : box.folder
                        ? "文件夹盒子"
                        : `${box.items.length} 个应用`}
                  </span>
                </button>
              ))}
            </div>
          )}
          {filtered.length === 0 && boxes.length === 0 ? (
            <div className="lp-empty">
              <div className="dots">
                {Array.from({ length: 9 }).map((_, i) => (
                  <span key={i} />
                ))}
              </div>
              <h2>{search ? "没有匹配的应用" : "启动台还是空的"}</h2>
              <p>
                {search
                  ? `试试其他关键词，或者清空搜索（共 ${items.length} 项）`
                  : "把桌面上的 exe / 快捷方式拖进来，或从开始菜单里挑几个常用应用"}
              </p>
              {!search && (
                <div className="acts">
                  <button className="lp-btn lp-btn-add" onClick={() => void browseApps()}>
                    浏览应用文件
                  </button>
                  <button className="lp-btn" onClick={() => void openStartMenuPicker()}>
                    从开始菜单添加
                  </button>
                  <button className="lp-btn" onClick={() => void importFromDock()}>
                    导入 Dock 固定项
                  </button>
                </div>
              )}
            </div>
          ) : (
            <div className="lp-grid">
              {pageItems.map((it, i) => {
                const index = offset + i;
                const classes = ["lp-tile"];
                if (dragFrom === index) classes.push("dragging");
                if (dragOver === index && dragFrom !== null && dragFrom !== index) classes.push("over");
                return (
                  <button
                    key={it.path}
                    className={classes.join(" ")}
                    style={{ animationDelay: `${i * 6}ms` }}
                    title={it.path}
                    draggable={!search}
                    onDragStart={(e) => {
                      if (search) {
                        e.preventDefault();
                        return;
                      }
                      e.dataTransfer.effectAllowed = "move";
                      e.dataTransfer.setData("text/plain", String(index));
                      setDragFrom(index);
                    }}
                    onDragOver={(e) => {
                      if (dragFrom === null || search) return;
                      e.preventDefault();
                      e.dataTransfer.dropEffect = "move";
                      if (dragOver !== index) setDragOver(index);
                    }}
                    onDrop={(e) => {
                      e.preventDefault();
                      e.stopPropagation();
                      const raw = e.dataTransfer.getData("text/plain");
                      const from = Number(raw);
                      setDragFrom(null);
                      setDragOver(null);
                      if (Number.isFinite(from) && raw !== "") void reorder(from, index);
                    }}
                    onDragEnd={() => {
                      setDragFrom(null);
                      setDragOver(null);
                    }}
                    onClick={() => openItem(it)}
                    onContextMenu={(e) => {
                      e.preventDefault();
                      e.stopPropagation();
                      setAddOpen(false);
                      setCtx({ x: e.clientX, y: e.clientY, path: it.path });
                    }}
                  >
                    <span className="lp-ico">
                      <AppIcon item={it} size={54} />
                    </span>
                    <span className="lp-label">{it.name}</span>
                  </button>
                );
              })}
            </div>
          )}
          </div>
          {dragFrom !== null && !search && (
            <>
              {safePage > 0 && (
                <div
                  className="lp-edge lp-edge-left"
                  title="移到上一页"
                  onDragOver={(e) => {
                    e.preventDefault();
                    e.dataTransfer.dropEffect = "move";
                  }}
                  onDrop={(e) => {
                    e.preventDefault();
                    e.stopPropagation();
                    const from = dragFrom;
                    setDragFrom(null);
                    setDragOver(null);
                    if (from !== null) moveToPage(from, -1);
                  }}
                >
                  ‹
                </div>
              )}
              {safePage < pages - 1 && (
                <div
                  className="lp-edge lp-edge-right"
                  title="移到下一页"
                  onDragOver={(e) => {
                    e.preventDefault();
                    e.dataTransfer.dropEffect = "move";
                  }}
                  onDrop={(e) => {
                    e.preventDefault();
                    e.stopPropagation();
                    const from = dragFrom;
                    setDragFrom(null);
                    setDragOver(null);
                    if (from !== null) moveToPage(from, 1);
                  }}
                >
                  ›
                </div>
              )}
            </>
          )}
        </main>

        <footer className="lp-foot">
          <span className="lp-note">
            {search ? `找到 ${filtered.length} 项` : "拖动图标可排序 · 拖到两侧可翻页 · 拖入文件可添加"}
          </span>
          <div className="lp-pager">
            <button
              title="上一页"
              disabled={safePage <= 0}
              onClick={() => setPage(safePage - 1)}
            >
              ‹
            </button>
            <span className="lp-pages">
              {safePage + 1} / {pages}
            </span>
            <button
              title="下一页"
              disabled={safePage >= pages - 1}
              onClick={() => setPage(safePage + 1)}
            >
              ›
            </button>
          </div>
          <span className="lp-count">{items.length} 个应用</span>
        </footer>
      </div>

      {pickerOpen && (
        <div
          className="lp-scrim"
          onMouseDown={(e) => {
            if (e.target === e.currentTarget) setPickerOpen(false);
          }}
        >
          <div className="lp-picker">
            <div className="lp-picker-head">
              <span>从开始菜单添加</span>
              <button className="lp-x" title="关闭" onClick={() => setPickerOpen(false)}>
                ×
              </button>
            </div>
            <div className="lp-search">
              <svg width="16" height="16" viewBox="0 0 24 24" fill="none" aria-hidden="true">
                <circle cx="11" cy="11" r="6.4" stroke="currentColor" strokeWidth="1.8" />
                <path d="M16 16l4.2 4.2" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />
              </svg>
              <input
                autoFocus
                value={pickerQuery}
                spellCheck={false}
                placeholder="筛选开始菜单应用"
                onChange={(e) => setPickerQuery(e.target.value)}
              />
              {pickerQuery && (
                <button className="lp-clear" onClick={() => setPickerQuery("")}>
                  ×
                </button>
              )}
            </div>
            <div className="lp-picker-list">
              {pickerFiltered.length === 0 && (
                <div className="lp-pick-empty">没有匹配的开始菜单应用</div>
              )}
              {pickerFiltered.map((a) => {
                const added = hasPath(a.path);
                const hue = hueOf(a.name);
                return (
                  <div className="lp-pick-row" key={a.path}>
                    <span
                      className="lp-letter"
                      style={{
                        background: `linear-gradient(145deg, hsl(${hue} 52% 45%), hsl(${(hue + 40) % 360} 55% 30%))`,
                      }}
                    >
                      {(a.name || "?").charAt(0).toUpperCase()}
                    </span>
                    <span className="lp-pick-name">
                      <b>{a.name}</b>
                      <i title={a.path}>{a.path}</i>
                    </span>
                    <button
                      className="lp-pick-act"
                      disabled={added}
                      onClick={() => void addPaths([a.path])}
                    >
                      {added ? "已添加" : "添加"}
                    </button>
                  </div>
                );
              })}
            </div>
          </div>
        </div>
      )}

      {openBox && (
        <div className="lp-boxscrim">
          <div className="lp-boxview">
            <div className="lp-boxhead">
              {boxStack.length > 0 || boxTrail.length > 0 ? (
                <button
                  className="lp-boxback"
                  title="返回上一级"
                  onClick={() => void goBackBox()}
                >
                  ‹
                </button>
              ) : (
                <span />
              )}
              <div className="lp-search lp-boxsearch">
                <svg width="18" height="18" viewBox="0 0 24 24" fill="none" aria-hidden="true">
                  <circle cx="11" cy="11" r="6.4" stroke="currentColor" strokeWidth="1.8" />
                  <path
                    d="M16 16l4.2 4.2"
                    stroke="currentColor"
                    strokeWidth="1.8"
                    strokeLinecap="round"
                  />
                </svg>
                <input
                  ref={inputRef}
                  value={query}
                  spellCheck={false}
                  placeholder={`搜索「${openBox.title}」`}
                  onChange={(e) => {
                    setQuery(e.target.value);
                    setBoxPage(0);
                  }}
                />
                {query && (
                  <button
                    className="lp-clear"
                    title="清空"
                    onClick={() => {
                      setQuery("");
                      setBoxPage(0);
                      inputRef.current?.focus();
                    }}
                  >
                    ×
                  </button>
                )}
              </div>
              <div className="lp-addwrap" ref={boxAddRef}>
                <button
                  className={boxAddOpen ? "lp-btn lp-btn-add on" : "lp-btn lp-btn-add"}
                  onClick={() => setBoxAddOpen((v) => !v)}
                >
                  <span className="lp-plus">＋</span>
                  添加
                </button>
                {boxAddOpen && (
                  <div className="lp-menu" onContextMenu={(e) => e.preventDefault()}>
                    {!openBox.folder && (
                      <button
                        onClick={() => {
                          setBoxAddOpen(false);
                          void pickAppsForBox();
                        }}
                      >
                        添加应用
                      </button>
                    )}
                    <button
                      onClick={() => {
                        setBoxAddOpen(false);
                        void pickTabForBox(openBox);
                      }}
                    >
                      添加标签页
                    </button>
                    <div className="sep" />
                    <button
                      onClick={() => {
                        setBoxAddOpen(false);
                        void createChildBox(openBox);
                      }}
                    >
                      新建子盒子
                    </button>
                  </div>
                )}
              </div>
            </div>
            <div className="lp-picker-head">
              {boxStack.length > 0 || boxTrail.length > 0 ? (
                <button
                  className="lp-boxback"
                  title="返回上一级"
                  onClick={() => void goBackBox()}
                >
                  ‹
                </button>
              ) : (
                <span className="lp-boxbadge">盒子</span>
              )}
              <span>{openBox.title}</span>
              <button
                className="lp-x"
                title="隐藏启动台（盒子保持打开）"
                onClick={() => {
                  void getCurrentWebviewWindow().hide();
                }}
              >
                ×
              </button>
            </div>
            {(openBox.tabs?.length || 0) > 0 && (
              <div className="lp-boxtabs">
                {openBox.tabs?.map((tab) => (
                  <button
                    key={tab.folder}
                    className={boxPath === tab.folder ? "lp-boxtab on" : "lp-boxtab"}
                    title={`${tab.folder}\n右键删除标签页`}
                    onClick={() => {
                      setBoxStack([]);
                      setBoxPath(tab.folder);
                      void loadBoxEntries(tab.folder);
                    }}
                    onContextMenu={(e) => {
                      e.preventDefault();
                      if ((openBox.tabs?.length || 0) > 1) {
                        void removeTab(openBox, tab.folder);
                      }
                    }}
                  >
                    {tab.title}
                  </button>
                ))}
                <button
                  className="lp-boxtab lp-boxtab-add"
                  title="把文件夹添加为标签页"
                  onClick={() => void pickTabForBox(openBox)}
                >
                  ＋
                </button>
              </div>
            )}
            <div className="lp-boxpath">{boxPath || "手动添加的应用"}</div>
            {childBoxes.length > 0 && (
              <div className="lp-childrow">
                {childBoxes.map((child) => (
                  <button
                    key={child.id}
                    className="lp-childbox"
                    title={child.folder || child.title}
                    onClick={() => void openChildBox(child, openBox)}
                    onContextMenu={(e) => {
                      e.preventDefault();
                      e.stopPropagation();
                      setEntryCtx(null);
                      setBoxCtx({ x: e.clientX, y: e.clientY, box: child });
                    }}
                  >
                    <FolderGlyph size={38} />
                    <span>{child.title}</span>
                    <i>
                      {child.tabs?.length
                        ? `${child.tabs.length} 个标签`
                        : child.folder
                          ? "文件夹"
                          : `${child.items.length} 个应用`}
                    </i>
                  </button>
                ))}
              </div>
            )}
            {boxFiltered.length === 0 && childBoxes.length === 0 ? (
              <div className="lp-pick-empty">
                {openBox.folder ? "这个文件夹是空的" : "盒子里还没有应用"}
              </div>
            ) : (
              <div className="lp-boxgrid">
                {boxPageItems.map((entry) => (
                  <button
                    key={entry.path}
                    className="lp-tile"
                    title={entry.path}
                    onClick={() => {
                      if (entry.isDir && boxPath) {
                        setBoxStack((prev) => [...prev, boxPath]);
                        setBoxPath(entry.path);
                        void loadBoxEntries(entry.path);
                      } else {
                        void getCurrentWebviewWindow().hide();
                        void invoke("shell_open", { path: entry.path }).catch(() => undefined);
                      }
                    }}
                    onContextMenu={(e) => {
                      e.preventDefault();
                      e.stopPropagation();
                      if (!entry.isDir) return;
                      setBoxCtx(null);
                      setEntryCtx({
                        x: e.clientX,
                        y: e.clientY,
                        entry,
                        box: openBox,
                      });
                    }}
                  >
                    <span className="lp-ico">
                      <AppIcon
                        item={{ name: entry.name, path: entry.path, icon: entry.icon || "" }}
                        size={54}
                      />
                    </span>
                    <span className="lp-label">{entry.name}</span>
                  </button>
                ))}
              </div>
            )}
            <div className="lp-boxfoot">
              <div className="lp-pager">
                <button
                  title="上一页"
                  disabled={safeBoxPage <= 0}
                  onClick={() => setBoxPage(Math.max(0, safeBoxPage - 1))}
                >
                  ‹
                </button>
                <span className="lp-pages">
                  {safeBoxPage + 1} / {boxPages}
                </span>
                <button
                  title="下一页"
                  disabled={safeBoxPage >= boxPages - 1}
                  onClick={() => setBoxPage(Math.min(boxPages - 1, safeBoxPage + 1))}
                >
                  ›
                </button>
              </div>
            </div>
            <div className="lp-boxacts">
              {!openBox.folder && (
                <button className="lp-btn lp-btn-add" onClick={() => void pickAppsForBox()}>
                  添加应用
                </button>
              )}
              <button className="lp-btn" onClick={() => void createChildBox(openBox)}>
                新建子盒子
              </button>
              <button className="lp-btn" onClick={() => void pickTabForBox(openBox)}>
                添加标签页
              </button>
            </div>
          </div>
        </div>
      )}

      {entryCtx && (
        <div
          ref={entryCtxRef}
          className="lp-ctx"
          style={{
            left: Math.min(entryCtx.x, window.innerWidth - 224),
            top: Math.min(entryCtx.y, window.innerHeight - 220),
          }}
          onContextMenu={(e) => e.preventDefault()}
        >
          <button
            onClick={() => {
              const entry = entryCtx.entry;
              setEntryCtx(null);
              setBoxStack((prev) => [...prev, boxPath]);
              setBoxPath(entry.path);
              void loadBoxEntries(entry.path);
            }}
          >
            打开文件夹
          </button>
          <button
            onClick={() => {
              const entry = entryCtx.entry;
              setEntryCtx(null);
              void addTabToBox(entryCtx.box, entry.path);
            }}
          >
            作为标签页打开
          </button>
          <button
            onClick={() => {
              const entry = entryCtx.entry;
              setEntryCtx(null);
              void createChildBox(entryCtx.box, entry.path, entry.name);
            }}
          >
            转为盒子
          </button>
          <div className="sep" />
          <button
            onClick={() => {
              const entry = entryCtx.entry;
              setEntryCtx(null);
              void invoke("shell_reveal", { path: entry.path }).catch(() => undefined);
            }}
          >
            打开文件位置
          </button>
          <button
            onClick={() => {
              const entry = entryCtx.entry;
              setEntryCtx(null);
              void pinToDock(entry.path, entry.name);
            }}
          >
            添加到 Dock
          </button>
        </div>
      )}

      {ctx && (
        <div
          ref={ctxRef}
          className="lp-ctx"
          style={{
            left: Math.min(ctx.x, window.innerWidth - 212),
            top: Math.min(ctx.y, window.innerHeight - 224),
          }}
          onContextMenu={(e) => e.preventDefault()}
        >
          <button
            onClick={() => {
              const it = items.find((i) => i.path === ctx.path);
              if (it) openItem(it);
            }}
          >
            打开
          </button>
          <button
            onClick={() => {
              const it = items.find((i) => i.path === ctx.path);
              setCtx(null);
              if (!it) return;
              void invoke("shell_reveal", { path: it.path }).catch(() => undefined);
            }}
          >
            打开文件位置
          </button>
          <button
            onClick={() => {
              const it = items.find((i) => i.path === ctx.path);
              setCtx(null);
              if (!it) return;
              void createMappedBox(parentOf(it.path));
            }}
          >
            用所在文件夹创建映射盒子
          </button>
          <button
            onClick={() => {
              const it = items.find((i) => i.path === ctx.path);
              setCtx(null);
              if (it) void pinToDock(it.path, it.name);
            }}
          >
            添加到 Dock
          </button>
          <div className="sep" />
          <button
            className="danger"
            onClick={() => {
              const idx = items.findIndex((i) => i.path === ctx.path);
              if (idx >= 0) void removeAt(idx);
              else setCtx(null);
            }}
          >
            从启动台移除
          </button>
        </div>
      )}

      {boxCtx && (
        <div
          ref={boxCtxRef}
          className="lp-ctx"
          style={{
            left: Math.min(boxCtx.x, window.innerWidth - 212),
            top: Math.min(boxCtx.y, window.innerHeight - 150),
          }}
          onContextMenu={(e) => e.preventDefault()}
        >
          <button onClick={() => void openBoxView(boxCtx.box)}>打开盒子</button>
          <button
            onClick={() => {
              const box = boxCtx.box;
              setBoxCtx(null);
              void pickTabForBox(box);
            }}
          >
            添加标签页…
          </button>
          <button
            onClick={() => {
              const box = boxCtx.box;
              setBoxCtx(null);
              void createChildBox(box);
            }}
          >
            新建子盒子…
          </button>
          <button onClick={() => void renameBox(boxCtx.box)}>重命名</button>
          <div className="sep" />
          <button className="danger" onClick={() => void removeBox(boxCtx.box)}>
            删除盒子
          </button>
        </div>
      )}

      {dropActive && <div className="lp-drop">松开以添加到启动台</div>}
      {status && <div className="lp-toast">{status}</div>}
    </div>
  );
}

const root = document.getElementById("root");
if (root) createRoot(root).render(<Launchpad />);
