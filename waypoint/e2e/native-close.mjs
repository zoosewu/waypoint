// Real Windows WM_CLOSE + WebView2 test; no tauri-driver or EdgeDriver required.
import { chromium, expect } from '@playwright/test';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, mkdtemp, writeFile, readFile, rmdir } from 'node:fs/promises';
import net from 'node:net';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import readline from 'node:readline';

if (process.platform !== 'win32') throw new Error('This test requires Windows/WebView2.');
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const binary = path.resolve(process.env.WAYPOINT_BINARY ?? path.join(root, 'src-tauri/target/debug/waypoint.exe'));
await mkdir(path.join(root, '../.tools'), { recursive: true });
const artifacts = await mkdtemp(path.join(root, '../.tools/native-close-'));

async function freePort() {
  const server = net.createServer();
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const port = server.address().port;
  await new Promise(resolve => server.close(resolve));
  return port;
}

async function runCase(mode) {
  const failFirst = mode !== 'success';
  const settingsFailure = mode === 'settings-retry';
  const data = path.join(artifacts, mode);
  const id = 'native-close-note';
  const noteDir = path.join(data, 'global', id);
  await mkdir(noteDir, { recursive: true });
  await writeFile(path.join(noteDir, 'content.md'), '# Original\nNative body');
  await writeFile(path.join(noteDir, 'settings.json'), JSON.stringify({
    fontSize: 19, opacity: 0.8, passthrough: false, hotkey: 'LegacyKey', future: { keep: true },
  }));
  await writeFile(path.join(data, 'app_session.json'), JSON.stringify({ openNotes: [{ noteId: id, contextId: null }], listOpen: false }));
  const port = await freePort();
  const app = spawn(binary, [], {
    windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'],
    env: { ...process.env, WAYPOINT_DATA_DIR: data,
      WEBVIEW2_USER_DATA_FOLDER: path.join(data, 'webview'),
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port} --remote-debugging-address=127.0.0.1 --log-file="${path.join(data, 'webview-debug.log')}"` },
  });
  let logs = '';
  let spawnError;
  const appExited = new Promise(resolve => {
    app.once('exit', resolve);
    app.once('error', error => { spawnError = error; resolve(); });
  });
  app.stdout.on('data', chunk => { logs += chunk; });
  app.stderr.on('data', chunk => { logs += chunk; });
  let browser, helper;
  try {
    await expect(async () => {
      if (spawnError) throw spawnError;
      if (app.exitCode !== null) throw new Error(`App exited before CDP was ready: ${logs}`);
      browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, { timeout: 1000 });
    }).toPass({ timeout: 30000 });
    const context = browser.contexts()[0];
    await expect.poll(() => context.pages().some(page => page.url().includes('noteId=')), { timeout: 15000 }).toBe(true);
    const page = context.pages().find(page => page.url().includes('noteId='));
    await expect(page.locator('.tiptap-editor')).toBeVisible();
    await page.waitForTimeout(500);

    helper = spawn('powershell.exe', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File',
      path.join(root, 'e2e/native-close-window.ps1'), '-TargetProcessId', String(app.pid)], { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] });
    const lines = readline.createInterface({ input: helper.stdout });
    const iterator = lines[Symbol.asyncIterator]();
    async function line() {
      let timer;
      try {
        const result = await Promise.race([iterator.next(), new Promise((_, reject) => {
          timer = setTimeout(() => reject(new Error('Native close helper timed out')), 10000);
        })]);
        if (result.done) throw new Error('Native close helper exited unexpectedly');
        return result.value;
      } finally { clearTimeout(timer); }
    }
    expect(await line()).toBe('READY');
    const blockedPath = path.join(noteDir, settingsFailure ? 'settings.json.tmp' : 'content.md.tmp');
    if (failFirst) await mkdir(blockedPath);
    if (settingsFailure) {
      await page.locator('.slider').evaluate(element => {
        element.value = '60';
        element.dispatchEvent(new Event('input', { bubbles: true }));
      });
    }
    await page.evaluate(() => window.__waypointTiptapEditor.commands.insertContent(' latest native input'));
    await page.locator('.title-input').fill('Latest native title');
    helper.stdin.write('close\n');
    expect(await line()).toBe('SENT');
    if (failFirst) {
      await expect(page.getByRole('alert')).toContainText(/關閉|儲存失敗/);
      await expect(page.locator('.title-input')).toBeEnabled();
      await expect(page.locator('.title-input')).toHaveValue('Latest native title');
      expect(page.isClosed()).toBe(false);
      await rmdir(blockedPath); // Only the empty directory created by this test.
      helper.stdin.write('close\n');
      expect(await line()).toBe('SENT');
    }
    await expect.poll(() => page.isClosed(), { timeout: 10000 }).toBe(true);
    const saved = await readFile(path.join(noteDir, 'content.md'), 'utf8');
    expect(saved).toContain('# Latest native title');
    expect(saved).toContain('latest native input');
    const settings = JSON.parse(await readFile(path.join(noteDir, 'settings.json'), 'utf8'));
    expect(settings.fontSize).toBe(19);
    expect(settings.opacity).toBe(settingsFailure ? 0.6 : 0.8);
    expect(settings.hotkey).toBe('LegacyKey');
    expect(settings.future).toEqual({ keep: true });
    console.log(`PASS: WM_CLOSE ${mode}; final input and unrelated settings preserved`);
  } catch (error) {
    console.error(logs.slice(-6000));
    throw error;
  } finally {
    if (helper) { helper.stdin.end(); helper.kill(); }
    if (browser) await browser.close().catch(() => {});
    if (app.pid && app.exitCode === null && app.signalCode === null) {
      app.kill();
    }
    await appExited;
    await writeFile(path.join(data, 'native.log'), logs);
  }
}

console.log(`Isolated test artifacts: ${artifacts}`);
await runCase('success');
await runCase('content-retry');
await runCase('settings-retry');
