import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// `pnpm dev` proxies /api to `hrms serve` on port 7400.
export default defineConfig({
  plugins: [react()],
  server: { proxy: { "/api": "http://127.0.0.1:7400" } },
});
