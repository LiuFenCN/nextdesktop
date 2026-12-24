// NextDesktop Launchpad — the dock's start button opens this full app grid:
// search, add, pages, drag-to-reorder, plus the box/mapping entries that used
// to live on the old start page. Rendered in the prewarmed transparent window
// (`start`) with its own liquid-glass panel.
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type React from "react";

import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { open } from "@tauri-apps/plugin-dialog";
import { toneOfLuma } from "@nextdesktop/shared";
import { createRoot } from "react-dom/client";
import "./glass.css";
import { bootTheme } from "./theme-boot";
import "./launchpad.css";
import { matchesFilter, type BoxFilter } from "./boxes/model";

void invoke("page_log", { msg: "launchpad module executed" }).catch(() => {});
window.onerror = (m, src2, line) => {
  void invoke("page_log", { msg: `onerror ${m} @${src2}:${line}` }).catch(() => {});
};
window.onunhandledrejection = (e) => {
  void invoke("page_log", { msg: `unhandledrejection ${e.reason}` }).catch(() => {});
};

type LauncherItem = { name: string; path: string; icon: string };
type MenuApp = { name: string; path: string };
type LaunchpadTab = { title: string; folder: string; filter?: string };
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
/** Viewport rect of whatever was right-clicked. Menus hang off it at a fixed
 *  offset instead of jumping to the pointer, so the same tile always opens its
 *  menu in the same relative place. */
type LpAnchor = { left: number; top: number; right: number; bottom: number };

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
/// How many *installed* apps a search may add on top of the placed tiles.
const INSTALLED_HITS = 21;

/// Launcher-style match score, higher wins, `null` = no match.
///
/// The search used `includes()` on the lowercased name, which misses the two
/// things people actually type in a launcher: the file stem instead of the
/// display name ("photoshop" vs "Adobe Photoshop 2024") and a run of initials
/// ("wps"). An exact/prefix/substring hit outranks a subsequence hit, and an
/// earlier match outranks a later one.
function matchScore(text: string, q: string): number | null {
  if (!q) return null;
  const t = text.toLowerCase();
  if (t === q) return 100;
  const at = t.indexOf(q);
  if (at === 0) return 90;
  if (at > 0) {
    const prev = t.charAt(at - 1);
    // A hit at a word/clause boundary reads as "the app starts here".
    const boundary = prev === " " || prev === "-" || prev === "_" || prev === "(" || prev === ".";
    return (boundary ? 78 : 60) - Math.min(at, 20);
  }
  // Subsequence: "wfy" finds "WinFY", "ps" finds "PhotoShop".
  let i = 0;
  for (let k = 0; k < t.length && i < q.length; k++) {
    if (t.charAt(k) === q.charAt(i)) i++;
  }
  return i === q.length ? 30 : null;
}

/// Best score over the display name and the file stem.
function itemScore(name: string, path: string, q: string): number | null {
  const stem = basename(path).replace(/\.[^.]+$/, "");
  const a = matchScore(name, q);
  const b = matchScore(stem, q);
  if (a === null) return b;
  if (b === null) return a;
  return Math.max(a, b);
}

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

