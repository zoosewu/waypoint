// Real Windows WM_CLOSE + WebView2 test; no tauri-driver or EdgeDriver required.
import { chromium, expect } from '@playwright/test';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, mkdtemp, writeFile, readFile, readdir, rmdir, chmod, symlink } from 'node:fs/promises';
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

async function measureEditBursts(page, data) {
  const samples = [];
  for (let round = 0; round < 7; round++) {
    const sample = await page.evaluate(async round => {
      const editor = window.__waypointTiptapEditor;
      const markdown = Array.from({ length: 96 }, (_, i) => `## Section ${i + 1}\n\nSome **bold** text with a link to [example](https://example.com).`).join('\n\n');
      const flush = () => window.__TAURI_INTERNALS__.invoke('cmd_suspend_note_windows', { noteIds: [] });
      editor.commands.setContent(markdown, { contentType: 'markdown' });
      editor.commands.setTextSelection(editor.state.doc.content.size - 1);
      await flush();
      const original = editor.getMarkdown;
      const channel = window.chrome.webview;
      const post = channel.postMessage;
      const callbacks = window.__TAURI_INTERNALS__.callbacks;
      const marks = {};
      let geometryQueries = 0;
      channel.postMessage = function(message) {
        const request = typeof message === 'string' ? JSON.parse(message) : message;
        if (request.cmd === 'save_content') {
          marks.write = performance.now();
          const complete = callbacks.get(request.callback);
          callbacks.set(request.callback, result => { marks.written = performance.now(); complete(result); });
        }
        if (request.cmd === 'cmd_current_window_bounds') geometryQueries++;
        if (request.cmd === 'cmd_ack_note_flush') marks.ack = performance.now();
        return post.call(this, message);
      };
      let calls = 0;
      editor.getMarkdown = () => { calls++; return original.call(editor); };
      try {
        const start = performance.now();
        const marker = String(round).repeat(32);
        for (const char of marker) editor.commands.insertContent(char);
        const typed = performance.now();
        const typingMs = typed - start;
        const typingSerializations = calls;
        await flush();
        const end = performance.now();
        return { marker, typingMs, totalMs: end - start, typingSerializations, totalSerializations: calls, geometryQueries,
          beforeWriteMs: marks.write - typed, writeRoundTripMs: marks.written - marks.write,
          afterWriteToAckMs: marks.ack - marks.written, ackToReturnMs: end - marks.ack };
      } finally { editor.getMarkdown = original; channel.postMessage = post; }
    }, round);
    expect(await readFile(path.join(data, 'global', 'native-close-note', 'content.md'), 'utf8')).toContain(sample.marker);
    for (const value of [sample.beforeWriteMs, sample.writeRoundTripMs, sample.afterWriteToAckMs, sample.ackToReturnMs]) {
      expect(Number.isFinite(value)).toBe(true);
    }
    if (round > 0) samples.push(sample);
  }
  await writeFile(path.join(data, 'edit-bursts.json'), JSON.stringify(samples, null, 2));
  console.log('PASS: captured 6 edit bursts of 32 transactions each and verified the saved text');
}

async function measureNoteStartup(page, context, data) {
  await context.addInitScript(() => {
    const timing = window.__noteStartup = { navigation: performance.timeOrigin };
    const observer = new MutationObserver(() => {
      const now = performance.timeOrigin + performance.now();
      if (!timing.title && document.querySelector('.title-input')?.value === 'Startup sample') timing.title = now;
      if (document.querySelector('.note-window[data-ready="true"] .tiptap-editor[contenteditable="true"]')) {
        timing.ready = now;
        observer.disconnect();
      }
    });
    observer.observe(document, { childList: true, subtree: true, attributes: true, attributeFilter: ['data-ready', 'contenteditable'] });
  });
  const content = '# Startup sample\n' + Array.from({ length: 48 }, (_, i) => `## Section ${i + 1}\n\nText with **bold** and a [link](https://example.com).\n`).join('\n');
  const samples = [];
  for (let i = 0; i < 10; i++) {
    const note = await page.evaluate(async content => {
      const invoke = window.__TAURI_INTERNALS__.invoke;
      const note = await invoke('create_note', { contextId: null, title: 'Startup sample' });
      await invoke('save_content', { contextId: null, noteId: note.id, content });
      return note;
    }, content);
    const start = await page.evaluate(async noteId => {
      const start = performance.timeOrigin + performance.now();
      await window.__TAURI_INTERNALS__.invoke('cmd_open_note_window', { noteId, contextId: null });
      return start;
    }, note.id);
    await expect.poll(() => context.pages().some(view => view.url().includes(note.id))).toBe(true);
    const view = context.pages().find(view => view.url().includes(note.id));
    await expect(view.locator('.note-window')).toHaveAttribute('data-ready', 'true');
    await expect(view.locator('.tiptap-editor h2')).toHaveCount(48);
    const timing = await view.evaluate(() => window.__noteStartup);
    expect(timing.title).toBeGreaterThan(start);
    expect(timing.ready).toBeGreaterThanOrEqual(timing.title);
    if (i >= 2) samples.push({ titleMs: timing.title - start, readyMs: timing.ready - start, navigationMs: timing.navigation - start });
    await page.evaluate(noteId => window.__TAURI_INTERNALS__.invoke('cmd_close_note_window', { noteId }), note.id);
    await expect.poll(() => view.isClosed()).toBe(true);
  }
  await writeFile(path.join(data, 'note-startup.json'), JSON.stringify(samples, null, 2));
  for (const field of ['titleMs', 'readyMs', 'navigationMs']) {
    const values = samples.map(sample => sample[field]).sort((a, b) => a - b);
    const median = (values[3] + values[4]) / 2;
    console.log(`${field} (n=8): median=${median.toFixed(1)} range=${values[0].toFixed(1)}..${values[7].toFixed(1)} ms`);
  }
}

async function verifyReopenedPosition(page, context) {
  const requested = process.env.WAYPOINT_PIXEL_POSITION ?? '';
  if (!/^-?\d+,-?\d+$/.test(requested)) throw new Error('Set WAYPOINT_PIXEL_POSITION to a visible physical position x,y');
  const [x, y] = requested.split(',').map(Number);
  const invoke = (cmd, args) => page.evaluate(({ cmd, args }) => window.__TAURI_INTERNALS__.invoke(cmd, args), { cmd, args });
  const note = await invoke('create_note', { contextId: null, title: 'Reopen position' });
  const label = `note-${note.id}`;
  async function open() {
    await invoke('cmd_open_note_window', { noteId: note.id, contextId: null });
    await expect.poll(() => context.pages().some(view => view.url().includes(note.id))).toBe(true);
    const view = context.pages().find(view => view.url().includes(note.id));
    await expect(view.locator('.note-window')).toHaveAttribute('data-ready', 'true');
    return view;
  }
  const geometry = view => view.evaluate(() => [window.devicePixelRatio, window.innerWidth, window.innerHeight]);
  let view = await open();
  await invoke('cmd_set_window_position', { label, x, y });
  await expect.poll(() => invoke('cmd_get_window_position', { label })).toEqual([x, y]);
  // The HWND can reach its new position before WebView2 applies the monitor scale and resize.
  await expect.poll(async () => {
    const [scale, width, height] = await geometry(view);
    const dpi = await invoke('plugin:window|scale_factor', { label });
    const size = await invoke('plugin:window|inner_size', { label });
    return scale === dpi && Math.abs(width - size.width / dpi) <= 1 && Math.abs(height - size.height / dpi) <= 1;
  }).toBe(true);
  const original = await geometry(view);
  for (let i = 0; i < 3; i++) {
    await invoke('cmd_close_note_window', { noteId: note.id });
    await expect.poll(() => view.isClosed()).toBe(true);
    view = await open();
    const actual = await invoke('cmd_get_window_position', { label });
    console.log('Reopened note:', actual, await geometry(view));
    expect(Math.abs(actual[0] - x)).toBeLessThanOrEqual(1);
    expect(Math.abs(actual[1] - y)).toBeLessThanOrEqual(1);
    expect(await geometry(view)).toEqual(original);
  }
}

