// WebdriverIO + tauri-driver 設定
// Windows CI attaches EdgeDriver to a dedicated Waypoint WebView2 profile.
import { spawn } from "node:child_process";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import path from "node:path";
import os from "node:os";
import net from "node:net";

async function waitForPort(port, host, timeoutMs) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const ok = await new Promise((resolve) => {
      const sock = net.connect(port, host);
      sock.once("connect", () => { sock.end(); resolve(true); });
      sock.once("error", () => resolve(false));
    });
    if (ok) return;
    await new Promise((r) => setTimeout(r, 200));
  }
  throw new Error(`tauri-driver did not listen on ${host}:${port} within ${timeoutMs}ms`);
}

let tauriDriver;
let app;
let profile;
const attachWebView = process.platform === "win32" && Boolean(process.env.WAYPOINT_NATIVE_DRIVER);

const binary = process.env.WAYPOINT_BINARY;
if (!binary) throw new Error("WAYPOINT_BINARY env var is required");

const tauriDriverBin = path.join(
  os.homedir(),
  ".cargo",
  "bin",
  process.platform === "win32" ? "tauri-driver.exe" : "tauri-driver",
);

export const config = {
  runner: "local",
  specs: ["./specs/**/*.spec.js"],
  maxInstances: 1,
  capabilities: [
    {
      maxInstances: 1,
      ...(attachWebView ? {
        browserName: "MicrosoftEdge",
        "ms:edgeOptions": { debuggerAddress: "127.0.0.1:0" },
        "wdio:enforceWebDriverClassic": true,
      } : { "tauri:options": { application: binary } }),
    },
  ],
  hostname: "127.0.0.1",
  port: 4444,
  logLevel: "info",
  framework: "mocha",
  mochaOpts: { ui: "bdd", timeout: 60_000 },
  reporters: ["spec"],
  waitforTimeout: 15_000,

  async beforeSession(_config, capabilities) {
    // 讓 Tauri 自動開列表視窗（tray-only 啟動不會建 WebView）
    process.env.WAYPOINT_E2E = "1";
    if (attachWebView) {
      profile = await mkdtemp(path.join(os.tmpdir(), "waypoint-wdio-"));
      // Let WebView2 choose the debug port and read it from its own isolated profile.
      app = spawn(binary, [], {
        env: { ...process.env, WAYPOINT_DATA_DIR: path.join(profile, "notes"),
          WEBVIEW2_USER_DATA_FOLDER: profile, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: "--remote-debugging-port=0" },
        stdio: "inherit",
      });
      process.once("exit", () => { app?.kill(); tauriDriver?.kill(); });
      const deadline = Date.now() + 30000;
      let port;
      while (Date.now() < deadline) {
        if (app.exitCode !== null) throw new Error(`Waypoint exited before WebView2 startup: ${app.exitCode}`);
        try {
          port = Number((await readFile(path.join(profile, "EBWebView", "DevToolsActivePort"), "utf8")).split("\n")[0]);
          const pages = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
          if (pages.some(page => page.url.includes("view=list"))) break;
        } catch { /* The runtime creates its profile during startup. */ }
        port = undefined;
        await new Promise(resolve => setTimeout(resolve, 150));
      }
      if (!port) throw new Error("The Waypoint list WebView did not become ready");
      capabilities["ms:edgeOptions"].debuggerAddress = `127.0.0.1:${port}`;
      tauriDriver = spawn(process.env.WAYPOINT_NATIVE_DRIVER, ["--port=4444"], { stdio: "inherit" });
      await waitForPort(4444, "127.0.0.1", 20000);
      return;
    }

    // WAYPOINT_NATIVE_DRIVER 顯式指定 msedgedriver/chromedriver 路徑，避免 tauri-driver
    // 從 PATH 撿到 runner 自帶的舊版（windows-latest 上 msedgedriver 148 vs Edge 147 不匹配）。
    const tauriDriverArgs = [];
    if (process.env.WAYPOINT_NATIVE_DRIVER) {
      tauriDriverArgs.push("--native-driver", process.env.WAYPOINT_NATIVE_DRIVER);
    }
    tauriDriver = spawn(tauriDriverBin, tauriDriverArgs, {
      stdio: [null, process.stdout, process.stderr],
      env: process.env,
    });

    tauriDriver.on("error", (err) => {
      console.error("[tauri-driver] spawn error:", err);
    });

    // spawn 是非同步的；第一個 spec 常在 port 4444 還沒 bind 前就 connect → ECONNREFUSED
    await waitForPort(4444, "127.0.0.1", 20_000);
  },

  async afterSession() {
    app?.kill();
    if (tauriDriver && !tauriDriver.killed) tauriDriver.kill();
    if (profile && path.dirname(profile) === os.tmpdir() && path.basename(profile).startsWith("waypoint-wdio-")) {
      await rm(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }).catch(error => console.warn(error.message));
    }
  },
};
