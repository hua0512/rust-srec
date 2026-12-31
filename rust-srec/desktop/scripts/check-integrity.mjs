// Shows on a copy that an unpacked app starts as it was built, and that Electron
// ends it once its archive is damaged:
//
//   pnpm check:integrity [--static] [release/rust-srec |
//                         release/linux-unpacked | release/mac-arm64/rust-srec.app]
//
// Before that it shows that `package-audit.mjs` finds such damage. With
// `--static` it ends there and starts nothing of the app.
//
// On Linux, Electron does not check the archive, so there only the intact app is
// started. It needs an X display, such as that of `xvfb-run`.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { parseArgs } from 'node:util';

import {
  anchors,
  builtApp,
  copyApp,
  isolate,
  LIMIT_MS,
  repair,
} from './isolated-app.mjs';
import { checkPackage } from './package-audit.mjs';
import { appFiles, readAsar, sha256 } from './package-integrity.mjs';

const { values: options, positionals } = parseArgs({
  allowPositionals: true,
  options: { static: { type: 'boolean', default: false } },
});
const source = path.resolve(positionals[0] ?? builtApp());
checkPackage(source);
console.log('The package is intact.');

const { work, app } = copyApp(source);
const { system, program, resources } = appFiles(app);
const archive = path.join(resources, 'app.asar');
const intactArchive = path.join(appFiles(source).resources, 'app.asar');

checkAudit();
if (options.static) process.exit();

const { env, flags, makeHome, shellFolder } = await isolate(work);
const builtAnchors = anchors(source);

const intact = start();
assert.deepEqual(
  [intact.signal, intact.status, intact.ran],
  [null, 0, true],
  intact.stderr,
);
console.log('The intact app starts.');

for (const damage of system === 'linux' ? [] : [damageHeader, damageFile]) {
  const { name, expected, found } = damage();
  assert.notEqual(expected, found);
  const { signal, status, stderr, ran } = start();
  const refusal = `Integrity check failed for asar archive entry '${name}' (${expected} vs ${found}, `;
  assert.ok(stderr.includes(refusal), `Not refused for its hash: ${stderr}`);
  assert.ok(signal !== null || status !== 0, 'It ended as if all was well');
  assert.ok(!ran, 'Code of the app ran');
  console.log(`With damage to ${name} Electron ends it (${signal ?? status}):`);
  console.log(`  expected ${expected}\n  found    ${found}`);
  repair(intactArchive, archive);
}
assert.deepEqual(anchors(app), builtAnchors, 'The program was changed');

/** Damages the copy in a few ways and has it checked without starting it. */
function checkAudit() {
  const page = 'page/index.desktop.html';
  const cases = {
    [`app.asar/${page} was changed`]: () => {
      const asar = readAsar(archive);
      asar.bytes[asar.files.get(page).from] ^= 1;
      fs.writeFileSync(archive, asar.bytes);
    },
    'ends after the archive': () =>
      fs.truncateSync(archive, fs.statSync(archive).size - 1),
  };
  for (const [refusal, damage] of Object.entries(cases)) {
    damage();
    assert.throws(
      () => checkPackage(app),
      (error) => error.message.includes(refusal),
    );
    repair(intactArchive, archive);
    console.log(`The audit refuses it: ${refusal}.`);
  }
  checkPackage(app);
}

/**
 * Starts the app only to end it. It does so in its own code, which first makes
 * its data folder.
 */
function start() {
  assert.deepEqual(anchors(app), builtAnchors, 'The program was changed');
  makeHome();
  const { error, signal, status, stderr } = spawnSync(
    program,
    [...flags, '--quit'],
    { env, encoding: 'utf8', timeout: LIMIT_MS },
  );
  assert.ifError(error);
  return { signal, status, stderr, ran: fs.existsSync(shellFolder) };
}

/** Changes a letter in the content of a file, but not the hash of the file. */
function damageFile() {
  const name = 'package.json';
  const asar = readAsar(archive);
  const { entry, from, to } = asar.files.get(name);
  const content = asar.bytes.subarray(from, to);
  const { description } = JSON.parse(content.toString());
  const letter = description.startsWith('X') ? 'Y' : 'X';
  content.write(letter, content.indexOf(description));
  assert.equal(
    JSON.parse(content.toString()).description,
    letter + description.slice(1),
  );
  fs.writeFileSync(archive, asar.bytes);
  return { name, expected: entry.integrity.hash, found: sha256(content) };
}

/** Changes a letter in the name of an icon, but not the hash of the header. */
function damageHeader() {
  const asar = readAsar(archive);
  const expected = sha256(asar.header);
  const [icon] = Object.keys(
    JSON.parse(asar.header.toString()).files.icons.files,
  );
  const at = asar.header.indexOf(`"${icon}"`) + icon.length;
  asar.header.write(
    asar.header.toString('latin1', at, at + 1).toUpperCase(),
    at,
  );
  assert.ok(JSON.parse(asar.header.toString()).files.icons);
  fs.writeFileSync(archive, asar.bytes);
  return { name: '<header>', expected, found: sha256(asar.header) };
}