async function measureCachedSwitches(page, context, command, data) {
  const open = note => page.evaluate(note => window.__TAURI_INTERNALS__.invoke('cmd_open_note_window', { noteId: note.id, contextId: note.contextId }), note);
  const visible = note => page.evaluate(id => window.__TAURI_INTERNALS__.invoke('plugin:window|is_visible', { label: `note-${id}` }), note.id);
  await command('baseline', 'READY');
  const soak = process.env.WAYPOINT_SWITCH_BENCHMARK === 'soak';
  const groupSize = soak || process.env.WAYPOINT_SWITCH_BENCHMARK === 'group' ? 3 : 1;
  const list = context.pages().find(view => view.url().includes('view=list'));
  expect(list, 'the benchmark requires the list window').toBeDefined();
  async function focusGroup(target) {
    await command(target, 'FOCUSED');
    await expect(list.locator('.section-label').filter({ hasText: `waypoint focus ${target} 筆記` })).toBeVisible();
  }
  async function openGroup(target) {
    const notes = [], views = [];
    for (let i = 0; i < groupSize; i++) {
      await focusGroup(target);
      const note = await page.evaluate(args => window.__TAURI_INTERNALS__.invoke('create_note', args),
        { contextId: `waypoint focus ${target}`, title: `Timing ${target} ${i + 1}` });
      await open(note);
      await expect.poll(() => context.pages().some(view => view.url().includes(note.id))).toBe(true);
      const view = context.pages().find(view => view.url().includes(note.id));
      await expect(view.locator('.note-window')).toHaveAttribute('data-ready', 'true');
      await view.evaluate(() => { window.__timedEditor = window.__waypointTiptapEditor; });
      notes.push(note);
      views.push(view);
    }
    // Focus can leave the fixture while new WebViews are being created.
    await focusGroup(target);
    for (const note of notes) {
      if (!await visible(note)) await open(note);
    }
    for (const note of notes) await expect.poll(() => visible(note)).toBe(true);
    await command(`capture-${target}`, `CAPTURED ${groupSize}`);
    return { notes, views };
  }
  const groupA = await openGroup('a');
  await command('b', 'FOCUSED');
  for (const note of groupA.notes) await expect.poll(() => visible(note)).toBe(false);
  const groupB = await openGroup('b');
  const samples = [];
  const pixels = process.env.WAYPOINT_SWITCH_BENCHMARK === 'pixel';
  let externalInterruptions = 0;
  if (pixels) {
    const [a, b] = [groupA.notes[0], groupB.notes[0]];
    const [viewA, viewB] = [groupA.views[0], groupB.views[0]];
    const position = id => page.evaluate(label => window.__TAURI_INTERNALS__.invoke('cmd_get_window_position', { label }), `note-${id}`);
    const requested = process.env.WAYPOINT_PIXEL_POSITION;
    if (requested !== undefined && !/^-?\d+,-?\d+$/.test(requested)) throw new Error('WAYPOINT_PIXEL_POSITION requires physical coordinates x,y');
    const [x, y] = requested === undefined ? await position(b.id) : requested.split(',').map(Number);
    for (const note of requested === undefined ? [a] : [b, a]) {
      await page.evaluate(args => window.__TAURI_INTERNALS__.invoke('cmd_set_window_position', args), { label: `note-${note.id}`, x, y });
      await expect.poll(() => position(note.id)).toEqual([x, y]);
    }
    for (const [view, color] of [[viewA, '#ff8000'], [viewB, '#0080ff']]) {
      await view.evaluate(color => {
        const marker = document.createElement('div');
        Object.assign(marker.style, { position: 'fixed', inset: '30%', zIndex: '2147483647', background: color, pointerEvents: 'none' });
        document.body.append(marker);
      }, color);
    }
    await command('b', 'FOCUSED');
  }
  const resources = [];
  const measuredSwitches = soak ? 500 : 24;
  for (let i = 0; i < measuredSwitches + 4; i++) {
    const target = i % 2 === 0 ? 'a' : 'b';
    if (pixels) {
      let waitForSource = i === 0;
      let response;
      do {
        if (waitForSource) {
          // After setup or interruption the source marker may still be painting.
          await expect.poll(async () => {
            response = await command(`pixel-${target}`);
            return response;
          }).not.toMatch(/^SOURCE_MARKER_MISSING/);
        } else {
          response = await command(`pixel-${target}`);
        }
        if (response !== 'INTERRUPTED_EXTERNAL') break;
        externalInterruptions++;
        expect(externalInterruptions, 'desktop focus repeatedly interrupted pixel sampling').toBeLessThanOrEqual(3);
        await command(target === 'a' ? 'b' : 'a', 'FOCUSED');
        waitForSource = true;
      } while (true);
      expect(response).toMatch(/^PIXEL \d+ \d+ \d+ \d+ \d+ \d+$/);
      const [, gaps, reversals, gapTicks, interval, arrived, frequency] = response.split(' ').map(Number);
      samples.push({
        target, gaps, reversals, gapMs: gapTicks * 1000 / frequency,
        firstDestinationMs: arrived * 1000 / frequency, largestPollMs: interval * 1000 / frequency,
      });
      continue;
    }
    let response = await command(`measure-${target}`);
    let deniedAttempts = 0;
    while (soak && ['INVALID_START', 'TIMEOUT', 'DENIED'].includes(response)) {
      const source = target === 'a' ? 'b' : 'a';
      if (response === 'DENIED' && await command(`owner-${source}`) === 'FOCUSED' && deniedAttempts < 3) {
        deniedAttempts++;
        response = await command(`measure-${target}`);
        continue;
      }
      if (await command(`owner-${target}`) !== 'INTERRUPTED_EXTERNAL') break;
      expect(++externalInterruptions, 'external interruptions during soak').toBeLessThanOrEqual(3);
      await command(source, 'FOCUSED');
      const [shown, hidden] = source === 'a' ? [groupA, groupB] : [groupB, groupA];
      for (const note of shown.notes) await expect.poll(() => visible(note)).toBe(true);
      for (const note of hidden.notes) await expect.poll(() => visible(note)).toBe(false);
      response = await command(`measure-${target}`);
    }
    expect(response).toMatch(/^VISIBLE \d+ \d+ \d+ \d+ \d+ \d+$/);
    const [, hidden, visible, frequency, interval, sourceSpan, destinationSpan] = response.split(' ').map(Number);
    if (i >= 4) samples.push({
      target, switchMs: visible * 1000 / frequency, gapMs: (visible - hidden) * 1000 / frequency,
      sourceHideSpanMs: sourceSpan * 1000 / frequency, destinationShowSpanMs: destinationSpan * 1000 / frequency,
      largestPollMs: interval * 1000 / frequency,
    });
    if (soak && i >= 3 && (i - 3) % 50 === 0) {
      const usage = await command('resources');
      expect(usage).toMatch(/^RESOURCES \d+ \d+$/);
      const [, handles, privateBytes] = usage.split(' ').map(Number);
      resources.push({ switches: i - 3, handles, privateBytes, pages: context.pages().length });
    }
  }
  for (const view of [...groupA.views, ...groupB.views]) {
    expect(await view.evaluate(() => Boolean(window.__timedEditor) && window.__timedEditor === window.__waypointTiptapEditor)).toBe(true);
  }
  if (pixels && process.env.WAYPOINT_PIXEL_POSITION !== undefined) {
    for (const group of [groupA, groupB]) {
      const label = `note-${group.notes[0].id}`;
      const position = await page.evaluate(label => window.__TAURI_INTERNALS__.invoke('cmd_get_window_position', { label }), label);
      expect(position.join(',')).toBe(process.env.WAYPOINT_PIXEL_POSITION);
      console.log('Pixel fixture:', position, 'WebView scale:', await group.views[0].evaluate(() => window.devicePixelRatio));
    }
  }
  if (soak) {
    await writeFile(path.join(data, 'switch-resources.json'), JSON.stringify(resources, null, 2));
    expect(resources.every(sample => sample.pages === resources[0].pages)).toBe(true);
    console.log(`Waypoint process resource samples (external interruptions: ${externalInterruptions}):`, JSON.stringify(resources));
  }
  if (pixels) {
    await writeFile(path.join(data, 'switch-pixels.json'), JSON.stringify(samples, null, 2));
    console.log(`Pixel samples: ${samples.length}, switches with gaps: ${samples.filter(s => s.gaps).length}, switches with reversals: ${samples.filter(s => s.reversals).length}, largest sampling interval: ${Math.max(...samples.map(s => s.largestPollMs)).toFixed(1)} ms, external interruptions: ${externalInterruptions}`);
    expect(samples.filter(sample => sample.gaps || sample.reversals),
      'Each sampled switch should go directly from the source note to the destination note').toEqual([]);
    return;
  }
  await writeFile(path.join(data, 'switch-timings.json'), JSON.stringify(samples, null, 2));
  for (const key of ['switchMs', 'gapMs', 'sourceHideSpanMs', 'destinationShowSpanMs', 'largestPollMs']) {
    const values = samples.map(sample => sample[key]).sort((a, b) => a - b);
    const percentile = fraction => values[Math.ceil(values.length * fraction) - 1].toFixed(1);
    console.log(`${key} (n=${values.length}): p50=${percentile(0.5)} p95=${percentile(0.95)} max=${percentile(1)} ms`);
  }
}

