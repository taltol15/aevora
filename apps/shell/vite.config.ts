import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// In development the OS runs on Vite and Aevora Cloud on :8787. Forwarding
// /api keeps them on one origin, the same as in production where the cloud
// serves the built OS itself.
const cloud = process.env.AEVORA_CLOUD_URL ?? "http://localhost:8787";

export default defineConfig({
  plugins: [react()],
  server: {
    host: true,
    port: 5173,
    proxy: {
      "/api": { target: cloud, changeOrigin: false, ws: true },
    },
  },
  preview: {
    proxy: {
      "/api": { target: cloud, changeOrigin: false, ws: true },
    },
  },
});
