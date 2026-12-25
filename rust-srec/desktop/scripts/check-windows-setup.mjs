// Installs, upgrades and removes the Windows packages in `release`, starting
// from those of version 0.9.2, which had other installers:
//
//   node scripts/check-windows-setup.mjs
//
// Only for a machine that is thrown away afterwards: it changes the programs and
// the autostart entry of the current user, and needs an administrator.
import assert from 'node:assert/strict';
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { once } from 'node:events';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';

const OLD_RELEASE =
  'https://github.com/hua0512/rust-srec/releases/download/rust-srec-v0.9.2';
const NAME = 'rust-srec-desktop-x86_64-pc-windows-msvc';
const RUN_KEY = String.raw`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`;
const SHELL = 'rust-srec-desktop.exe';
const HOST = 'rust-srec-desktop-host.exe';
const LIMIT_MS = 5 * 60_000;

const release = path.resolve(import.meta.dirname, '../release');
const work = fs.mkdtempSync(path.join(os.tmpdir(), 'rust-srec-setup-'));
const msiLog = path.join(work, 'msi.log');
const local = process.env['LOCALAPPDATA'];
const oldFolder = path.join(local, 'rust-srec');
const folder = path.join(local, 'Programs/rust-srec-desktop');
const msiFolder = path.join(process.env['ProgramFiles'], 'rust-srec');
const [userMenu, menu] = ['APPDATA', 'ProgramData'].map((name) =>
  path.join(process.env[name], 'Microsoft/Windows/Start Menu/Programs'),
);
const [userDesktop, desktop] = ['USERPROFILE', 'PUBLIC'].map((name) =>
  path.join(process.env[name], 'Desktop'),
);

async function download(name) {
  const reply = await fetch(`${OLD_RELEASE}/${name}`);
  assert.ok(reply.ok, `HTTP ${reply.status} for ${name}`);
  const file = path.join(work, name);
  fs.writeFileSync(file, Buffer.from(await reply.arrayBuffer()));
  return file;
}

function run(program, ...args) {
  console.log(`> ${path.basename(program)} ${args.join(' ')}`);
  const { status, error } = spawnSync(program, args, {
    stdio: 'inherit',
    timeout: LIMIT_MS,
  });
  assert.ifError(error);
  assert.equal(status, 0, `${path.basename(program)} ended with ${status}`);
}

/** Installs an MSI, and logs it to `msiLog`. */
function installMsi(file) {
  run('msiexec', '/i', file, '/qn', '/norestart', '/l*v', msiLog);
}

process.on('exit', (code) => {
  if (code === 0 || !fs.existsSync(msiLog)) return;
  console.log('::group::The log of the last MSI');
  console.log(fs.readFileSync(msiLog, 'utf16le'));
  console.log('::endgroup::');
});

/** Where Windows lists the app among the installed programs: HKCU or HKLM. */
function installedFor() {
  const script = `
    $keys = 'HKCU:\\Software', 'HKLM:\\Software', 'HKLM:\\Software\\WOW6432Node' |
      ForEach-Object { "$_\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*" }
    Get-ItemProperty $keys -ErrorAction SilentlyContinue |
      Where-Object { $_.DisplayName -match '^rust-srec' } |
      ForEach-Object { $_.PSDrive.Name }`;
  const args = ['-NoProfile', '-NonInteractive', '-Command', script];
  const list = execFileSync('powershell.exe', args, { encoding: 'utf8' });
  return list.split(/\s+/).filter(Boolean);
}

/** Checks the links to the app on the desktops and in the Start menus. */
function assertLinks(...expected) {
  const links = [userMenu, menu, userDesktop, desktop].flatMap((place) =>
    fs
      .readdirSync(place, { recursive: true })
      .filter((name) => /rust-srec[^\\]*\.lnk$/i.test(name))
      .map((name) => path.join(place, name)),
  );
  // An existing link keeps its upper and lower case when it is replaced.
  const sorted = (files) => files.map((file) => file.toLowerCase()).sort();
  assert.deepEqual(sorted(links), sorted(expected));
}

function autostart() {
  const { stdout } = spawnSync('reg', ['query', RUN_KEY, '/v', 'rust-srec'], {
    encoding: 'utf8',
  });
  return stdout.split('REG_SZ')[1]?.trim();
}