function anchorOf(e: { currentTarget: Element }): LpAnchor {
  const r = e.currentTarget.getBoundingClientRect();
  return { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
}

function hueOf(text: string): number {
  let h = 0;
  for (let i = 0; i < text.length; i += 1) h = (h * 31 + text.charCodeAt(i)) % 360;
  return h;
}

function pad2(n: number): string {
  return String(n).padStart(2, "0");
}

/** Extracted icons keyed by shortcut path, for the life of this window.
 *
 *  The backend already caches the PNG on disk, but the page still asked for it
 *  again on every mount — one IPC per tile, resolved in submission order, which
 *  is why the grid filled in icon by icon and looked like it had no cache at
 *  all. `ICON_MISSING` remembers failed extractions so a `.url` the shell cannot
 *  resolve is not retried on every keystroke.
 */
const ICON_CACHE = new Map<string, string>();
const ICON_MISSING = new Set<string>();

/** A tile that fell back to a letter is invisible to the native log — six
 *  lines is enough to tell "backend returned nothing" from "the <img> could
 *  not load what the backend returned". */
let ICON_DIAG = 0;
function iconDiag(msg: string) {
  if (ICON_DIAG >= 6) return;
  ICON_DIAG += 1;
  void invoke("page_log", { msg }).catch(() => undefined);
}

/** Resolve a batch of icons once, eight at a time in the backend, and keep
 *  them. Returns nothing — callers re-render off the `iconRev` counter. */
async function prefetchIcons(paths: string[]): Promise<void> {  const need = Array.from(
    new Set(paths.filter((p) => p && !ICON_CACHE.has(p) && !ICON_MISSING.has(p))),
  );
  if (need.length === 0) return;
  for (const p of need) ICON_CACHE.set(p, ""); // in-flight marker: no duplicate batches
  try {
    const got = await invoke<string[]>("icons_for", { paths: need });
    need.forEach((p, i) => {
      const icon = got?.[i] ?? "";
      if (icon) ICON_CACHE.set(p, icon);
      else {
        ICON_CACHE.delete(p);
        ICON_MISSING.add(p);
      }
    });
  } catch {
    for (const p of need) ICON_CACHE.delete(p);
  }
}

/** Extracted shell icon, with a letter tile when extraction failed. */
function AppIcon({ item, size }: { item: LauncherItem; size: number }) {
  const cached = ICON_CACHE.get(item.path) || "";
  const [retry, setRetry] = useState(cached);
  const [broken, setBroken] = useState(false);
  // Bumped when a tile has to re-extract: `dock-icons/` is pruned on every
  // start, so a path that was valid when this page loaded can be gone by the
  // time the <img> asks for it. Non-zero also means "already retried once".
  const [bust, setBust] = useState(0);

  useEffect(() => {
    setRetry(ICON_CACHE.get(item.path) || "");
    setBroken(false);
    setBust(0);
  }, [item.path]);

  useEffect(() => {
    if (item.icon || broken) return;
    // `has`, not `get`: an in-flight batch parks an empty string here, and that
    // must count as "someone is already fetching it" so the tile does not fire a
    // duplicate single-path invoke behind the batch.
    if (ICON_CACHE.has(item.path)) {
      setRetry(ICON_CACHE.get(item.path) || "");
      return;
    }
    if (ICON_MISSING.has(item.path)) return;
    let live = true;
    void invoke<string>("icon_for_lnk", { path: item.path })
      .then((p) => {
        if (p) {
          ICON_CACHE.set(item.path, p);
          if (live) setRetry(p);
        } else {
          ICON_MISSING.add(item.path);
          iconDiag(`icon: empty for ${item.name} @ ${item.path}`);
        }
      })
      .catch((e) => iconDiag(`icon: invoke failed for ${item.name}: ${String(e)}`));
    return () => {
      live = false;
    };
  }, [item.icon, item.path, broken]);

  const src = item.icon || retry;
  if (src && !broken) {
    return (
      <img
        src={convertFileSrc(src) + (bust ? `?r=${bust}` : "")}
        alt=""
        draggable={false}
        onError={() => {
          iconDiag(`icon: img failed ${item.name} src=${src}`);
          if (item.icon || bust >= 1) {
            setBroken(true);
            return;
          }
          // The PNG was evicted from the disk cache after this page cached the
          // path, so the tile fell back to a letter for the whole session —
          // "图标没缓存似的". Drop the dead path, ask for a fresh extraction and
          // reload with a cache-buster (the 404 on the bare URL is cached).
          ICON_CACHE.delete(item.path);
          void invoke<string>("icon_for_lnk", { path: item.path })
            .then((p) => {
              if (!p) {
                ICON_MISSING.add(item.path);
                setBroken(true);
                return;
              }
              ICON_CACHE.set(item.path, p);
              setRetry(p);
              setBust(1);
            })
            .catch(() => setBroken(true));
        }}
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
        boxShadow: "inset 0 1px 0 rgba(var(--fg-rgb),.28), 0 3px 8px rgba(0,0,0,.3)",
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
        stroke="rgba(var(--fg-rgb),.55)"
        strokeWidth="1"
      />
      <path d="M10 22h28v14a2 2 0 0 1-2 2H12a2 2 0 0 1-2-2V22Z" fill="rgba(9,16,30,.18)" />
      <g fill="rgba(var(--fg-rgb),.9)">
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

// Remember the last folder tab the user picked per box, so reopening the
// launchpad lands on it instead of the creation-time default (always "Game").
const activeTabKey = (boxId: string) => `nextdesktop.launchpad.activeTab.${boxId}`;

function rememberTab(boxId: string | undefined, folder: string) {
  if (!boxId || !folder) return;
  try {
    window.localStorage.setItem(activeTabKey(boxId), folder);
  } catch {
    /* localStorage disabled — fall back to the box default */
  }
}

function seedTabFolder(box: LaunchpadBox): string {
  try {
    const saved = window.localStorage.getItem(activeTabKey(box.id)) || "";
    // Only honour a saved tab that still exists on this box.
    if (saved && (box.tabs ?? []).some((t) => t.folder === saved)) return saved;
  } catch {
    /* ignore */
  }
  return box.folder;
}

/** Windows path key: trailing separators and letter case are not meaningful,
 *  and the tab strip must not lose its indicator because the stored folder
 *  string differs by one of them ("看不出来选择到了谁"). */
function pathKey(p: string): string {
  return p.trim().replace(/[\\/]+$/, "").toLowerCase();
}

/** Whether a tab is the one on screen: its own folder, or a folder inside it
 *  (walking into a subfolder keeps the parent tab lit instead of clearing
 *  every highlight). */
function tabIsActive(boxPath: string, tabFolder: string): boolean {
  const a = pathKey(boxPath || "");
  const b = pathKey(tabFolder || "");
  if (!a || !b) return false;
  return a === b || a.startsWith(b + "\\");
}

/** The kind filter of the tab the launchpad is standing on. A desktop box tab
 *  carries the same `filter` its wallpaper twin uses, so the launchpad shows
 *  exactly what the box on the desktop shows instead of the whole folder. */
function tabFilterOf(box: LaunchpadBox | null, folder: string): BoxFilter {
  const f = (box?.tabs ?? []).find((t) => t.folder === folder)?.filter;
  return (f || "") as BoxFilter;
}

export function Launchpad() {  const [items, setItems] = useState<LauncherItem[]>([]);
  const [query, setQuery] = useState("");
  const [page, setPage] = useState(0);
  const [status, setStatus] = useState("");
  const [addOpen, setAddOpen] = useState(false);
  const [pickerOpen, setPickerOpen] = useState(false);
  const [pickerApps, setPickerApps] = useState<MenuApp[]>([]);
  const [pickerQuery, setPickerQuery] = useState("");
  /// Keyboard cursor over the search results (index into `shown`).
  const [hit, setHit] = useState(0);
  const [ctx, setCtx] = useState<{ anchor: LpAnchor; path: string } | null>(null);
  const [dragFrom, setDragFrom] = useState<number | null>(null);
  const [dragOver, setDragOver] = useState<number | null>(null);
  const [dropActive, setDropActive] = useState(false);
  const [boxes, setBoxes] = useState<LaunchpadBox[]>([]);
  const [openBox, setOpenBox] = useState<LaunchpadBox | null>(null);
  const [boxPath, setBoxPath] = useState("");
  const [boxTabFilter, setBoxTabFilter] = useState<BoxFilter>("");
  const [boxStack, setBoxStack] = useState<string[]>([]);
  const [boxTrail, setBoxTrail] = useState<LaunchpadBox[]>([]);
  const [boxEntries, setBoxEntries] = useState<BoxEntry[]>([]);
  const [boxPage, setBoxPage] = useState(0);
  const [boxAddOpen, setBoxAddOpen] = useState(false);
  const [boxCtx, setBoxCtx] = useState<{ anchor: LpAnchor; box: LaunchpadBox } | null>(null);
  const [corners, setCorners] = useState<CornerPayload | null>(null);
  const [entryCtx, setEntryCtx] = useState<{
    anchor: LpAnchor;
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

  // Showing the window fires `start-refresh` *and* a focus change in the same
  // frame; both used to re-list the launchpad and every app icon, so the first
  // paint paid for the whole read twice. One debounced read covers both.
  const reloadTimer = useRef(0);
  const reloadSoon = useCallback(() => {
    window.clearTimeout(reloadTimer.current);
    reloadTimer.current = window.setTimeout(() => void reload(), 90);
  }, [reload]);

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
  const homeSearch = openBox ? "" : search;
  const filtered = useMemo(() => {
    if (!homeSearch) return items;
    return items.filter(
      (it) =>
        it.name.toLowerCase().includes(homeSearch) ||
        it.path.toLowerCase().includes(homeSearch),
    );
  }, [items, homeSearch]);
  const visibleBoxes = useMemo(() => {
    const roots = boxes.filter((b) => !b.parentId);
    if (!homeSearch) return roots;
    return roots.filter((b) => b.title.toLowerCase().includes(homeSearch));
  }, [boxes, homeSearch]);

  // A launcher search should reach every installed app, not only the handful
  // that were dragged in here. The list is walked by the shell once, on the
  // first keystroke, and never while the box is idle on screen.
  const [allApps, setAllApps] = useState<MenuApp[] | null>(null);
  // Bumped once the batch icon pass lands, so the grid re-renders and the tiles
  // read `ICON_CACHE` instead of waiting for their own single-tile invoke.
  const [iconRev, setIconRev] = useState(0);
  useEffect(() => {
    if (!homeSearch || allApps) return;
    let live = true;
    invoke<MenuApp[]>("start_menu_apps")
      .then((r) => {
        if (!live) return;
        const list = Array.isArray(r) ? r : [];
        setAllApps(list);
        // Warm the icons before the grid needs them: one batched call beats
        // ~200 single invokes, and the tiles come up complete instead of
        // filling in one by one.
        void prefetchIcons(list.map((a) => a.path)).then(() => live && setIconRev((n) => n + 1));
      })
      .catch(() => {
        if (live) setAllApps([]);
      });
    return () => {
      live = false;
    };
  }, [allApps, homeSearch]);

  /// What the grid shows: the placed items in order, or — while searching —
  /// those items plus installed apps that were never placed here, best match
  /// first so Enter picks the likeliest one.
  const shown = useMemo(() => {
    if (!homeSearch) return filtered;
    const placed = filtered
      .map((it) => ({ it, s: itemScore(it.name, it.path, homeSearch) ?? 1 }))
      .sort((a, b) => b.s - a.s)
      .map((p) => p.it);
    const seen = new Set(placed.map((it) => it.path.toLowerCase()));
    const extra = (allApps ?? [])
      .map((a) => ({ a, s: itemScore(a.name, a.path, homeSearch) }))
      .filter((x) => x.s !== null && !seen.has(x.a.path.toLowerCase()))
      .sort((x, y) => (y.s as number) - (x.s as number))
      .slice(0, INSTALLED_HITS)
      .map((x) => ({ name: x.a.name, path: x.a.path, icon: "" }));
    return [...placed, ...extra];
  }, [allApps, filtered, homeSearch]);

  const childBoxes = useMemo(() => {
    if (!openBox) return [];
    return boxes.filter((b) => b.parentId === openBox.id);
  }, [boxes, openBox]);

  const pages = Math.max(1, Math.ceil(shown.length / PAGE_SIZE));
  const safePage = Math.min(page, pages - 1);
  const offset = search ? 0 : safePage * PAGE_SIZE;
  // A new query starts the cursor at the best hit again.
  useEffect(() => {
    setHit(0);
  }, [homeSearch]);
  const boxFiltered = useMemo(() => {
    const byKind = boxTabFilter
      ? boxEntries.filter((e) => matchesFilter(e as never, boxTabFilter))
      : boxEntries;
    if (!search) return byKind;
    return byKind.filter(
      (e) =>
        e.name.toLowerCase().includes(search) ||
        e.path.toLowerCase().includes(search),
    );
  }, [boxEntries, boxTabFilter, search]);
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
  // 重复显示事件沿用正在播放的入场，不为重播强制读取布局。
  const rootRef = useRef<HTMLDivElement | null>(null);
  const enterTimer = useRef(0);
  const playEnter = useCallback(() => {
    const el = rootRef.current;
    if (!el || el.classList.contains("lp-in") || document.documentElement.dataset.motion === "off" ||
        window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    window.clearTimeout(enterTimer.current);
    el.classList.add("lp-in");
    enterTimer.current = window.setTimeout(() => el.classList.remove("lp-in"), 620);
  }, []);

  // The dock's start button asks for a fresh view every time it shows us.
  useEffect(() => {
    const un = getCurrentWebviewWindow().listen("nextdesktop://start-refresh", () => {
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
      reloadSoon();
      window.setTimeout(() => inputRef.current?.focus(), 80);
    });
    return () => {
      void un.then((f) => f());
    };
  }, [reloadSoon, playEnter]);

  // The window is prewarmed and hidden; refresh + refocus whenever it comes
  // back, including the first GPU paint after a cold warm-up.
  useEffect(() => {
    const focus = () => window.setTimeout(() => inputRef.current?.focus(), 60);
    const onVis = () => {
      if (document.visibilityState === "visible") {
        reloadSoon();
        focus();
      }
    };
    document.addEventListener("visibilitychange", onVis);
    const un = getCurrentWebviewWindow().onFocusChanged(({ payload }) => {
      if (payload) {
        reloadSoon();
        focus();
      }
    });
    return () => {
      document.removeEventListener("visibilitychange", onVis);
      void un.then((f) => f());
    };
  }, [reloadSoon]);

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
  // desktop outside is NextDesktop's own non-activating wallpaper window, so the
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

  const loadBoxEntries = useCallback(async (path: string, filter: BoxFilter = "") => {
    setBoxTabFilter(filter);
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
        const seed = seedTabFolder(box);
        setBoxPath(seed);
        await loadBoxEntries(seed, tabFilterOf(box, seed));
      } else {
        setBoxPath("");
        setBoxTabFilter("");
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
        const seed = seedTabFolder(box);
        setBoxPath(seed);
        await loadBoxEntries(seed, tabFilterOf(box, seed));
      } else {
        setBoxPath("");
        setBoxTabFilter("");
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
      await loadBoxEntries(parent, tabFilterOf(openBox, parent));
      return;
    }
    const parent = boxTrail[boxTrail.length - 1];
    if (!parent) return;
    setBoxTrail(boxTrail.slice(0, -1));
    setOpenBox(parent);
    const seed = seedTabFolder(parent);
    setBoxPath(seed);
    if (parent.folder) await loadBoxEntries(seed, tabFilterOf(parent, seed));
    else {
      setBoxTabFilter("");
      setBoxEntries(entriesFromItems(parent.items));
    }
  }, [boxStack, boxTrail, loadBoxEntries, openBox]);

  // The launchpad *is* the open box. Keep one active whenever boxes exist so
  // there is no tile/empty page between the user and the box contents.
  useEffect(() => {
    if (boxes.length === 0) {
      if (openBox) setOpenBox(null);
      window.localStorage.removeItem("nextdesktop.launchpad.activeBox");
      return;
    }
    if (openBox && boxes.some((b) => b.id === openBox.id)) return;
    let remembered = "";
    try {
      remembered = window.localStorage.getItem("nextdesktop.launchpad.activeBox") || "";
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
      window.localStorage.setItem("nextdesktop.launchpad.activeBox", openBox.id);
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
          await loadBoxEntries(folder, tabFilterOf(r.box, folder));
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
          if (r.box.folder) await loadBoxEntries(r.box.folder, tabFilterOf(r.box, r.box.folder));
          else {
            setBoxTabFilter("");
            setBoxEntries(entriesFromItems(r.box.items));
          }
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
      const cur = tabs.findIndex((t) => tabIsActive(boxPath, t.folder));
      const from = cur < 0 ? 0 : cur;
      const next = (from + dir + tabs.length) % tabs.length;
      setBoxStack([]);
      setBoxPath(tabs[next].folder);
      rememberTab(openBox?.id, tabs[next].folder);
      void loadBoxEntries(tabs[next].folder, tabFilterOf(openBox, tabs[next].folder));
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
      // Launcher keys while the caret is in the search box: ↓/↑ walk the hits
      // (crossing pages as needed) and Enter launches the highlighted one, so
      // "type, ↓, Enter" works without touching the mouse.
      if (
        !openBox &&
        homeSearch &&
        (e.key === "ArrowDown" || e.key === "ArrowUp" || e.key === "Enter")
      ) {
        if (e.key === "Enter") {
          const pick = shown[Math.min(hit, Math.max(0, shown.length - 1))];
          if (pick) {
            e.preventDefault();
            openItem(pick);
          }
          return;
        }
        e.preventDefault();
        const n = shown.length;
        if (n > 0) {
          const next = e.key === "ArrowDown" ? (hit + 1) % n : (hit - 1 + n) % n;
          setHit(next);
          setPage(Math.floor(next / PAGE_SIZE));
        }
        return;
      }
      // Tab / Shift+Tab walk the open box's folder tabs ("App | Work | Game"),
      // the strip the user otherwise clicks. This has to come *before* the
      // `typing` bail-out: the search field takes focus when the launchpad
      // opens, so the first Tab used to escape the field and land on the
      // "＋添加" button instead of switching tabs. Only swallowed when a
      // multi-tab box is open, so Tab still moves focus everywhere else.
      if (e.key === "Tab" && !e.ctrlKey && !e.altKey && !e.metaKey) {
        if (cycleBoxTab(e.shiftKey ? -1 : 1)) {
          e.preventDefault();
          return;
        }
      }
      if (typing) return;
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
  }, [addOpen, boxAddOpen, boxCtx, closeWindow, ctx, cycleBoxTab, flipBoxPage, flipPage, hit, homeSearch, openBox, openItem, pickerOpen, shown]);

  useEffect(() => {
    return () => {
      window.clearTimeout(enterTimer.current);
      window.clearTimeout(reloadTimer.current);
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
        {!openBox && <>
        <div className="lp-glass" />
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
                    setBoxCtx({ anchor: anchorOf(e), box });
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
          {shown.length === 0 && boxes.length === 0 ? (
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
            <div
              className="lp-grid"
              // Re-keyed per (tab, page, mode): the page turn plays once on the
              // grid instead of thirty separate tile entrances, and the tab
              // strip, the search field and the pager below stay put.
              key={`${boxTabFilter}|${safePage}|${search ? "s" : "n"}`}
              data-icon-rev={iconRev}
            >
              {shown.slice(safePage * PAGE_SIZE, (safePage + 1) * PAGE_SIZE).map((it, i) => {
                const index = offset + i;
                const classes = ["lp-tile"];
                if (dragFrom === index) classes.push("dragging");
                if (dragOver === index && dragFrom !== null && dragFrom !== index) classes.push("over");
                // The keyboard cursor of a launcher search: ↓/↑ move it, Enter
                // launches it (see the key handler).
                if (search && safePage * PAGE_SIZE + i === hit) classes.push("sel");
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
                      setCtx({ anchor: anchorOf(e), path: it.path });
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
            {search ? `找到 ${shown.length} 项` : "拖动图标可排序 · 拖到两侧可翻页 · 拖入文件可添加"}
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
        </>}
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
                    className={tabIsActive(boxPath, tab.folder) ? "lp-boxtab on" : "lp-boxtab"}
                    aria-current={tabIsActive(boxPath, tab.folder) ? "page" : undefined}
                    title={`${tab.folder}\n右键删除标签页`}
                    onClick={() => {
                      setBoxStack([]);
                      setBoxPath(tab.folder);
                      rememberTab(openBox.id, tab.folder);
                      void loadBoxEntries(tab.folder, tabFilterOf(openBox, tab.folder));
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
                      setBoxCtx({ anchor: anchorOf(e), box: child });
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
                      // Every tile gets the menu — the folder-only branch
                      // meant right-clicking an app did nothing at all, which
                      // is exactly what "图标右键怎么没有菜单" reports. The row
                      // set differs by kind further down.
                      setBoxCtx(null);
                      setEntryCtx({
                        anchor: anchorOf(e),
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
        <LpMenu
          anchor={entryCtx.anchor}
          path={entryCtx.entry.path}
          innerRef={entryCtxRef}
          onClose={() => setEntryCtx(null)}
          loadingHint={entryCtx.entry.isDir ? "正在读取文件夹菜单…" : "正在读取菜单…"}
          extra={
            entryCtx.entry.isDir
              ? [
                  {
                    label: "在启动台打开文件夹",
                    run: () => {
                      const entry = entryCtx.entry;
                      setBoxStack((prev) => [...prev, boxPath]);
                      setBoxPath(entry.path);
                      void loadBoxEntries(entry.path);
                    },
                  },
                  { sep: true },
                  {
                    label: "作为标签页打开",
                    run: () => void addTabToBox(entryCtx.box, entryCtx.entry.path),
                  },
                  {
                    label: "转为盒子",
                    run: () => void createChildBox(entryCtx.box, entryCtx.entry.path, entryCtx.entry.name),
                  },
                  { sep: true },
                  {
                    label: "添加到 Dock",
                    run: () => void pinToDock(entryCtx.entry.path, entryCtx.entry.name),
                  },
                ]
              : [
                  {
                    label: "打开",
                    run: () => {
                      const entry = entryCtx.entry;
                      void getCurrentWebviewWindow().hide();
                      void invoke("shell_open", { path: entry.path }).catch(() => undefined);
                    },
                  },
                  { sep: true },
                  {
                    label: "添加到 Dock",
                    run: () => void pinToDock(entryCtx.entry.path, entryCtx.entry.name),
                  },
                  {
                    label: "用所在文件夹创建映射盒子",
                    run: () => void createMappedBox(parentOf(entryCtx.entry.path)),
                  },
                ]
          }
        />
      )}

      {ctx && (
        <LpMenu
          anchor={ctx.anchor}
          path={ctx.path}
          innerRef={ctxRef}
          onClose={() => setCtx(null)}
          extra={[
            {
              label: "用所在文件夹创建映射盒子",
              run: () => {
                const it = items.find((i) => i.path === ctx.path);
                if (it) void createMappedBox(parentOf(it.path));
              },
            },
            {
              label: "添加到 Dock",
              run: () => {
                const it = items.find((i) => i.path === ctx.path);
                if (it) void pinToDock(it.path, it.name);
              },
            },
            { sep: true },
            {
              label: "从启动台移除",
              danger: true,
              run: () => {
                const idx = items.findIndex((i) => i.path === ctx.path);
                if (idx >= 0) void removeAt(idx);
              },
            },
          ]}
        />
      )}

      {boxCtx && (
        <LpMenu
          anchor={boxCtx.anchor}
          path={boxCtx.box.folder || undefined}
          innerRef={boxCtxRef}
          onClose={() => setBoxCtx(null)}
          loadingHint="正在读取盒子菜单…"
          extra={[
            { label: "在启动台打开盒子", run: () => void openBoxView(boxCtx.box) },
            { sep: true },
            { label: "添加标签页…", run: () => void pickTabForBox(boxCtx.box) },
            { label: "新建子盒子…", run: () => void createChildBox(boxCtx.box) },
            { label: "重命名盒子", run: () => void renameBox(boxCtx.box) },
            { label: "删除盒子", danger: true, run: () => void removeBox(boxCtx.box) },
          ]}
        />
      )}

      {dropActive && <div className="lp-drop">松开以添加到启动台</div>}
      {status && <div className="lp-toast">{status}</div>}
    </div>
  );
}

/// One entry of the tree `shell_context_verbs` returns.
type NativeVerb = {
  offset: number;
  verb: string;
  label: string;
  separator: boolean;
  disabled: boolean;
  children: NativeVerb[];
};

type LpMenuEntry = { label: string; run: () => void; danger?: boolean } | { sep: true };

/// The launchpad's right-click menu, backed by the *real* Windows shell menu.
///
/// The hand-written list ("打开 / 打开文件位置 / 添加到 Dock …") was the whole
/// menu before, so every Explorer verb — 打开方式, 发送到, 属性, 7-Zip, 复制/剪切,
/// any shell extension — simply did not exist here, and the entries that did
/// exist were in a different order with different wording than every other
/// Windows menu. Now the native `IContextMenu` tree is rendered as-is (labels
/// come from the OS, already localised), and the launchpad's own commands follow
/// below a separator. Verbs are invoked through the shell, so dialogs and
/// extensions behave exactly as in Explorer.
function LpMenu({
  anchor,
  path,
  innerRef,
  onClose,
  extra,
  loadingHint,
}: {
  anchor: LpAnchor;
  path?: string;
  innerRef: { current: HTMLDivElement | null };
  onClose: () => void;
  extra: LpMenuEntry[];
  loadingHint?: string;
}) {
  const [verbs, setVerbs] = useState<NativeVerb[] | null>(null);
  const [sub, setSub] = useState<number | null>(null);
  // Which side the submenu opens on. Decided per row from the plate's own rect:
  // a submenu always to the right would be cut off whenever the tile sits near
  // the window's right edge.
  const [subLeft, setSubLeft] = useState(false);

  useEffect(() => {
    setSub(null);
    setVerbs(path ? null : []);
    if (!path) return;
    let alive = true;
    invoke<NativeVerb[]>("shell_context_verbs", { path })
      .then((v) => {
        if (alive) setVerbs(v ?? []);
      })
      .catch(() => {
        if (alive) setVerbs([]);
      });
    return () => {
      alive = false;
    };
  }, [path]);

  const runVerb = (v: NativeVerb) => {
    onClose();
    if (!path) return;
    void invoke("shell_invoke_verb", { path, offset: v.offset, verb: v.verb }).catch(() => undefined);
  };

  // Hangs off the clicked tile at a fixed offset — `right + 8`, top aligned
  // with the tile — instead of following the pointer. A menu that opened at the
  // cursor landed a few pixels differently every time and could straddle the
  // tile it belonged to; the dock's menus read as "attached" for exactly this
  // reason, and this is the same rule.
  const MENU_W = 226;
  const rows = (verbs?.length ?? 4) + extra.length;
  const estH = Math.min(rows * 34 + 26, 460);
  let left = anchor.right + 8;
  if (left + MENU_W > window.innerWidth - 8) left = anchor.left - MENU_W - 8;
  left = Math.max(8, Math.min(left, window.innerWidth - MENU_W - 8));
  const top = Math.max(8, Math.min(anchor.top - 6, window.innerHeight - estH - 8));

  return (
    <div
      className="lp-ctx"
      ref={innerRef}
      style={{ left, top }}
      onContextMenu={(e) => e.preventDefault()}
    >
      {verbs === null && (
        <div className="lp-ctx__group">{loadingHint ?? "正在读取系统菜单…"}</div>
      )}
      {verbs?.map((v, i) => {
        if (v.separator) return <div className="sep" key={i} />;
        const kids = v.children.length > 0;
        return (
          <div
            key={i}
            className="lp-ctx__row"
            onMouseEnter={(ev) => {
              if (!kids) return;
              const r = ev.currentTarget.getBoundingClientRect();
              setSubLeft(r.right + 200 > window.innerWidth - 8);
              setSub(i);
            }}
            onMouseLeave={() => {
              if (kids) setSub((s) => (s === i ? null : s));
            }}
          >
            <button
              disabled={v.disabled}
              onClick={() => (kids ? setSub(sub === i ? null : i) : runVerb(v))}
            >
              {v.label}
              {kids && <span className="lp-ctx__chev">›</span>}
            </button>
            {kids && sub === i && (
              <div className={"lp-ctx__sub" + (subLeft ? " lp-ctx__sub--left" : "")}>
                {v.children.map((c, j) =>
                  c.separator ? (
                    <div className="sep" key={j} />
                  ) : (
                    <button key={j} disabled={c.disabled} onClick={() => runVerb(c)}>
                      {c.label}
                    </button>
                  ),
                )}
              </div>
            )}
          </div>
        );
      })}
      {verbs && verbs.length > 0 && <div className="sep" />}
      {extra.map((e, i) =>
        "sep" in e ? (
          <div className="sep" key={`s${i}`} />
        ) : (
          <button
            key={`x${i}`}
            className={e.danger ? "danger" : undefined}
            onClick={() => {
              onClose();
              e.run();
            }}
          >
            {e.label}
          </button>
        ),
      )}
    </div>
  );
}

const root = document.getElementById("root");
if (root) createRoot(root).render(<Launchpad />);
bootTheme();
