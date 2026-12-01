import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

// In dev the Vite server proxies the daemon's public API; `--mode fixtures` needs no daemon.
const daemon = process.env.DESK_DAEMON ?? "http://127.0.0.1:8380";

export default defineConfig(({ mode }) => ({
  plugins: [react(), tailwindcss()],
  define: { __FIXTURES__: JSON.stringify(mode === "fixtures") },
  server: {
    port: 5173,
    proxy: mode === "fixtures" ? {} : { "/api": daemon, "/healthz": daemon },
  },
  build: { target: "es2023", sourcemap: false, chunkSizeWarningLimit: 400 },
  test: { environment: "jsdom", include: ["src/**/*.test.{ts,tsx}"] },
}));
