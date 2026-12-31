// Copies of an unpacked app that a check may damage and start, in folders that
// are deleted when the check ends.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

import { appFiles, sha256 } from './package-integrity.mjs';

// The first start of a new program is slow where a virus scanner reads it.
export const LIMIT_MS = 60_000;

const system = process.platform;

/** The app that `package.mjs` made for this system. */
export function builtApp() {
  const arm = process.arch === 'arm64';
  const folder = {
    win32: 'rust-srec',
    darwin: `${arm ? 'mac-arm64' : 'mac'}/rust-srec.app`,
    linux: arm ? 'linux-arm64-unpacked' : 'linux-unpacked',
  }[system];
  return path.join(import.meta.dirname, '../release', folder);
}

/** Copies the app `source` into the new folder `work`. */
export function copyApp(source) {
  assert.equal(appFiles(source).system, system, 'A package for another system');
  const work = fs.realpathSync.native(
    fs.mkdtempSync(path.join(os.tmpdir(), 'rust-srec-integrity-')),
  );
  process.on('exit', () =>
    fs.rmSync(work, { recursive: true, force: true, maxRetries: 10 }),
  );
  const app = path.join(work, path.basename(source));
  fs.cpSync(source, app, { recursive: true, verbatimSymlinks: true });
  return { work, app };
}

/** Puts a file of the copy back. */
export function repair(intact, damaged) {
  // macOS may remember the signature of a file that is written over.
  fs.rmSync(damaged, { recursive: true, force: true });
  fs.copyFileSync(intact, damaged);
}

/** What Electron trusts when it checks the archive. No check writes to it. */
export function anchors(app) {
  const { program, fuses, info } = appFiles(app);
  return [program, fuses, info]
    .filter(Boolean)
    .map((file) => sha256(fs.readFileSync(file)));
}

/**
 * Makes folders in `work` for all that the app writes, and fails unless Electron
 * uses them. No environment variable skips that. On macOS, that is not enough:
 * the system may open links with any copy that ran, so there it fails on all but
 * a machine that GitHub deletes after the job.
 */
export async function isolate(work) {
  const { GITHUB_ACTIONS, RUNNER_ENVIRONMENT } = process.env;
  assert.ok(
    system !== 'darwin' ||
      (GITHUB_ACTIONS === 'true' && RUNNER_ENVIRONMENT === 'github-hosted'),
    'Not started: on macOS, this is only for a runner hosted by GitHub.',
  );

  const home = path.join(work, 'home');
  const appData = {
    win32: 'AppData/Roaming',
    darwin: 'Library/Application Support',
    linux: 'config',
  }[system];
  /** Above the folder with the logs, as `src/main/paths.ts` has it. */
  const logRoot = path.join(
    home,
    { win32: 'AppData/Local', darwin: '', linux: 'data' }[system],
  );
  const env = {
    ...process.env,
    RUST_SREC_LICENSE_OFFLINE: '1',
    ...{
      // Windows finds the folders of the user by the first one.
      win32: {
        USERPROFILE: home,
        APPDATA: path.join(home, appData),
        LOCALAPPDATA: logRoot,
      },
      darwin: { HOME: home, CFFIXED_USER_HOME: home },
      linux: {
        HOME: home,
        XDG_CONFIG_HOME: path.join(home, appData),
        XDG_DATA_HOME: logRoot,
        XDG_CACHE_HOME: path.join(home, 'cache'),
        LANG: 'en_US.UTF-8',
      },
    }[system],
  };
  for (const name of [
    'ELECTRON_RUN_AS_NODE',
    'WAYLAND_DISPLAY',
    // Of an AppImage that this may run from.
    'APPDIR',
    'APPIMAGE',
  ]) {
    delete env[name];
  }
  const flags = system === 'linux' ? ['--ozone-platform=x11'] : [];

  /** Empties the folders, so that a start finds nothing of the one before. */
  const makeHome = () => {
    fs.rmSync(home, { recursive: true, force: true, maxRetries: 10 });
    for (const folder of [path.join(home, appData), logRoot]) {
      fs.mkdirSync(folder, { recursive: true });
    }
  };
  makeHome();
  const folders = await foldersInUse(work, env, flags);
  for (const [name, folder] of Object.entries(folders)) {
    const resolved = fs.realpathSync.native(folder);
    assert.ok(
      resolved === home || resolved.startsWith(home + path.sep),
      `Not started: the app would use ${resolved} for its ${name}.`,
    );
    console.log(`The app would use ${resolved} for its ${name}.`);
  }
  const shellFolder = path.join(folders.data, 'rust-srec-desktop');
  return { env, flags, logRoot, makeHome, shellFolder };
}

/**
 * Asks the same Electron, without the app, for the folders below which
 * `src/main/paths.ts` puts everything that the app writes, its lock included.
 */
async function foldersInUse(work, env, flags) {
  // Checks that start nothing also run where Electron is not installed.
  const { default: electron } = await import('electron');
  const probe = path.join(work, 'probe');
  const answer = path.join(work, 'folders.json');
  fs.mkdirSync(probe);
  fs.writeFileSync(path.join(probe, 'package.json'), '{"main":"main.js"}');
  fs.writeFileSync(
    path.join(probe, 'main.js'),
    `const { app } = require('electron');
    require('node:fs').writeFileSync(process.env.PROBE, JSON.stringify({
      data: app.getPath('appData'),
      logs: {
        win32: process.env.LOCALAPPDATA,
        darwin: app.getPath('home'),
        linux: process.env.XDG_DATA_HOME,
      }[process.platform],
    }));
    app.exit(0);`,
  );
  const data = `--user-data-dir=${path.join(work, 'probe-data')}`;
  execFileSync(electron, [...flags, data, probe], {
    env: { ...env, PROBE: answer },
    timeout: LIMIT_MS,
  });
  return JSON.parse(fs.readFileSync(answer, 'utf8'));
}