async function verifyForeground(page, context, appPid, readLogs, data) {
  const helper = spawn('powershell.exe', ['-NoProfile', '-STA', '-ExecutionPolicy', 'Bypass', '-File', path.join(root, 'e2e/native-foreground-window.ps1'), '-TargetProcessId', String(appPid)], { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] });
  let errors = '';
  helper.stdin.on('error', () => {});
  helper.stderr.on('data', value => { errors += value; });
  const lines = readline.createInterface({ input: helper.stdout });
  const iterator = lines[Symbol.asyncIterator]();
  async function command(value, expected) {
    if (value) helper.stdin.write(`${value}\n`);
    let timer;
    try {
      const line = await Promise.race([iterator.next(), new Promise((_, reject) => { timer = setTimeout(() => reject(new Error(`Foreground helper timed out: ${errors}`)), 10000); })]);
      if (line.done) throw new Error(`Foreground helper exited: ${errors}`);
      if (expected !== undefined) expect(line.value).toBe(expected);
      return line.value;
    } finally { clearTimeout(timer); }
  }
  const active = () => page.evaluate(() => window.__TAURI_INTERNALS__.invoke('get_active_context'));
  async function staysExternal() {
    let until = Date.now() + 3000;
    let interruptions = 0;
    do {
      const owner = await command('a?');
      if (owner === 'LOST_TO_OTHER' && interruptions < 2) {
        interruptions++;
        await command('a', 'FOCUSED');
        until = Date.now() + 3000;
      } else {
        expect(owner).toBe('FOCUSED');
      }
      await page.waitForTimeout(100);
    } while (Date.now() < until);
  }
  try {
    await command(null, 'READY');
    expect(readLogs()).toContain('foreground wakeup: WinEventHook installed');
    await command('a', 'FOCUSED');
    await expect.poll(active).toBe('waypoint focus a');
    if (['1', 'pixel', 'group', 'soak'].includes(process.env.WAYPOINT_SWITCH_BENCHMARK)) {
      await measureCachedSwitches(page, context, command, data);
      return;
    }
    const before = readLogs().length;
    await command('b', 'FOCUSED');
    await expect.poll(active).toBe('waypoint focus b');
    await expect.poll(() => readLogs().slice(before)).toContain('active-context-changed: emit ctx_id=waypoint focus b source=event');
    await command('title', 'RENAMED');
    await expect.poll(active).toBe('waypoint focus renamed');
    await expect.poll(readLogs).toContain('active-context-changed: emit ctx_id=waypoint focus renamed source=poll');
    // A stationary window must pick up external configuration edits on a fallback poll.
    const configPath = path.join(data, 'app.json');
    const originalConfig = await readFile(configPath, 'utf8');
    const changedConfig = JSON.parse(originalConfig);
    changedConfig.contexts.powershell.matchBy = 'process';
    await writeFile(configPath, JSON.stringify(changedConfig));
    try {
      await expect.poll(active).toBe('powershell');
    } finally {
      await writeFile(configPath, originalConfig);
    }
    await expect.poll(active).toBe('waypoint focus renamed');
    // Own WebView focus retains the last external context.
    // Exercise the app's own explicit-open path; the helper only observes its
    // native foreground HWND and does not force focus across processes.
    await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('cmd_open_note_window', { noteId: 'native-close-note', contextId: null }));
    await expect(async () => { await command('own', 'FOCUSED'); }).toPass({ timeout: 1500 });
    // Observe more than two fallback polls to detect accidental self switching.
    await page.waitForTimeout(450);
    expect(await active()).toBe('waypoint focus renamed');
    await command('a', 'FOCUSED');
    await expect.poll(active).toBe('waypoint focus a');
    // Covers all old cumulative focus retries (120+350+700+1500 = 2670ms).
    await staysExternal();

    const regional = await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('create_note', { contextId: 'waypoint focus a', title: 'Focus return' }));
    await page.evaluate(note => window.__TAURI_INTERNALS__.invoke('cmd_open_note_window', { noteId: note.id, contextId: note.contextId }), regional);
    await expect.poll(() => context.pages().some(candidate => candidate.url().includes(regional.id))).toBe(true);
    const regionalPage = context.pages().find(candidate => candidate.url().includes(regional.id));
    await expect(regionalPage.locator('.note-window')).toHaveAttribute('data-ready', 'true');
    await page.evaluate(noteId => window.__TAURI_INTERNALS__.invoke('cmd_mark_note_edited', { noteId }), regional.id);
    await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('cmd_toggle_passthrough_global'));
    await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('cmd_toggle_passthrough_global'));
    await expect.poll(() => regionalPage.evaluate(noteId => window.__TAURI_INTERNALS__.invoke('plugin:window|is_focused', { label: `note-${noteId}` }), regional.id)).toBe(true);
    await command('a', 'FOCUSED');
    await staysExternal();
    const list = context.pages().find(candidate => candidate.url().includes('view=list'));
    const label = `note-${regional.id}`;
    const visible = () => page.evaluate(label => window.__TAURI_INTERNALS__.invoke('plugin:window|is_visible', { label }), label);
    const bounds = () => regionalPage.evaluate(() => window.__TAURI_INTERNALS__.invoke('cmd_current_window_bounds'));
    const originalBounds = await bounds();
    expect(originalBounds).not.toBeNull();
    await regionalPage.evaluate(() => { window.__cachedEditor = window.__waypointTiptapEditor; });
    await page.evaluate(label => window.__TAURI_INTERNALS__.invoke('cmd_minimize_window', { label }), label);
    await expect.poll(bounds).toBeNull();
    await command('b', 'FOCUSED');
    await expect.poll(visible).toBe(false);
    await command('a', 'FOCUSED');
    await expect.poll(visible).toBe(true);
    expect(await page.evaluate(label => window.__TAURI_INTERNALS__.invoke('plugin:window|is_minimized', { label }), label)).toBe(true);
    await staysExternal();
    await page.evaluate(note => window.__TAURI_INTERNALS__.invoke('cmd_open_note_window', { noteId: note.id, contextId: note.contextId }), regional);
    await expect.poll(bounds).toEqual(originalBounds);
    expect(await regionalPage.evaluate(() => window.__cachedEditor === window.__waypointTiptapEditor)).toBe(true);
    await command('a', 'FOCUSED');
    console.log('PASS: switching preserves minimization and external focus; explicit open restores the same editor and bounds');
    await list.evaluate(() => {
      const internals = window.__TAURI_INTERNALS__;
      const command = 'cmd_suspend_note_windows';
      const endpoint = internals.convertFileSrc(command, 'ipc');
      const fetch = window.fetch.bind(window);
      window.__switchResults = [];
      window.fetch = async (...args) => {
        const response = await fetch(...args);
        if (args[0] === endpoint && response.headers.get('Tauri-Response') === 'ok') {
          window.__switchResults.push(await response.clone().json());
        }
        return response;
      };
      // WebView2 can also fall back to the message channel.
      const send = window.chrome.webview.postMessage.bind(window.chrome.webview);
      window.chrome.webview.postMessage = message => {
        const request = typeof message === 'string' ? JSON.parse(message) : message;
        if (request.cmd === command) {
          const original = internals.callbacks.get(request.callback);
          internals.callbacks.set(request.callback, result => {
            window.__switchResults.push(result);
            return original(result);
          });
        }
        return send(message);
      };
    });
    await regionalPage.evaluate(() => {
      const command = 'cmd_ack_note_flush';
      const endpoint = window.__TAURI_INTERNALS__.convertFileSrc(command, 'ipc');
      const fetch = window.fetch.bind(window);
      const send = window.chrome.webview.postMessage.bind(window.chrome.webview);
      const hold = deliver => new Promise(resolve => {
        window.__releaseSwitchAck = () => {
          window.fetch = fetch;
          window.chrome.webview.postMessage = send;
          resolve(deliver());
        };
      });
      window.fetch = (...args) => args[0] === endpoint ? hold(() => fetch(...args)) : fetch(...args);
      window.chrome.webview.postMessage = message => {
        const payload = typeof message === 'string' ? JSON.parse(message) : message;
        if (payload.cmd === command) void hold(() => send(message));
        else send(message);
      };
    });
    await command('b', 'FOCUSED');
    await expect.poll(() => regionalPage.evaluate(() => typeof window.__releaseSwitchAck)).toBe('function');
    await command('a', 'FOCUSED');
    await expect.poll(active).toBe('waypoint focus a');
    await regionalPage.evaluate(() => window.__releaseSwitchAck());
    await expect.poll(() => list.evaluate(() => window.__switchResults)).toContain(false);
    expect(await regionalPage.evaluate(label => window.__TAURI_INTERNALS__.invoke('plugin:window|is_visible', { label }), `note-${regional.id}`)).toBe(true);
    // Restore, change taskbar preferences and collapse in quick succession.
    // The pending taskbar update must not bring a hidden note back on screen.
    await page.evaluate(async note => {
      const invoke = window.__TAURI_INTERNALS__.invoke;
      if (!await invoke('cmd_restore_note_window', { noteId: note.id, contextId: note.contextId })) {
        throw new Error('expected the active regional note to restore');
      }
      await Promise.all([invoke('cmd_set_show_in_taskbar', { show: false }), invoke('cmd_collapse_all')]);
    }, regional);
    const collapsed = readLogs().length;
    await command('b', 'FOCUSED');
    await expect.poll(active).toBe('waypoint focus renamed');
    await expect.poll(() => readLogs().slice(collapsed)).toContain('active-context-changed: SKIP (inactive) ctx_id=waypoint focus renamed');
    await page.waitForTimeout(100);
    expect(await regionalPage.evaluate(label => window.__TAURI_INTERNALS__.invoke('plugin:window|is_visible', { label }), `note-${regional.id}`)).toBe(false);
    expect(JSON.parse(await readFile(configPath, 'utf8')).showInTaskbar).toBe(false);
    expect(readLogs().slice(collapsed)).not.toContain('active-context-changed: emit');
    expect(readLogs()).not.toContain('heartbeat');
    expect(readLogs()).not.toContain('title=');
    console.log('PASS: native foreground events, title polling, explicit open, passthrough focus return, no delayed focus theft, inactive tracking, and quiet diagnostics');
  } finally {
    helper.stdin.end('stop\n');
    lines.close();
    helper.kill();
  }
}

