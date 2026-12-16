import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// Vite is configured for the Tauri v2 WebView: fixed dev port, no screen clear
// (so Rust build output stays visible), and a modern ES target.
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
  },
  build: {
    target: "es2021",
    outDir: "dist",
    emptyOutDir: true,
    sourcemap: false,
  },
});
