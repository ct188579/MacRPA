import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

// Tauri 期望固定端口，且不能自动切换
export default defineConfig({
  plugins: [react(), tailwindcss()],
  clearScreen: false,
  resolve: {
    alias: {
      "@": new URL("./src", import.meta.url).pathname,
    },
  },
  server: {
    port: 1420,
    strictPort: true,
    watch: {
      ignored: ["**/src-tauri/**", "**/crates/**", "**/target/**"],
    },
  },
  build: {
    target: "safari15",
    minify: "esbuild",
    sourcemap: false,
    rollupOptions: {
      output: {
        // 不常变的三块拆出去：react 生态、画布、动画。
        // 它们加起来体积大但极少改动，单独成块便于缓存，也避免单块过大告警。
        manualChunks: {
          react: ["react", "react-dom"],
          flow: ["@xyflow/react"],
          motion: ["motion/react"],
        },
      },
    },
  },
});