async function verifySettings(page, context, data) {
  await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('cmd_open_settings'));
  await expect.poll(() => context.pages().some(candidate => candidate.url().includes('view=settings'))).toBe(true);
  const settings = context.pages().find(candidate => candidate.url().includes('view=settings'));
  const section = title => settings.locator('section').filter({ has: settings.getByRole('heading', { name: title, exact: true }) });
  const transparent = section('穿透模式文字透明度');
  const passthrough = section('穿透模式快捷鍵');
  const configPath = path.join(data, 'app.json');
  const before = await readFile(configPath, 'utf8');
  await expect(transparent.getByRole('checkbox')).toBeEnabled();
  await expect(page.locator('.note-window')).toHaveClass(/translucent-text/);
  await chmod(configPath, 0o444);
  try {
    await transparent.getByRole('checkbox').click();
    await expect(transparent.getByRole('alert')).toContainText('設定失敗');
    await expect(transparent.getByRole('checkbox')).toBeChecked();
    await expect(page.locator('.note-window')).toHaveClass(/translucent-text/);
    await passthrough.locator('.hotkey-capture').click();
    // CDP's key table omits F23; exercise the same capture handler with a DOM
    // keyboard event, then verify registration through the native shortcut API.
    await passthrough.locator('.hotkey-capture').dispatchEvent('keydown', { key: 'F23', ctrlKey: true, altKey: true, shiftKey: true });
    await passthrough.getByRole('button', { name: '套用', exact: true }).click();
    await expect(passthrough.getByRole('alert')).toContainText('儲存失敗');
    expect(await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('plugin:global-shortcut|is_registered', { shortcut: 'Ctrl+Shift+Q' }))).toBe(true);
    expect(await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('plugin:global-shortcut|is_registered', { shortcut: 'Ctrl+Alt+Shift+F23' }))).toBe(false);
    expect(await readFile(configPath, 'utf8')).toBe(before);
  } finally { await chmod(configPath, 0o666); }
  await passthrough.getByRole('button', { name: '套用', exact: true }).click();
  await expect(passthrough.getByRole('status')).toContainText('立即生效');
  expect(await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('plugin:global-shortcut|is_registered', { shortcut: 'Ctrl+Alt+Shift+F23' }))).toBe(true);
  await transparent.getByRole('checkbox').uncheck();
  await expect(page.locator('.note-window')).not.toHaveClass(/translucent-text/);
  await settings.locator('.close-btn').click();
  await expect.poll(() => settings.isClosed()).toBe(true);
  // A caller with no settings UI still triggers the native notification. This
  // would leave the note stale when notification depended on SettingsWindow JS.
  await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('set_transparent_includes_text', { value: true }));
  await expect(page.locator('.note-window')).toHaveClass(/translucent-text/);
  await page.evaluate(() => {
    window.__nativeTaskbarNotifications = 0;
    return window.__TAURI_INTERNALS__.invoke('plugin:event|listen', { event: 'waypoint://show-in-taskbar-changed', target: { kind: 'Any' }, handler: window.__TAURI_INTERNALS__.transformCallback(() => { window.__nativeTaskbarNotifications++; }) });
  });
  await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('cmd_set_show_in_taskbar', { show: false }));
  await expect.poll(() => page.evaluate(() => window.__nativeTaskbarNotifications)).toBe(1);
  expect(JSON.parse(await readFile(configPath, 'utf8'))).toMatchObject({ transparentIncludesText: true, showInTaskbar: false, passthroughHotkey: 'Ctrl+Alt+Shift+F23', futureApp: true });
  console.log('PASS: settings UI retries readonly failures, preserves shortcuts on rollback, applies passthrough immediately, and native broadcasts work without a settings window');
}

async function verifySwitchSaves(page, context, data) {
  const open = async contextId => {
    const note = await page.evaluate(async contextId => {
      const invoke = window.__TAURI_INTERNALS__.invoke;
      const note = await invoke('create_note', { contextId, title: contextId });
      await invoke('cmd_open_note_window', { noteId: note.id, contextId });
      return note;
    }, contextId);
    await expect.poll(() => context.pages().some(p => p.url().includes(note.id))).toBe(true);
    const view = context.pages().find(p => p.url().includes(note.id));
    await expect(view.locator('.note-window')).toHaveAttribute('data-ready', 'true');
    return { note, view };
  };
  const observe = view => view.evaluate(() => {
    window.__saveAcks = 0;
    const send = window.chrome.webview.postMessage.bind(window.chrome.webview);
    window.chrome.webview.postMessage = message => {
      const payload = typeof message === 'string' ? JSON.parse(message) : message;
      if (payload.cmd === 'cmd_ack_note_flush') window.__saveAcks++;
      return send(message);
    };
  });
  const acks = view => view.evaluate(() => window.__saveAcks);
  const suspend = (sourceContext, expectedTarget) => page.evaluate(args => window.__TAURI_INTERNALS__.invoke('cmd_suspend_note_windows', args), { sourceContext, expectedTarget, noteIds: [] });
  const a = await open('switch-a'), b = await open('switch-b'), c = await open('switch-c');
  for (const view of [page, a.view, b.view, c.view]) await observe(view);
  expect(await suspend('switch-a', 'obsolete-target')).toBe(false);
  expect(await acks(a.view)).toBe(0);
  expect(await suspend('switch-a')).toBe(true);
  const body = path.join(data, 'contexts', 'switch-a', a.note.id, 'content.md');
  await chmod(body, 0o444);
  try {
    await a.view.evaluate(() => window.__waypointTiptapEditor.commands.insertContent(' cached edit'));
    expect(await suspend('switch-b')).toBe(true);
    expect(await acks(a.view)).toBe(1);
    expect(await acks(b.view)).toBe(1);
    expect(await acks(c.view)).toBe(0);
    await expect(suspend('switch-c')).rejects.toBeDefined();
    expect(await c.view.evaluate(label => window.__TAURI_INTERNALS__.invoke('plugin:window|is_visible', { label }), `note-${c.note.id}`)).toBe(true);
    expect(a.view.isClosed()).toBe(false);
  } finally { await chmod(body, 0o666); }
  expect(await suspend('switch-c')).toBe(true);
  await expect.poll(() => a.view.isClosed()).toBe(true);
  expect(await readFile(body, 'utf8')).toContain('cached edit');
  expect(await acks(page)).toBe(0);
  expect(await acks(b.view)).toBe(1);
  console.log('PASS: switch skips global/retained editors, cancels stale targets, and saves eviction candidates before hiding any source');
}

async function verifyNoteMove(page, context, data) {
  const source = 'native-move-source', target = 'native-move-target';
  const note = await page.evaluate(contextId => window.__TAURI_INTERNALS__.invoke('create_note', { contextId, title: 'Move fixture' }), source);
  await page.evaluate(note => window.__TAURI_INTERNALS__.invoke('cmd_open_note_window', { noteId: note.id, contextId: note.contextId }), note);
  await expect.poll(() => context.pages().some(p => p.url().includes(note.id))).toBe(true);
  const editor = context.pages().find(p => p.url().includes(note.id));
  await expect(editor.locator('.note-window')).toHaveAttribute('data-ready', 'true');
  const move = () => page.evaluate(args => window.__TAURI_INTERNALS__.invoke('move_note', args),
    { noteId: note.id, srcContextId: source, dstContextId: target });
  const dest = path.join(data, 'contexts', target, note.id);
  await mkdir(dest, { recursive: true });
  await editor.evaluate(() => {
    window.__moveEditor = window.__waypointTiptapEditor;
    window.__moveEditor.commands.insertContent('before collision');
  });
  await expect(move()).rejects.toBeDefined();
  await expect(editor.locator('.title-input')).toBeEnabled();
  expect(await editor.evaluate(() => window.__moveEditor === window.__waypointTiptapEditor)).toBe(true);
  expect(await readFile(path.join(data, 'contexts', source, note.id, 'content.md'), 'utf8')).toContain('before collision');
  await rmdir(dest);
  const unrelated = path.join(data, 'global', 'native-close-note', 'content.md');
  await chmod(unrelated, 0o444);
  try {
    await page.evaluate(() => window.__waypointTiptapEditor.commands.insertContent('unrelated pending edit'));
    await editor.evaluate(() => window.__moveEditor.commands.insertContent('after collision'));
    await move();
    await expect.poll(() => editor.isClosed()).toBe(true);
    const saved = await readFile(path.join(dest, 'content.md'), 'utf8');
    expect(saved).toContain('before collision');
    expect(saved).toContain('after collision');
    expect(await readdir(path.join(data, 'contexts', source))).not.toContain(note.id);
    await expect(page.locator('.title-input')).toBeEnabled();
  } finally { await chmod(unrelated, 0o666); }
  console.log('PASS: failed move preserves the same editable WebView and retry moves pending input independently');
}