/** Makes an autostart entry without quotes, as version 0.9.2 does. */
function startWithWindows(program) {
  const entry = `${program} --minimized`;
  run('reg', 'add', RUN_KEY, '/v', 'rust-srec', '/d', entry, '/f');
}

async function until(what, isTrue) {
  for (let tries = 0; tries < 240; tries += 1) {
    if (isTrue()) return;
    await sleep(250);
  }
  assert.fail(`Not within a minute: ${what}`);
}

function hostRuns() {
  const filter = `IMAGENAME eq ${HOST}`;
  return execFileSync('tasklist', ['/FI', filter], {
    encoding: 'utf8',
  }).includes('rust-srec');
}

function checkStart(program) {
  const script = path.join(import.meta.dirname, 'check-package.mjs');
  run(process.execPath, script, program);
}

async function uninstall() {
  // It goes on in a copy of itself.
  run(path.join(folder, `Uninstall ${path.basename(SHELL)}`), '/S');
  await until('the app is removed', () => installedFor().length === 0);
}

const setup = path.join(release, `${NAME}-setup.exe`);
const msi = path.join(release, `${NAME}.msi`);
const userLinks = [userMenu, userDesktop].map((place) =>
  path.join(place, 'Rust-Srec.lnk'),
);
const [oldSetup, oldMsi] = await Promise.all([
  download(`${NAME}-setup.exe`),
  download(`${NAME}.msi`),
]);

console.log('# The setup replaces the one of 0.9.2');
run(oldSetup, '/S');
const oldShell = path.join(oldFolder, SHELL);
assert.ok(fs.existsSync(oldShell));
startWithWindows(oldShell);
run(setup, '/S');
const shell = path.join(folder, SHELL);
assert.deepEqual(installedFor(), ['HKCU']);
assert.ok(!fs.existsSync(oldFolder));
assertLinks(...userLinks);
assert.equal(autostart(), `"${shell}" --minimized`);
checkStart(shell);

console.log('# An update lets the running app quit');
const app = spawn(shell, ['--minimized'], { stdio: 'ignore' });
const exited = once(app, 'exit');
await until('the app runs', hostRuns);
run(setup, '/S');
assert.equal((await exited)[0], 0);
assert.ok(!hostRuns());
assert.deepEqual(installedFor(), ['HKCU']);

await uninstall();
assert.ok(!fs.existsSync(shell));
assert.equal(autostart(), undefined);
assertLinks();

console.log('# The MSI replaces the one of 0.9.2');
installMsi(oldMsi);
assert.deepEqual(installedFor(), ['HKLM']);
// The entry of the old version has to work until the app has run once.
const msiShell = path.join(msiFolder, SHELL);
assert.ok(fs.existsSync(msiShell));
startWithWindows(msiShell);
const oldFiles = fs.readdirSync(msiFolder);
installMsi(msi);
assert.deepEqual(installedFor(), ['HKLM']);
assert.ok(fs.existsSync(path.join(msiFolder, 'resources', HOST)));
assert.equal(autostart(), `${msiShell} --minimized`);
for (const name of oldFiles) {
  assert.equal(fs.existsSync(path.join(msiFolder, name)), name === SHELL, name);
}
assertLinks(
  path.join(menu, 'rust-srec/Rust-Srec.lnk'),
  path.join(desktop, 'Rust-Srec.lnk'),
);
checkStart(msiShell);

console.log('# The setup replaces the MSI');
run(setup, '/S');
assert.deepEqual(installedFor(), ['HKCU']);
assert.ok(!fs.existsSync(msiFolder));
// The app has run since, and its settings do not say to start in the tray.
assert.equal(autostart(), `"${shell}"`);
assertLinks(...userLinks);
await uninstall();

console.log('# The portable version');
const zip = `${NAME.replace('desktop-', 'desktop-portable-')}.zip`;
const tar = path.join(process.env['SystemRoot'], 'System32', 'tar.exe');
run(tar, '-x', '-f', path.join(release, zip), '-C', work);
checkStart(path.join(work, 'rust-srec', SHELL));
fs.rmSync(work, { recursive: true, force: true, maxRetries: 5 });
