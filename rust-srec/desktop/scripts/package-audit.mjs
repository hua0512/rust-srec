// What may be in a package. `package.mjs` checks every new package for it, so a
// file that a wider pattern or a stray copy brings along fails the build. A new
// kind of file has to be added here on purpose. To check an unpacked or installed
// app, its hashes included, without starting it:
//
//   node scripts/package-audit.mjs <folder of the app | rust-srec.app>
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

import { appFiles, assertProtected, readAsar } from './package-integrity.mjs';

const ARCHIVE = [
  /^package\.json$/,
  /^dist\/(main|preload)\.cjs$/,
  /^icons\/[\w@-]+(\.\w+)?\.png$/,
  /^page\/([\w@.-]+\/)*[\w@.$-]+\.(css|html|js|png|svg|txt|woff2)$/,
];

/** Next to the archive, by system. The rest of the app is Electron's. */
const RESOURCES = {
  win32: [],
  darwin: [
    /^icon\.icns$/,
    /^\w+\.lproj(\/[\w.-]+)?$/,
    // electron-builder moves them here, so that they are inside the app.
    /^(LICENSE\.electron\.txt|LICENSES\.chromium\.html)$/,
  ],
  linux: [
    /^ffmpeg\/bin\/(ffmpeg|ffprobe)$/,
    /^ffmpeg\/lib\/lib\w+\.so\.\d+$/,
    /^ffmpeg\/(LICENSE|README)\.txt$/,
    // electron-builder writes it for the deb and the rpm.
    /^apparmor-profile$/,
  ],
};

/** Anywhere, whatever put it there. */
const UNWANTED = [
  /^\.(env|git|npmrc|netrc|ssh|aws|DS_Store)/i,
  /^id_(rsa|dsa|ecdsa|ed25519)/i,
  /\.(pem|key|p8|p12|pfx|jks|keystore|ppk|kdbx|mobileprovision|provisionprofile)$/i,
  /\.(map|pdb|dSYM|tsx?|rs|db|sqlite3?|log|bak|orig|tmp)$/i,
];

/** With what follows it, since programs that read keys contain the first line. */
const SECRETS = {
  'a private key':
    /-----BEGIN [A-Z ]*PRIVATE KEY-----(\s|\\r|\\n)*[A-Za-z0-9+/]{40}/,
  'a GitHub token': /\b(gh[pousr]_[A-Za-z0-9]{36}|github_pat_\w{60})/,
  'an npm token': /\bnpm_[A-Za-z0-9]{36}\b/,
  'an AWS key': /\b(AKIA|ASIA)[0-9A-Z]{16}\b/,
  'a Slack token': /\bxox[abprs]-\d+-[\w-]{20}/,
  'its sources': /sourceMappingURL=data:/,
};

/** The folder of this repository and that of the user who builds. */
function buildFolders() {
  const folders = [path.resolve(import.meta.dirname, '../../..'), os.homedir()];
  // `/root` and the like appear in unrelated text.
  return folders.filter((folder) => folder.split(path.sep).length > 2);
}

function* walk(folder, base = folder) {
  for (const entry of fs.readdirSync(folder, { withFileTypes: true })) {
    const file = path.join(folder, entry.name);
    if (entry.isDirectory()) yield* walk(file, base);
    else yield { entry, name: path.relative(base, file).replaceAll('\\', '/') };
  }
}

/**
 * Fails if a link leads out of `app`, without following any. A target goes up
 * only at its start, from a real folder, so no other link can change where up
 * is, and the links that it passes through are checked themselves.
 */
function assertLinksInside(app) {
  const problems = [];
  for (const { entry, name } of walk(app)) {
    if (!entry.isSymbolicLink()) continue;
    const target = fs
      .readlinkSync(path.join(app, name))
      .replaceAll('\\', '/')
      .replace(/\/$/, '');
    const up = /^(\.\.\/|\.\.$)*/.exec(target)[0].split('..').length - 1;
    const rest = target.split('/').slice(up);
    if (
      path.isAbsolute(target) ||
      path.win32.isAbsolute(target) ||
      rest.includes('..') ||
      up >= name.split('/').length
    ) {
      problems.push(`${name} leads out of the package`);
    }
  }
  assert.deepEqual(problems, [], `Not fit for a release: ${app}`);
}

/** Fails with all that does not belong into the package `app`. */
export function auditPackage(app, folders = buildFolders()) {
  assertLinksInside(app);
  const { host, resources, system } = appFiles(app);
  const archive = path.join(resources, 'app.asar');
  const isReal = (file, kind) =>
    fs.lstatSync(file, { throwIfNoEntry: false })?.[kind]();
  assert.ok(isReal(resources, 'isDirectory'), `${resources} is not a folder`);
  for (const file of [host, archive]) {
    assert.ok(isReal(file, 'isFile'), `${file} is not a file`);
  }

  const problems = [];
  const inspect = (name, content, paths) => {
    for (const [what, pattern] of Object.entries(SECRETS)) {
      if (pattern.test(content)) problems.push(`${name} contains ${what}`);
    }
    for (const folder of paths) {
      const forms = [
        folder,
        folder.replaceAll('\\', '/'),
        folder.replaceAll('\\', '\\\\'),
      ];
      if (forms.some((form) => content.includes(form))) {
        problems.push(`${name} names a folder of the machine that built it`);
      }
    }
  };
  const isUnwanted = (name) =>
    name.split('/').some((part) => UNWANTED.some((rule) => rule.test(part)));

  const own = path.relative(app, resources).replaceAll('\\', '/');
  const allowed = [
    /^app\.asar$/,
    /^LICENSE-(APACHE|MIT)\.txt$/,
    ...RESOURCES[system],
  ];
  for (const { entry, name } of walk(app)) {
    if (isUnwanted(name)) problems.push(`${name} is of an unwanted kind`);
    if (entry.isSymbolicLink()) {
      if (!fs.existsSync(path.join(app, name))) {
        problems.push(`${name} leads nowhere`);
      }
    } else if (!entry.isFile()) {
      problems.push(`${name} is not a file`);
    }
    if (!name.startsWith(`${own}/`)) continue;
    const resource = name.slice(own.length + 1);
    if (resource === path.basename(host)) continue;
    if (!allowed.some((rule) => rule.test(resource))) {
      problems.push(`${name} is not expected`);
    }
  }

  const asar = readAsar(archive);
  for (const [name, { from, to }] of asar.files) {
    const shown = `app.asar/${name}`;
    if (isUnwanted(name)) problems.push(`${shown} is of an unwanted kind`);
    if (!ARCHIVE.some((rule) => rule.test(name))) {
      problems.push(`${shown} is not expected`);
    }
    inspect(shown, asar.bytes.toString('latin1', from, to), folders);
  }
  // Rust programs name the folders of their sources, so only for secrets.
  inspect(path.basename(host), fs.readFileSync(host, 'latin1'), []);

  assert.deepEqual(problems, [], `Not fit for a release: ${app}`);
}

/** All that can be told about a package without starting it. */
export function checkPackage(app) {
  auditPackage(app);
  assertProtected(app);
}

if (import.meta.main) {
  const app = path.resolve(process.argv[2]);
  checkPackage(app);
  console.log(`${app} is intact and has no unexpected files.`);
}