async function verifyContextDeletion(page, context, data) {
  const original = 'native-delete';
  const target = 'native-delete-final';
  const create = contextId => page.evaluate(contextId => window.__TAURI_INTERNALS__.invoke('create_note', { contextId, title: 'Deletion fixture' }), contextId);
  const open = async note => {
    await page.evaluate(note => window.__TAURI_INTERNALS__.invoke('cmd_open_note_window', { noteId: note.id, contextId: note.contextId }), note);
    await expect.poll(() => context.pages().some(candidate => candidate.url().includes(note.id))).toBe(true);
    const view = context.pages().find(candidate => candidate.url().includes(note.id));
    await expect(view.locator('.note-window')).toHaveAttribute('data-ready', 'true');
    return view;
  };
  const a = await create(original), hidden = await create(original), keep = await create('native-delete-keep');
  const aView = await open(a), hiddenView = await open(hidden), keepView = await open(keep);
  await page.evaluate(contextId => window.__TAURI_INTERNALS__.invoke('cmd_suspend_note_windows', { noteIds: [], sourceContext: contextId, preserveSession: true }), original);
  await open(a);
  expect(await hiddenView.evaluate(label => window.__TAURI_INTERNALS__.invoke('plugin:window|is_visible', { label }), `note-${hidden.id}`)).toBe(false);
  await page.evaluate(contextId => window.__TAURI_INTERNALS__.invoke('set_context_match_by', { contextId, matchBy: 'process' }), original);
  await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('set_context_alias', { fromContext: 'native-delete-incoming', toContext: 'native-delete' }));
  await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('set_context_alias', { fromContext: 'native-delete-chain', toContext: 'native-delete-incoming' }));
  await page.evaluate(args => window.__TAURI_INTERNALS__.invoke('rename_context', args), { oldId: original, newId: target });
  await aView.evaluate(() => { window.__beforeDelete = window.__waypointTiptapEditor; });
  const snapshot = path.join(data, 'app_session.json');
  const beforeSnapshot = JSON.stringify({ openNotes: [{ noteId: a.id, contextId: target }, { noteId: keep.id, contextId: keep.contextId, futureNote: true }, { noteId: 'native-close-note', contextId: null }], futureSnapshot: true });
  await writeFile(snapshot, beforeSnapshot);
  const configPath = path.join(data, 'app.json');
  const beforeConfig = await readFile(configPath, 'utf8');
  await chmod(configPath, 0o444);
  let rejected;
  try {
    await aView.evaluate(() => window.__waypointTiptapEditor.commands.insertContent(' pending before failed deletion'));
    rejected = await page.evaluate(contextId => window.__TAURI_INTERNALS__.invoke('delete_context', { contextId }).then(() => false, () => true), target);
  } finally { await chmod(configPath, 0o666); }
  expect(rejected).toBe(true);
  expect(aView.isClosed()).toBe(false); expect(hiddenView.isClosed()).toBe(false);
  expect(await aView.evaluate(() => window.__beforeDelete === window.__waypointTiptapEditor)).toBe(true);
  await expect(aView.locator('.title-input')).toBeEnabled();
  expect(await readFile(snapshot, 'utf8')).toBe(beforeSnapshot);
  expect(await readFile(configPath, 'utf8')).toBe(beforeConfig);
  expect(await readFile(path.join(data, 'contexts', target, a.id, 'content.md'), 'utf8')).toContain('pending before failed deletion');
  expect((await readdir(path.join(data, 'contexts'))).some(name => name.startsWith('.waypoint-delete-'))).toBe(false);

  // A different note's save failure must not block deleting this context.
  const globalContent = path.join(data, 'global', 'native-close-note', 'content.md');
  await aView.evaluate(() => {
    const native = window.chrome.webview.postMessage.bind(window.chrome.webview);
    window.chrome.webview.postMessage = message => {
      const payload = typeof message === 'string' ? JSON.parse(message) : message;
      if (payload.cmd !== 'cmd_ack_note_flush') return native(message);
      window.__releaseDeleteAck = () => {
        window.chrome.webview.postMessage = native;
        native(message);
      };
    };
  });
  await chmod(globalContent, 0o444);
  try {
    await page.evaluate(() => window.__waypointTiptapEditor.commands.insertContent(' global edit survives context deletion'));
    await page.evaluate(contextId => {
      window.__deleteStatus = 'pending';
      void window.__TAURI_INTERNALS__.invoke('delete_context', { contextId }).then(() => { window.__deleteStatus = 'done'; }, error => { window.__deleteStatus = String(error); });
    }, target);
    await expect.poll(() => aView.evaluate(() => typeof window.__releaseDeleteAck === 'function')).toBe(true);
    for (const [command, args] of [
      ['create_note', { contextId: target, title: 'Must not appear during deletion' }],
      ['delete_context', { contextId: target }],
      ['rename_context', { oldId: target, newId: 'must-not-rename-during-delete' }],
    ]) {
      expect(await page.evaluate(({ command, args }) => window.__TAURI_INTERNALS__.invoke(command, args).then(() => false, () => true), { command, args })).toBe(true);
    }
    await aView.evaluate(() => { window.__releaseDeleteAck(); });
    await expect.poll(() => page.evaluate(() => window.__deleteStatus)).toBe('done');
  } finally { await chmod(globalContent, 0o666); }
  await expect.poll(() => aView.isClosed() && hiddenView.isClosed()).toBe(true);
  expect(keepView.isClosed()).toBe(false); expect(page.isClosed()).toBe(false);
  await expect(page.locator('.title-input')).toBeEnabled();
  const config = JSON.parse(await readFile(configPath, 'utf8'));
  expect(config.contexts[target]).toBeUndefined();
  for (const name of [original, 'native-delete-incoming', 'native-delete-chain']) expect(config.contextAliases[name]).toBeUndefined();
  expect(config.contexts['native-unused']).toMatchObject({ futureContext: 42 });
  expect(config.futureApp).toBe(true);
  const restart = JSON.parse(await readFile(snapshot, 'utf8'));
  expect(restart).toMatchObject({ futureSnapshot: true, openNotes: [{ noteId: keep.id, contextId: keep.contextId, futureNote: true }, { noteId: 'native-close-note', contextId: null }] });
  for (const name of [original, target]) {
    await page.evaluate(contextId => window.__TAURI_INTERNALS__.invoke('set_note_order', { contextId, order: ['obsolete'] }), name);
    await page.evaluate(contextId => window.__TAURI_INTERNALS__.invoke('save_session', { contextId, sess: { openContextNotes: ['obsolete'], openGlobalNotes: [] } }), name);
    const session = await page.evaluate(contextId => window.__TAURI_INTERNALS__.invoke('load_session', { contextId }), name);
    expect(session.openContextNotes).toEqual([]);
    expect(session.openGlobalNotes).toContain('native-close-note');
    await expect(readdir(path.join(data, 'contexts', name))).rejects.toThrow();
  }
  const lateSave = await page.evaluate(args => window.__TAURI_INTERNALS__.invoke('save_content', args).then(() => false, () => true), { contextId: original, noteId: a.id, content: 'obsolete content' });
  expect(lateSave).toBe(true);
  const staleOpen = await page.evaluate(args => window.__TAURI_INTERNALS__.invoke('cmd_open_note_window', args).then(() => false, () => true), { contextId: target, noteId: a.id });
  expect(staleOpen).toBe(true);
  expect(context.pages().some(candidate => candidate.url().includes(a.id))).toBe(false);
  expect((await readdir(path.join(data, 'contexts'))).some(name => name.startsWith('.waypoint-delete-'))).toBe(false);
  const revived = await create(target);
  await open(revived);
  await page.evaluate(note => window.__TAURI_INTERNALS__.invoke('set_note_order', { contextId: note.contextId, order: [note.id] }), revived);
  expect(JSON.parse(await readFile(path.join(data, 'contexts', target, '_order.json'), 'utf8'))).toEqual([revived.id]);
  await page.evaluate(note => window.__TAURI_INTERNALS__.invoke('save_session', { contextId: note.contextId, sess: { openContextNotes: [], openGlobalNotes: [] } }), revived);
  expect(JSON.parse(await readFile(path.join(data, 'contexts', target, 'session.json'), 'utf8')).openContextNotes).toEqual([revived.id]);
  await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('cmd_suspend_note_windows', { noteIds: [] }));
  expect(await readFile(globalContent, 'utf8')).toContain('global edit survives context deletion');
  console.log('PASS: context deletion preserves live editors on metadata failure, closes visible/cached targets only, prunes aliases and restart refs, blocks stale resurrection, and allows explicit recreation');
}

async function verifyStartupClose(page, context, data) {
  const note = await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('create_note', { contextId: 'native-startup', title: 'Loading note' }));
  const original = '# Loading note\nText saved before view opened';
  await page.evaluate(args => window.__TAURI_INTERNALS__.invoke('save_content', args), { contextId: note.contextId, noteId: note.id, content: original });
  await page.evaluate(note => window.__TAURI_INTERNALS__.invoke('cmd_open_note_window', { noteId: note.id, contextId: note.contextId }), note);
  await expect.poll(() => context.pages().some(candidate => candidate.url().includes(note.id))).toBe(true);
  const pending = context.pages().find(candidate => candidate.url().includes(note.id));
  await expect(pending.locator('.note-window')).toHaveAttribute('data-ready', 'true');
  // Native targets may navigate before CDP attaches. Reload an attached target so
  // the document-start probe is installed before initialization runs.
  await pending.addInitScript(() => {
    window.__readyProbe = { installed: true, calls: [] };
    const native = window.chrome.webview.postMessage.bind(window.chrome.webview);
    window.chrome.webview.postMessage = message => {
      const payload = typeof message === 'string' ? JSON.parse(message) : message;
      window.__readyProbe.calls.push(payload.cmd);
      if (payload.cmd !== 'cmd_note_ready') return native(message);
      window.__releaseNoteReady = () => native(message);
    };
  });
  await pending.reload();
  try {
    await expect.poll(() => pending.evaluate(() => typeof window.__releaseNoteReady === 'function')).toBe(true);
  } catch (error) { console.error('Ready probe:', await pending.evaluate(() => window.__readyProbe ?? null)); throw error; }
  await expect(pending.locator('.note-window')).toHaveAttribute('data-ready', 'false');
  await expect(pending.locator('.title-input')).toBeDisabled();
  await page.evaluate(noteId => {
    window.__startupClose = 'pending';
    void window.__TAURI_INTERNALS__.invoke('cmd_close_note_window', { noteId }).then(() => { window.__startupClose = 'done'; }, error => { window.__startupClose = String(error); });
  }, note.id);
  expect(await readFile(path.join(data, 'contexts', note.contextId, note.id, 'content.md'), 'utf8')).toBe(original);
  expect(await page.evaluate(() => window.__startupClose)).toBe('pending');
  await pending.evaluate(() => { void window.__releaseNoteReady(); });
  await expect.poll(() => pending.isClosed()).toBe(true);
  await expect.poll(() => page.evaluate(() => window.__startupClose)).toBe('done');
  expect(await readFile(path.join(data, 'contexts', note.contextId, note.id, 'content.md'), 'utf8')).toBe(original);
  console.log('PASS: a close requested before the ready handshake waits, preserves the original body, and completes without timeout');
}

