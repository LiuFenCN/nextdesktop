/**
 * Appearance boot: apply the material / motion / radius preset to this window.
 *
 * `src-tauri/src/theme.rs` owns the numbers; this only asks for the token map
 * it produces (`theme_get`) and writes each one with `setProperty`. It has to be
 * per-token rather than `style.cssText`, because several windows already carry
 * inline styles on `<html>`/`<body>` and a whole-attribute write would drop
 * them.
 *
 * Call once from every page entry. Importing it is not enough on its own —
 * `bootTheme()` is a side effect the entry has to trigger so the order relative
 * to React's first paint stays visible in the entry file.
 */
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

type Prefs = {
  material: "graphite" | "clear" | "solid" | "wallpaper";
  motion: "standard" | "calm" | "off";
  radius: "tight" | "standard" | "round";
};

type ThemeSnapshot = {
  prefs: Prefs;
  theme?: { id: string; name: string; dark: boolean };
  tokens: Record<string, string>;
};

let started = false;

function apply(snap: ThemeSnapshot) {
  const root = document.documentElement;
  for (const [name, value] of Object.entries(snap.tokens || {})) {
    root.style.setProperty(name, value);
  }
  // Two attributes the CSS keys off directly: motion="off" kills travel, and
  // material="wallpaper" is what lets the box plate keep a little wallpaper hue
  // the drained graphite deliberately throws away. `theme` is the document id —
  // a theme can hang extra rules off `[data-theme="ink"]` without touching the
  // token table.
  root.dataset.material = snap.prefs?.material ?? "graphite";
  root.dataset.motion = snap.prefs?.motion ?? "standard";
  root.dataset.radius = snap.prefs?.radius ?? "standard";
  root.dataset.theme = snap.theme?.id ?? "graphite";
  // `light` lets a rule opt out of the dark-only vocabulary (drop shadows,
  // inner highlights) where the token flip alone is not enough.
  root.dataset.scheme = snap.theme?.dark === false ? "light" : "dark";
}

export function bootTheme(opts?: { onChange?: (p: Prefs) => void }) {
  if (started) return;
  started = true;
  const pull = () =>
    invoke<ThemeSnapshot>("theme_get")
      .then((snap) => {
        apply(snap);
        opts?.onChange?.(snap.prefs);
        // One line per window boot. Without it a missed `theme_get` is
        // invisible: the CSS literals are the graphite default, so the page
        // still looks right and nothing ever says the preset never arrived.
        void invoke("page_log", {
          msg: `[theme] applied ${snap.theme?.id ?? "-"}/${snap.prefs?.material}/${snap.prefs?.motion}/${snap.prefs?.radius} tokens=${Object.keys(snap.tokens || {}).length}`,
        }).catch(() => undefined);
      })
      // A window that boots before the command is registered (dev HMR) should
      // still paint: the CSS literals are the graphite default.
      .catch(() => undefined);
  void pull();
  void listen<Prefs>("theme://changed", () => void pull()).catch(() => undefined);
}
