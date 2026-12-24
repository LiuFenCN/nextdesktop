// One desktop box, rendered inside its own frameless transparent window.
//
// Same Rainmeter-shaped split as the widgets: the window rectangle is the box,
// the wallpaper stays the shell's job, and every icon outside this rectangle
// keeps working. The page reuses the whole BoxesLayer machinery (selection,
// rename, context menu, tabs, drag-and-drop) restricted to this one box.
import { createRoot } from "react-dom/client";
import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { BoxesLayer } from "./boxes-layer";
import "./glass.css";

function BoxWindow() {
  const id = new URLSearchParams(location.search).get("id") ?? "";
  // Bumped when the appearance preset changes. `BoxView` is memoized on data
  // props alone, and the plate colours are composed into an inline background
  // at render time, so new tokens need a fresh mount to be painted.
  const [tick, setTick] = useState(0);

  // WebView pages default to an opaque canvas and an 8px body margin; both
  // would show as a plate around the glass panel.
  useEffect(() => {
    document.documentElement.style.background = "transparent";
    document.body.style.background = "transparent";
    document.body.style.margin = "0";
    document.body.style.overflow = "hidden";
    // The plate is `.nx-plate` (glass.css): the dock's own tone ramp, alpha and
    // rim. A page of its own does not inherit the tokens the main window got at
    // boot, so pull them here — otherwise every box would sit on the graphite
    // defaults while the dock follows the appearance preset.
    const apply = (tokens: Record<string, string>) => {
      for (const [k, v] of Object.entries(tokens)) {
        document.documentElement.style.setProperty(k, v);
      }
      setTick((t) => t + 1);
    };
    const fetchTheme = async () => {
      try {
        const r = await invoke<{ tokens?: Record<string, string> }>("theme_get");
        if (r?.tokens) apply(r.tokens);
      } catch {
        /* keep the glass.css defaults */
      }
    };
    void fetchTheme();
    const un = listen<{ tokens?: Record<string, string> }>("theme://changed", (e) => {
      if (e.payload?.tokens) apply(e.payload.tokens);
      else void fetchTheme();
    });
    return () => {
      void un.then((f) => f());
    };
  }, []);

  if (!id) return null;
  return (
    <div key={tick} style={{ width: "100%", height: "100%" }}>
      <BoxesLayer enabled only={id} surface={false} />
    </div>
  );
}

createRoot(document.getElementById("root")!).render(<BoxWindow />);