async function verifyContextRename(page, context, data, globalId) {
  const oldId = 'native-rename-old';
  const newId = '工作 & Notes';
  const regional = await page.evaluate(contextId => window.__TAURI_INTERNALS__.invoke('create_note', { contextId, title: 'Live context note' }), oldId);
  await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('set_context_alias', { fromContext: 'native-incoming', toContext: 'native-rename-old' }));
  await page.evaluate(note => window.__TAURI_INTERNALS__.invoke('cmd_open_note_window', { noteId: note.id, contextId: note.contextId }), regional);
  await expect.poll(() => context.pages().some(candidate => candidate.url().includes(regional.id))).toBe(true);
  const regionalPage = context.pages().find(candidate => candidate.url().includes(regional.id));
  await expect(regionalPage.locator('.tiptap-editor')).toBeVisible();
  await expect(regionalPage.locator('.note-window')).toHaveAttribute('data-ready', 'true');
  const originalInstance = new URLSearchParams(new URL(regionalPage.url()).hash.slice(1)).get('instance');
  const source = path.join(data, 'contexts', oldId);
  const target = path.join(data, 'contexts', newId);
  await writeFile(path.join(source, 'session.json'), JSON.stringify({ openContextNotes: [regional.id], openGlobalNotes: [globalId], futureSession: true }));
  await writeFile(path.join(source, '_order.json'), JSON.stringify([regional.id]));
  const restartPath = path.join(data, 'app_session.json');
  await writeFile(restartPath, JSON.stringify({ openNotes: [{ noteId: regional.id, contextId: oldId, futureNote: true }, { noteId: globalId, contextId: null }], listOpen: false, futureSnapshot: true }));
  await regionalPage.evaluate(() => {
    window.__editorBeforeContextRename = window.__waypointTiptapEditor;
    window.__waypointTiptapEditor.commands.insertContent(' pending before context rename');
  });
  await page.evaluate(args => window.__TAURI_INTERNALS__.invoke('rename_context', args), { oldId, newId });
  expect(regionalPage.isClosed()).toBe(false);
  expect(await regionalPage.evaluate(() => window.__editorBeforeContextRename === window.__waypointTiptapEditor)).toBe(true);
  await regionalPage.evaluate(() => window.__waypointTiptapEditor.commands.insertContent(' input after context rename'));
  const oldRead = await page.evaluate(note => window.__TAURI_INTERNALS__.invoke('read_note', { contextId: note.contextId, noteId: note.id }), regional);
  expect(oldRead.contextId).toBe(newId);
  await page.evaluate(note => window.__TAURI_INTERNALS__.invoke('save_note_settings', { contextId: note.contextId, noteId: note.id, settings: { fontSize: 18 } }), regional);
  await regionalPage.locator('.slider').evaluate(element => { element.value = '70'; element.dispatchEvent(new Event('input', { bubbles: true })); });
  await page.evaluate(noteId => window.__TAURI_INTERNALS__.invoke('cmd_set_passthrough', { noteLabel: `note-${noteId}`, on: true }), regional.id);
  await page.evaluate(noteId => window.__TAURI_INTERNALS__.invoke('cmd_set_passthrough', { noteLabel: `note-${noteId}`, on: false }), regional.id);
  await page.evaluate(noteId => window.__TAURI_INTERNALS__.invoke('cmd_set_window_position', { label: `note-${noteId}`, x: 240, y: 160 }), regional.id);
  await page.evaluate(note => window.__TAURI_INTERNALS__.invoke('set_note_order', { contextId: note.contextId, order: [note.id] }), regional);
  await page.evaluate(contextId => window.__TAURI_INTERNALS__.invoke('save_session', { contextId, sess: { openContextNotes: [], openGlobalNotes: [] } }), oldId);
  const configPath = path.join(data, 'app.json');
  const config = JSON.parse(await readFile(configPath, 'utf8'));
  expect(config.contextAliases).toMatchObject({ [oldId]: newId, 'native-incoming': newId });
  expect(config.contexts[newId]).toMatchObject({ matchBy: 'process', futureContext: 'kept' });
  expect(config.contexts[oldId]).toBeUndefined();
  expect(JSON.parse(await readFile(restartPath, 'utf8'))).toMatchObject({ openNotes: [{ noteId: regional.id, contextId: newId, futureNote: true }, { noteId: globalId, contextId: null }], futureSnapshot: true });
  expect(JSON.parse(await readFile(path.join(target, 'session.json'), 'utf8'))).toMatchObject({ openContextNotes: [regional.id], futureSession: true });
  expect(JSON.parse(await readFile(path.join(target, '_order.json'), 'utf8'))).toEqual([regional.id]);
  await expect(readFile(path.join(source, 'session.json'), 'utf8')).rejects.toThrow();
  const beforeConfig = await readFile(configPath, 'utf8');
  const beforeRestart = await readFile(restartPath, 'utf8');
  await chmod(configPath, 0o444);
  const rejected = await page.evaluate(args => window.__TAURI_INTERNALS__.invoke('rename_context', args).then(() => false, () => true), { oldId: newId, newId: 'native-rollback-target' });
  await chmod(configPath, 0o666);
  expect(rejected).toBe(true);
  expect(await readFile(configPath, 'utf8')).toBe(beforeConfig);
  expect(await readFile(restartPath, 'utf8')).toBe(beforeRestart);
  await expect(regionalPage.locator('.title-input')).toBeEnabled();
  await regionalPage.evaluate(() => window.__waypointTiptapEditor.commands.insertContent(' after failed rename'));
  await page.evaluate(noteId => window.__TAURI_INTERNALS__.invoke('cmd_close_note_window', { noteId }), regional.id);
  await expect.poll(() => regionalPage.isClosed()).toBe(true);
  const content = await readFile(path.join(target, regional.id, 'content.md'), 'utf8');
  expect(content).toContain('pending before context rename');
  expect(content).toContain('input after context rename');
  expect(content).toContain('after failed rename');
  expect(JSON.parse(await readFile(path.join(target, regional.id, 'settings.json'), 'utf8'))).toMatchObject({ fontSize: 18, opacity: 0.7, passthrough: false });
  await page.evaluate(note => window.__TAURI_INTERNALS__.invoke('cmd_open_note_window', { noteId: note.noteId, contextId: note.contextId }), { noteId: regional.id, contextId: newId });
  await expect.poll(() => context.pages().some(candidate => candidate.url().includes(regional.id))).toBe(true);
  const reopened = context.pages().find(candidate => candidate.url().includes(regional.id));
  await expect(reopened.locator('.tiptap-editor')).toContainText('input after context rename');
  await expect(reopened.locator('.note-window')).toHaveAttribute('data-ready', 'true');
  await page.evaluate(args => window.__TAURI_INTERNALS__.invoke('cmd_close_note_window', args), { noteId: regional.id, instance: originalInstance });
  expect(reopened.isClosed()).toBe(false);
  await expect(reopened.locator('.title-input')).toBeEnabled();
  await page.evaluate(noteId => window.__TAURI_INTERNALS__.invoke('cmd_close_note_window', { noteId }), regional.id);
  await expect.poll(() => reopened.isClosed()).toBe(true);
  await expect(page.locator('.title-input')).toHaveValue('Original');
  console.log('PASS: live context rename preserves editor, pending text, metadata, stale IPC, native settings, rollback, and encoded-name reopen');
}

