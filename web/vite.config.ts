import { defineConfig } from "vite";

export default defineConfig({
  server: {
    host: "127.0.0.1",
    port: 4325,
    proxy: {
      // Keep the browser's Host header: the server rejects writes whose Origin differs from it.
      "/api": { target: "http://127.0.0.1:4324", changeOrigin: false },
    },
  },
  build: {
    outDir: "dist",
    emptyOutDir: true,
    sourcemap: true,
  },
});
