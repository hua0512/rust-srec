// Builds the packages of the desktop app for the system it runs on:
//
//   pnpm package [--target <Rust target>] [--profile <Cargo profile>]
//                [--host <file>] [--fast] [-- <arguments for electron-builder>]
//
// `--host` takes a backend process that was built before, for example in a
// container with an older glibc. `--fast` compresses less, for packages that are
// only tested.
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { parseArgs } from 'node:util';

import { build } from 'vite';

import { installFfmpeg } from './ffmpeg.mjs';
import { checkPackage } from './package-audit.mjs';

const TARGETS = {
  'x86_64-unknown-linux-gnu': ['linux', 'x64'],
  'aarch64-unknown-linux-gnu': ['linux', 'arm64'],
  'x86_64-pc-windows-msvc': ['win32', 'x64'],
  'x86_64-apple-darwin': ['darwin', 'x64'],
  'aarch64-apple-darwin': ['darwin', 'arm64'],
};

const root = path.resolve(import.meta.dirname, '..');
const repository = path.resolve(root, '../..');
const staging = path.join(root, 'staging');
const output = path.join(root, 'release');

const { values: options, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    target: { type: 'string' },
    profile: { type: 'string', default: 'release' },
    host: { type: 'string' },
    fast: { type: 'boolean', default: false },
  },
});
const target =
  options.target ??
  Object.keys(TARGETS).find((name) => {
    const [platform, arch] = TARGETS[name];
    return platform === process.platform && arch === process.arch;
  });
if (!TARGETS[target]) throw new Error(`No packages for ${target}.`);
const [platform, arch] = TARGETS[target];

function run(program, args, cwd, env = {}) {
  execFileSync(program, args, {
    cwd,
    env: { ...process.env, ...env },
    stdio: 'inherit',
    // pnpm is a script on Windows.
    shell: process.platform === 'win32',
  });
}

function buildHost() {
  const { profile } = options;
  run(
    'cargo',
    [
      'build',
      '--locked',
      `--profile=${profile}`,
      `--target=${target}`,
      '--package=rust-srec-desktop-host',
    ],
    repository,
  );
  const file = `rust-srec-desktop-host${platform === 'win32' ? '.exe' : ''}`;
  return path.join(repository, 'target', target, profile, file);
}

const host = options.host ? path.resolve(options.host) : buildHost();
run('pnpm', ['run', 'build:desktop'], path.resolve(root, '../frontend'));
await build({ root, logLevel: 'warn' });
await build({ root, mode: 'preload', logLevel: 'warn' });

for (const folder of [staging, output]) {
  fs.rmSync(folder, { recursive: true, force: true });
}
const resources = path.join(staging, 'resources');
fs.mkdirSync(resources, { recursive: true });
fs.copyFileSync(host, path.join(resources, path.basename(host)));
for (const license of ['LICENSE-APACHE', 'LICENSE-MIT']) {
  fs.copyFileSync(
    path.join(repository, license),
    path.join(resources, `${license}.txt`),
  );
}
if (platform === 'linux') {
  await installFfmpeg(arch, path.join(resources, 'ffmpeg'));
  // The command that the rpm brings along.
  fs.symlinkSync(
    '/opt/rust-srec/rust-srec-desktop',
    path.join(staging, 'rust-srec-desktop'),
  );
}

// The Linux packages do not follow the general setting.
const overrides = options.fast
  ? ['-c.compression=store', '-c.deb.compression=gz', '-c.rpm.compression=gzip']
  : [];
// Electron checks its archive on Windows and macOS only.
if (platform === 'linux') {
  overrides.push(
    '-c.electronFuses.enableEmbeddedAsarIntegrityValidation=false',
  );
}
run(
  'pnpm',
  ['exec', 'electron-builder', `--${arch}`, ...overrides, ...positionals],
  root,
  { RUST_TARGET: target },
);

const folder = {
  win32: 'win-unpacked',
  darwin: `${arch === 'arm64' ? 'mac-arm64' : 'mac'}/rust-srec.app`,
  linux: arch === 'arm64' ? 'linux-arm64-unpacked' : 'linux-unpacked',
}[platform];
checkPackage(path.join(output, folder));

if (platform === 'win32') {
  // The portable version, in one folder.
  fs.renameSync(
    path.join(output, 'win-unpacked'),
    path.join(output, 'rust-srec'),
  );
  const zip = `rust-srec-desktop-portable-${target}.zip`;
  // Not a GNU tar that may come first in the search path.
  const tar = path.join(process.env['SystemRoot'], 'System32', 'tar.exe');
  execFileSync(tar, ['-a', '-c', '-f', zip, 'rust-srec'], { cwd: output });
}