async function runCase(mode) {
  const failFirst = mode === 'content-retry' || mode === 'settings-retry';
  const settingsFailure = mode === 'settings-retry';
  const data = path.join(artifacts, mode);
  const id = 'native-close-note';
  const noteDir = path.join(data, 'global', id);
  await mkdir(noteDir, { recursive: true });
  await writeFile(path.join(noteDir, 'content.md'), '# Original\nNative body');
  const initialSettings = JSON.stringify({
    fontSize: 19, opacity: 0.8, passthrough: false, hotkey: 'LegacyKey', future: { keep: true },
  });
  await writeFile(path.join(noteDir, 'settings.json'), mode === 'load-retry' ? 'broken JSON' : initialSettings);
  const openNotes = [{ noteId: id, contextId: null }];
  if (mode === 'restart-batch') {
    openNotes.push({ noteId: 'missing-at-restart', contextId: 'native-session' });
    await writeFile(path.join(data, 'global', 'file-at-restart'), 'ordinary file');
    openNotes.push({ noteId: 'file-at-restart', contextId: null });
    const regionalDir = path.join(data, 'contexts', 'native-session', 'regional-at-restart');
    await mkdir(regionalDir, { recursive: true });
    await writeFile(path.join(regionalDir, 'content.md'), '# Regional restart\nRegional body');
    await writeFile(path.join(regionalDir, 'settings.json'), initialSettings);
    openNotes.push({ noteId: 'regional-at-restart', contextId: 'native-session' });
    openNotes.push({ noteId: id, contextId: null });
  }
  await writeFile(path.join(data, 'app_session.json'), JSON.stringify({ openNotes, listOpen: false }));
  const appConfigPath = path.join(data, 'app.json');
  await writeFile(appConfigPath, JSON.stringify({
    hotkey: 'Ctrl+Shift+Space', passthroughHotkey: 'Ctrl+Shift+Q', futureApp: true,
    contexts: { 'native-unused': { matchBy: 'process', futureContext: 42 }, 'native-rename-old': { matchBy: 'process', futureContext: 'kept' }, ...(mode === 'foreground' ? { powershell: { matchBy: 'title' } } : {}) },
  }));
  const sessionDir = path.join(data, 'contexts', 'native-session');
  const sessionPath = path.join(sessionDir, 'session.json');
  await mkdir(sessionDir, { recursive: true });
  await writeFile(sessionPath, JSON.stringify({ openContextNotes: ['cached-intent'], openGlobalNotes: [id], futureSession: true }));
  const port = await freePort();
  const app = spawn(binary, [], {
    windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'],
    env: { ...process.env, WAYPOINT_DATA_DIR: data,
      WAYPOINT_FOREGROUND_DIAGNOSTICS: '0',
      ...(mode === 'foreground' ? { WAYPOINT_E2E: '1' } : {}),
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
  let browser, context, helper;
  try {
    await expect(async () => {
      if (spawnError) throw spawnError;
      if (app.exitCode !== null) throw new Error(`App exited before CDP was ready: ${logs}`);
      // WebView2 can expose a browser endpoint while the restored page is still being created.
      const targets = await fetch(`http://127.0.0.1:${port}/json/list`, { signal: AbortSignal.timeout(1500) }).then(response => response.json());
      expect(targets.some(target => target.type === 'page' && target.url.includes(id))).toBe(true);
      if (mode === 'restart-batch') {
        expect(targets.some(target => target.type === 'page' && target.url.includes('regional-at-restart'))).toBe(true);
      }
      if (mode === 'foreground') {
        expect(targets.some(target => target.type === 'page' && target.url.includes('view=list'))).toBe(true);
      }
      browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, { timeout: 3000 });
    }).toPass({ timeout: 30000 });
    // The HTTP target can have its requested URL before WebView2 commits that navigation.
    // Keep one attachment while Playwright waits for the restored document.
    await expect.poll(() => {
      context = browser.contexts().find(candidate =>
        candidate.pages().some(view => view.url().includes(`noteId=${id}`)));
      return Boolean(context);
    }, { timeout: 30000 }).toBe(true);
    const page = context.pages().find(page => page.url().includes(`noteId=${id}`));
    if (mode === 'load-retry') {
      await expect(page.getByRole('alert')).toContainText('無法載入筆記');
      expect(await readFile(path.join(noteDir, 'content.md'), 'utf8')).toBe('# Original\nNative body');
      expect(await readFile(path.join(noteDir, 'settings.json'), 'utf8')).toBe('broken JSON');
      expect(await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('list_note_summaries', { contextId: null }))).toEqual([{ id, contextId: null, title: 'Original' }]);
      await writeFile(path.join(noteDir, 'settings.json'), initialSettings);
      await page.getByRole('button', { name: '重新載入', exact: true }).click();
      console.log('PASS: damaged settings stay unchanged, summary remains visible, and editor can reload after repair');
    }
    await expect(page.locator('.tiptap-editor')).toBeVisible({ timeout: 30000 });
    await expect(page.locator('.note-window')).toHaveAttribute('data-ready', 'true', { timeout: 30000 });

    if (mode === 'restart-batch') {
      for (const [noteId, body] of [[id, 'Native body'], ['regional-at-restart', 'Regional body']]) {
        await expect.poll(() => context.pages().some(view => view.url().includes(`noteId=${noteId}`))).toBe(true);
        const view = context.pages().find(view => view.url().includes(`noteId=${noteId}`));
        await expect(view.locator('.tiptap-editor')).toContainText(body);
        expect(await view.evaluate(label => window.__TAURI_INTERNALS__.invoke('plugin:window|is_visible', { label }), `note-${noteId}`)).toBe(true);
      }
      expect(context.pages().some(view => view.url().includes('noteId=missing-at-restart'))).toBe(false);
      expect(context.pages().some(view => view.url().includes('noteId=file-at-restart'))).toBe(false);
      expect(context.pages().filter(view => view.url().includes(`noteId=${id}`))).toHaveLength(1);
      console.log('PASS: restart restores both editors from a snapshot containing duplicate, missing and ordinary-file entries');
      return;
    }
    if (mode === 'foreground') {
      await expect.poll(() => context.pages().some(candidate => candidate.url().includes('view=list'))).toBe(true);
      await verifyForeground(page, context, app.pid, () => logs, data);
      return;
    }
    if (mode === 'settings') await verifySettings(page, context, data);
    if (mode === 'reopen-position') { await verifyReopenedPosition(page, context); return; }
    if (mode === 'note-startup') { await measureNoteStartup(page, context, data); return; }
    if (mode === 'edit-burst') { await measureEditBursts(page, data); return; }
    if (mode === 'context-delete') { await verifyContextDeletion(page, context, data); return; }
    if (mode === 'move') { await verifyNoteMove(page, context, data); return; }
    if (mode === 'switch-saves') { await verifySwitchSaves(page, context, data); return; }

    let controller;
    if (mode === 'success') {
      const readBounds = async () => JSON.parse(await readFile(path.join(noteDir, 'settings.json'), 'utf8')).windowBounds;
      await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('cmd_suspend_note_windows', { noteIds: [] }));
      const originalBounds = await readBounds();
      const maximize = page.getByTitle('最大化／還原', { exact: true });
      await maximize.click();
      await expect.poll(async () => (await readBounds()).width).not.toBe(originalBounds.width);
      await maximize.click();
      await expect.poll(readBounds).toEqual(originalBounds);
      console.log('PASS: native maximize and restore persist updated bounds after the first capture');
      await page.evaluate(label => window.__TAURI_INTERNALS__.invoke('cmd_minimize_window', { label }), `note-${id}`);
      await expect.poll(() => page.evaluate(() => window.__TAURI_INTERNALS__.invoke('cmd_current_window_bounds'))).toBeNull();
      await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('cmd_suspend_note_windows', { noteIds: [] }));
      expect(await readBounds()).toEqual(originalBounds);
      await page.evaluate(noteId => window.__TAURI_INTERNALS__.invoke('cmd_open_note_window', { noteId, contextId: null }), id);
      await expect.poll(() => page.evaluate(() => window.__TAURI_INTERNALS__.invoke('cmd_current_window_bounds'))).toEqual(originalBounds);
      console.log('PASS: minimizing and flushing preserves the restored note bounds');
      const summaries = await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('list_note_summaries', { contextId: null }));
      expect(summaries).toEqual([{ id, contextId: null, title: 'Original' }]);
      console.log('PASS: native list summary contains only identity, context, and title');
      const linkedContext = 'native-linked-list';
      const linkedDir = path.join(data, 'contexts', linkedContext);
      await mkdir(path.join(linkedDir, '.waypoint-staged'), { recursive: true });
      await writeFile(path.join(linkedDir, '.waypoint-staged', 'content.md'), '# Staged');
      await writeFile(path.join(linkedDir, 'ordinary-file'), 'ignored');
      await symlink(noteDir, path.join(linkedDir, 'linked-note'), 'junction');
      await symlink(noteDir, path.join(linkedDir, 'a-second-link'), 'junction');
      async function expectLinkedOrder(ids) {
        for (const cmd of ['list_note_summaries', 'list_notes']) {
          const notes = await page.evaluate(args => window.__TAURI_INTERNALS__.invoke(args.cmd, { contextId: args.contextId }), { cmd, contextId: linkedContext });
          expect(notes.map(note => [note.id, note.title])).toEqual(ids.map(id => [id, 'Original']));
        }
      }
      await expectLinkedOrder(['a-second-link', 'linked-note']);
      await page.evaluate(contextId => window.__TAURI_INTERNALS__.invoke('set_note_order', { contextId, order: ['linked-note', 'missing', 'linked-note'] }), linkedContext);
      await expectLinkedOrder(['linked-note', 'a-second-link']);
      console.log('PASS: both list APIs order linked notes and exclude ordinary files and staged notes');
      const wrongContext = `native-stale-${Date.now()}`;
      const regional = await page.evaluate(contextId => window.__TAURI_INTERNALS__.invoke('create_note', { contextId, title: 'Must stay closed' }), wrongContext);
      expect(await page.evaluate(note => window.__TAURI_INTERNALS__.invoke('cmd_restore_note_window', { noteId: note.id, contextId: note.contextId }), regional)).toBe(false);
      expect(context.pages().some(candidate => candidate.url().includes(regional.id))).toBe(false);
      console.log('PASS: stale regional restore is rejected before creating a WebView');
      const missing = { noteId: 'missing-global-note', contextId: null };
      expect(await page.evaluate(args => window.__TAURI_INTERNALS__.invoke('cmd_restore_note_window', args), missing)).toBe(false);
      await expect(page.evaluate(args => window.__TAURI_INTERNALS__.invoke('cmd_open_note_window', args), missing)).rejects.toThrow(/筆記已不存在/);
      expect(context.pages().some(candidate => candidate.url().includes(missing.noteId))).toBe(false);
      await page.evaluate(async () => {
        const invoke = window.__TAURI_INTERNALS__.invoke;
        await Promise.all([
          invoke('set_hotkey', { hotkey: 'Ctrl+Alt+N' }),
          invoke('cmd_set_show_in_taskbar', { show: false }),
          invoke('set_transparent_includes_text', { value: false }),
          invoke('set_context_alias', { fromContext: 'native-unused', toContext: 'native-other' }),
          invoke('set_context_match_by', { contextId: 'native-unused', matchBy: 'title' }),
        ]);
      });
      expect(JSON.parse(await readFile(appConfigPath, 'utf8'))).toMatchObject({
        hotkey: 'Ctrl+Alt+N', showInTaskbar: false, transparentIncludesText: false, futureApp: true,
        contextAliases: { 'native-unused': 'native-other' },
        contexts: { 'native-unused': { matchBy: 'title', futureContext: 42 } },
      });
      const before = await readFile(appConfigPath, 'utf8');
      const oldRegistered = await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('plugin:global-shortcut|is_registered', { shortcut: 'Ctrl+Shift+Q' }));
      await chmod(appConfigPath, 0o444);
      const rejected = await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('cmd_set_passthrough_hotkey', { hotkey: 'Ctrl+Alt+Shift+F23' }).then(() => false, () => true));
      await chmod(appConfigPath, 0o666);
      expect(rejected).toBe(true);
      expect(await readFile(appConfigPath, 'utf8')).toBe(before);
      expect(await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('plugin:global-shortcut|is_registered', { shortcut: 'Ctrl+Alt+Shift+F23' }))).toBe(false);
      expect(await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('plugin:global-shortcut|is_registered', { shortcut: 'Ctrl+Shift+Q' }))).toBe(oldRegistered);

      await page.evaluate(async () => {
        await window.__TAURI_INTERNALS__.invoke('save_session', { contextId: 'native-session', sess: { openContextNotes: [], openGlobalNotes: ['stale-frontend-id'] } });
        await window.__TAURI_INTERNALS__.invoke('cmd_open_help');
      });
      expect(JSON.parse(await readFile(sessionPath, 'utf8'))).toMatchObject({ openContextNotes: ['cached-intent'], openGlobalNotes: [id], futureSession: true });
      await expect.poll(() => context.pages().some(page => page.url().includes('view=help'))).toBe(true);
      controller = context.pages().find(page => page.url().includes('view=help'));
      await expect(controller.getByText('Waypoint — 使用說明')).toBeVisible();
      console.log('PASS: native config transactions, shortcut rollback, and authoritative session capture');
    }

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
    // Finish startup transactions before occupying an atomic-write temp path.
    // The edits under test are made only after this handshake, not before it.
    await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('cmd_suspend_note_windows', { noteIds: [] }));
    if (mode === 'session') {
      const original = await readFile(sessionPath, 'utf8');
      const sessions = await page.evaluate(async () => {
        const invoke = window.__TAURI_INTERNALS__.invoke;
        const regional = await invoke('load_session', { contextId: 'native-session', includeGlobals: false });
        const full = await invoke('load_session', { contextId: 'native-session' });
        return [regional, full];
      });
      expect(sessions.map(session => session.openGlobalNotes)).toEqual([[], [id]]);
      expect(await readFile(sessionPath, 'utf8')).toBe(original);
      await page.getByTitle('收起全部並儲存', { exact: true }).click();
      await expect.poll(() => page.evaluate(() => window.__TAURI_INTERNALS__.invoke('plugin:window|is_visible', { label: 'note-native-close-note' }))).toBe(false);
      const before = await readFile(sessionPath, 'utf8');
      const hiddenSettings = await readFile(path.join(noteDir, 'settings.json'), 'utf8');
      await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('cmd_collapse_all'));
      expect(await readFile(path.join(noteDir, 'settings.json'), 'utf8')).toBe(hiddenSettings);
      await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('save_session', { contextId: 'native-session', sess: { openContextNotes: [], openGlobalNotes: [] } }));
      expect(await readFile(sessionPath, 'utf8')).toBe(before);
      expect(await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('cmd_restore_note_window', { noteId: 'native-close-note', contextId: null }))).toBe(false);
      expect(await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('plugin:window|is_visible', { label: 'note-native-close-note' }))).toBe(false);
      await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('cmd_open_note_window', { noteId: 'native-close-note', contextId: null }));
      await expect(page.locator('.title-input')).toBeVisible();
      console.log('PASS: repeated collapse preserves hidden note settings and stale saves preserve the session');
    }
    if (mode === 'suspend-source') {
      const regional = await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('create_note', { contextId: 'native-source', title: 'Regional input' }));
      await page.evaluate(note => window.__TAURI_INTERNALS__.invoke('cmd_open_note_window', { noteId: note.id, contextId: note.contextId }), regional);
      await expect.poll(() => context.pages().some(candidate => candidate.url().includes(regional.id))).toBe(true);
      const regionalPage = context.pages().find(candidate => candidate.url().includes(regional.id));
      await expect(regionalPage.locator('.tiptap-editor')).toBeVisible();
      await expect(regionalPage.locator('.note-window')).toHaveAttribute('data-ready', 'true');
      await regionalPage.evaluate(() => window.__waypointTiptapEditor.commands.insertContent(' pending regional input'));
      await page.evaluate(note => window.__TAURI_INTERNALS__.invoke('rename_note', { contextId: note.contextId, noteId: note.id, newTitle: 'Renamed regional only' }), regional);
      await expect(regionalPage.locator('.title-input')).toHaveValue('Renamed regional only');
      await expect(page.locator('.title-input')).toHaveValue('Original');
      await expect(page.locator('.title-input')).toBeEnabled();
      await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('cmd_suspend_note_windows', { noteIds: [], sourceContext: 'native-source' }));
      expect(await regionalPage.evaluate(label => window.__TAURI_INTERNALS__.invoke('plugin:window|is_visible', { label }), `note-${regional.id}`)).toBe(false);
      expect(await readFile(path.join(data, 'contexts', 'native-source', regional.id, 'content.md'), 'utf8')).toContain('pending regional input');
      const regionalSessionPath = path.join(data, 'contexts', 'native-source', 'session.json');
      expect(JSON.parse(await readFile(regionalSessionPath, 'utf8')).openContextNotes).toEqual([regional.id]);
      const unopened = await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('create_note', { contextId: 'native-source', title: 'Still to restore' }));
      const intent = JSON.stringify({ openContextNotes: [regional.id, unopened.id], openGlobalNotes: [id], future: true });
      await writeFile(regionalSessionPath, intent);
      await page.evaluate(note => window.__TAURI_INTERNALS__.invoke('cmd_open_note_window', { noteId: note.id, contextId: note.contextId }), regional);
      await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('cmd_suspend_note_windows', { noteIds: [], sourceContext: 'native-source', preserveSession: true }));
      expect(await readFile(regionalSessionPath, 'utf8')).toBe(intent);
      const regionalContentPath = path.join(data, 'contexts', 'native-source', regional.id, 'content.md');
      await chmod(regionalContentPath, 0o444);
      await regionalPage.evaluate(() => window.__waypointTiptapEditor.commands.insertContent(' retry regional close'));
      const failedClose = await page.evaluate(noteId => window.__TAURI_INTERNALS__.invoke('cmd_close_note_window', { noteId }).then(() => false, () => true), regional.id);
      expect(failedClose).toBe(true);
      await expect(regionalPage.getByRole('alert')).toContainText(/關閉|儲存失敗/);
      await expect(page.getByRole('alert')).toHaveCount(0);
      await expect(page.locator('.title-input')).toBeEnabled();
      await chmod(regionalContentPath, 0o666);
      await page.evaluate(noteId => window.__TAURI_INTERNALS__.invoke('cmd_close_note_window', { noteId }), regional.id);
      await expect.poll(() => regionalPage.isClosed()).toBe(true);
      await expect(page.locator('.title-input')).toBeEnabled();
      console.log('PASS: suspension discovers native regional windows, flushes pending edits, and preserves incomplete restore intent');
    }
    if (mode === 'context-rename') await verifyContextRename(page, context, data, id);
    if (mode === 'startup-close') await verifyStartupClose(page, context, data);
    const blockedPath = path.join(noteDir, settingsFailure ? 'settings.json.tmp' : 'content.md');
    if (failFirst) {
      if (settingsFailure) await mkdir(blockedPath);
      else await chmod(blockedPath, 0o444);
    }
    if (settingsFailure) {
      await page.locator('.slider').evaluate(element => {
        element.value = '60';
        element.dispatchEvent(new Event('input', { bubbles: true }));
      });
    }
    await page.evaluate(() => window.__waypointTiptapEditor.commands.insertContent(' latest native input'));
    await page.locator('.title-input').fill('Latest native title');
    let expectedTitle = 'Latest native title';
    if (mode === 'rename-copy') {
      await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('rename_note', {
        contextId: null, noteId: 'native-close-note', newTitle: 'Renamed without losing input',
      }));
      expectedTitle = 'Renamed without losing input';
      await expect(page.locator('.title-input')).toHaveValue(expectedTitle);
      await page.evaluate(() => window.__waypointTiptapEditor.commands.insertContent(' input after rename'));
      const copy = await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('duplicate_note', {
        srcContextId: null, srcNoteId: 'native-close-note', dstContextId: null,
      }));
      expect(copy.title).toBe(expectedTitle);
      const summaries = await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('list_note_summaries', { contextId: null }));
      expect(summaries.find(note => note.id === id)).toEqual({ id, contextId: null, title: expectedTitle });
      expect(copy.content).toContain('latest native input');
      expect(copy.content).toContain('input after rename');
      expect(copy.settings.hotkey).toBe(null);
      expect(copy.settings.future).toEqual({ keep: true });
      expect(await readFile(path.join(data, 'global', copy.id, 'content.md'), 'utf8')).toBe(copy.content);
      console.log('PASS: live rename and duplicate include pending input, preserve body/settings, and keep the new title');
    }
    helper.stdin.write('close\n');
    expect(await line()).toBe('SENT');
    if (failFirst) {
      await expect(page.getByRole('alert')).toContainText(/關閉|儲存失敗/);
      await expect(page.locator('.title-input')).toBeEnabled();
      await expect(page.locator('.title-input')).toHaveValue('Latest native title');
      expect(page.isClosed()).toBe(false);
      if (settingsFailure) await rmdir(blockedPath); // Only the empty directory created by this test.
      else await chmod(blockedPath, 0o666);
      helper.stdin.write('close\n');
      expect(await line()).toBe('SENT');
    }
    await expect.poll(() => page.isClosed(), { timeout: 10000 }).toBe(true);
    const saved = await readFile(path.join(noteDir, 'content.md'), 'utf8');
    expect(saved).toContain(`# ${expectedTitle}`);
    expect(saved).toContain('latest native input');
    const settings = JSON.parse(await readFile(path.join(noteDir, 'settings.json'), 'utf8'));
    expect(settings.fontSize).toBe(19);
    expect(settings.opacity).toBe(settingsFailure ? 0.6 : 0.8);
    expect(settings.hotkey).toBe('LegacyKey');
    expect(settings.future).toEqual({ keep: true });
    // Destruction must prune persisted global intent, even without a list window.
    await expect(async () => {
      expect(JSON.parse(await readFile(sessionPath, 'utf8')).openGlobalNotes).toEqual([]);
    }).toPass({ timeout: 5000 });
    if (controller) {
      await controller.evaluate(() => window.__TAURI_INTERNALS__.invoke('save_session', { contextId: 'native-session', sess: { openContextNotes: [], openGlobalNotes: ['native-close-note'] } }));
      expect(JSON.parse(await readFile(sessionPath, 'utf8'))).toMatchObject({ openContextNotes: ['cached-intent'], openGlobalNotes: [], futureSession: true });
      console.log('PASS: stale session request cannot resurrect a permanently closed note');
    }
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
const cases = ['success', 'content-retry', 'settings-retry', 'session', 'rename-copy', 'load-retry', 'suspend-source', 'context-rename', 'startup-close', 'foreground', 'settings', 'context-delete', 'move', 'switch-saves', 'restart-batch'];
const selectedCase = process.env.WAYPOINT_NATIVE_CASE;
if (selectedCase && ![...cases, 'note-startup', 'edit-burst', 'reopen-position'].includes(selectedCase)) throw new Error(`Unknown WAYPOINT_NATIVE_CASE: ${selectedCase}`);
for (const mode of selectedCase ? [selectedCase] : cases) await runCase(mode);
