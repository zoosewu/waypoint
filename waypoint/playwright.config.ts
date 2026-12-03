import { defineConfig } from "@playwright/test";

const port = Number(process.env.WAYPOINT_RENDER_PORT ?? 4173);
if (!Number.isInteger(port) || port < 1 || port > 65535) throw new Error("Invalid WAYPOINT_RENDER_PORT");
const baseURL = `http://127.0.0.1:${port}`;

export default defineConfig({
  testDir: "./src",
  testMatch: /.*render\.test\.pw\.ts$/,
  use: {
    baseURL,
    headless: true,
  },
  webServer: {
    command: `npm run preview -- --host 127.0.0.1 --port ${port} --strictPort`,
    url: baseURL,
    reuseExistingServer: false,
    timeout: 30000,
  },
});
