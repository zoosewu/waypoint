import { readFile, writeFile } from 'node:fs/promises';

const version = process.env.VERSION;
if (!/^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(version ?? '')) {
  throw new Error('VERSION must contain the release tag without its v prefix');
}
for (const file of ['package.json', 'package-lock.json', 'src-tauri/tauri.conf.json']) {
  const data = JSON.parse(await readFile(file, 'utf8'));
  data.version = version;
  if (file === 'src-tauri/tauri.conf.json' && version.includes('-')) {
    // WiX requires numeric fields. Keep the full tag in the app and updater.
    data.bundle.windows ??= {};
    data.bundle.windows.wix ??= {};
    data.bundle.windows.wix.version = version.split('-')[0];
  }
  if (file === 'package-lock.json') data.packages[''].version = version;
  await writeFile(file, JSON.stringify(data, null, 2) + '\n');
}
const manifest = 'src-tauri/Cargo.toml';
const cargo = await readFile(manifest, 'utf8');
await writeFile(manifest, cargo.replace(/(\[package\][^[]*?\nversion = ")[^"]+(")/, `$1${version}$2`));
