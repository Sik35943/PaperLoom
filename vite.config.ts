import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: {
      ignored: ["**/src-tauri/**", "**/sidecar-py/**", "**/.toolchain/**"],
    },
  },
  optimizeDeps: {
    include: ["pdfjs-dist"],
  },
  build: {
    target: "es2022",
    chunkSizeWarningLimit: 2000,
  },
});
