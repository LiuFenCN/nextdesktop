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
        fx: resolve(root, "fx.html"),
        panel: resolve(root, "panel.html"),
        boxes: resolve(root, "boxes.html"),
        dock: resolve(root, "dock.html"),
        start: resolve(root, "start.html"),
      },
    },
  },
  resolve: {
    alias: {
      "@nexdesk/shared": resolve(root, "../shared/src/index.ts"),
    },
  },
});
