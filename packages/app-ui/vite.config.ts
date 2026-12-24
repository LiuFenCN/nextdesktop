import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { resolve } from "node:path";

const root = resolve(import.meta.dirname);

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
  },
  build: {
    outDir: resolve(root, "dist"),
    emptyOutDir: true,
    rollupOptions: {
      input: {
        main: resolve(root, "index.html"),
        wallpaper: resolve(root, "wallpaper.html"),
        start: resolve(root, "start.html"),
        flyout: resolve(root, "flyout.html"),
        // One page per widget window (Rainmeter model), see widget_windows.rs.
        widget: resolve(root, "widget.html"),
        // One page per box window, see box_windows.rs.
        box: resolve(root, "box.html"),
        // The on-wallpaper control bar (bottom centre), see hud_window.rs.
        hud: resolve(root, "hud.html"),
      },
    },
  },
  resolve: {
    alias: {
      "@nextdesktop/shared": resolve(root, "../shared/src/index.ts"),
    },
  },
});
