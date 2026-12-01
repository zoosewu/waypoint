// WebdriverIO + tauri-driver 設定
// Windows CI attaches EdgeDriver to a dedicated Waypoint WebView2 profile.
import { execFileSync, spawn } from "node:child_process";
import { mkdtemp, rm } from "node:fs/promises";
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
      const listener = net.createServer();
      await new Promise((resolve, reject) => {
        listener.once("error", reject);
        listener.listen(Number(process.env.WAYPOINT_E2E_CDP_PORT ?? 0), "127.0.0.1", resolve);
      });
      const port = listener.address().port;
      await new Promise(resolve => listener.close(resolve));
      app = spawn(binary, [], {
        env: { ...process.env, WAYPOINT_DATA_DIR: path.join(profile, "notes"),
          WEBVIEW2_USER_DATA_FOLDER: profile, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port} --remote-debugging-address=127.0.0.1` },
        stdio: "inherit",
      });
      process.once("exit", () => { app?.kill(); tauriDriver?.kill(); });
      const deadline = Date.now() + 30000;
      let address;
      const details = new Map();
      while (!address && Date.now() < deadline) {
        if (app.exitCode !== null) throw new Error(`Waypoint exited before WebView2 startup: ${app.exitCode}`);
        for (const host of ["127.0.0.1", "[::1]"]) {
          try {
            const response = await fetch(`http://${host}:${port}/json/list`, { signal: AbortSignal.timeout(1500) });
            const pages = await response.json();
            if (pages.some(page => page.url.includes("view=list"))) {
              address = `${host}:${port}`;
              break;
            }
            details.set(host, pages.map(page => page.type).join(", "));
          } catch (error) { details.set(host, error.cause?.code ?? error.message); }
        }
        if (!address) await new Promise(resolve => setTimeout(resolve, 150));
      }
      if (!address) {
        try {
          execFileSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", `
            $browsers = @(Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe' AND ParentProcessId=${app.pid}")
            Write-Output "Waypoint WebView2 browser processes: $($browsers.Count)"
            foreach ($browser in $browsers) {
              $portArg = [regex]::Match($browser.CommandLine, '--remote-debugging-port=[0-9]+').Value
              $profileMatches = $browser.CommandLine -like ('*' + $env:WEBVIEW2_USER_DATA_FOLDER + '*')
              Write-Output "WebView2 pid=$($browser.ProcessId) portArg=$portArg testProfile=$profileMatches"
              Get-NetTCPConnection -State Listen -OwningProcess $browser.ProcessId -ErrorAction SilentlyContinue | Select-Object LocalAddress,LocalPort
            }
            foreach ($key in 'HKCU:', 'HKLM:') {
              Get-ItemProperty -LiteralPath "$key\\Software\\Policies\\Microsoft\\Edge" -ErrorAction SilentlyContinue | Select-Object PSPath,RemoteDebuggingAllowed,DeveloperToolsAvailability
            }
          `], { env: { ...process.env, WEBVIEW2_USER_DATA_FOLDER: profile }, stdio: "inherit", timeout: 15000 });
        } catch (error) { console.warn("WebView2 diagnostics:", error.message.split("\n")[0]); }
        throw new Error(`Waypoint CDP on port ${port} did not expose the list: ${JSON.stringify(Object.fromEntries(details))}`);
      }
      capabilities["ms:edgeOptions"].debuggerAddress = address;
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
