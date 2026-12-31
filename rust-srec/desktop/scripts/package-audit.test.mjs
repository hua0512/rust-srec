import { createHash } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

import { afterEach, beforeEach, expect, it, onTestFinished, vi } from 'vitest';

import { auditPackage } from './package-audit.mjs';

const BUILD = path.join(path.parse(os.tmpdir()).root, 'home', 'someone');
const ARCHIVE = {
  'package.json': '{}',
  'dist/main.cjs': '//# sourceMappingURL=main.cjs.map',
  'dist/preload.cjs': '',
  'icons/tray@2x.png': '',
  'page/index.desktop.html': '',
  'page/assets/app-B_x-1.js': 'const mark = "-----BEGIN PRIVATE KEY-----";',
};

let app;

beforeEach(() => {
  app = fs.mkdtempSync(path.join(os.tmpdir(), 'rust-srec-audit-test-'));
});
afterEach(() => fs.rmSync(app, { recursive: true, force: true }));

const sha256 = (text) => createHash('sha256').update(text).digest('hex');

/** Writes an archive as `@electron/asar` does, but for what `change` does. */
function makeAsar(contents, change = () => {}) {
  const tree = { files: {} };
  let content = '';
  for (const [name, text] of Object.entries(contents)) {
    const parts = name.split('/');
    const file = parts.pop();
    let folder = tree;
    for (const part of parts) folder = folder.files[part] ??= { files: {} };
    const hash = sha256(text);
    folder.files[file] = {
      size: text.length,
      offset: `${content.length}`,
      integrity: { algorithm: 'SHA256', hash, blockSize: 4096, blocks: [hash] },
    };
    content += text;
  }
  change(tree.files);
  const header = JSON.stringify(tree);
  const padded = Math.ceil(header.length / 4) * 4;
  const sizes = Buffer.alloc(16);
  sizes.writeUInt32LE(4, 0);
  sizes.writeUInt32LE(padded + 8, 4);
  sizes.writeUInt32LE(padded + 4, 8);
  sizes.writeUInt32LE(header.length, 12);
  return `${sizes.toString('latin1')}${header.padEnd(padded, '\0')}${content}`;
}

/** Lays out a Linux package with these files in the archive and next to it. */
function audit(archive = {}, files = {}) {
  for (const [name, text] of Object.entries({
    'rust-srec-desktop': '',
    'resources/app.asar': makeAsar({ ...ARCHIVE, ...archive }),
    'resources/rust-srec-desktop-host': 'named in /home/someone/.cargo',
    'resources/LICENSE-MIT.txt': '',
    'resources/ffmpeg/lib/libavutil.so.61': '',
    ...files,
  })) {
    const file = path.join(app, name);
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, text, 'latin1');
  }
  auditPackage(app, [BUILD]);
}

it('accepts what belongs into a package', () => {
  expect(() => audit()).not.toThrow();
});

it('refuses unexpected and sensitive files', () => {
  for (const name of ['.env', 'page/app.js.map', 'dist/main.ts', 'notes.md']) {
    expect(() => audit({ [name]: '' }), name).toThrow(`app.asar/${name} is`);
  }
  for (const name of [
    'locales/signing.PFX',
    '.npmrc',
    'resources/settings.json',
    'resources/ffmpeg/bin/ffplay',
  ]) {
    expect(() => audit({}, { [name]: '' }), name).toThrow(`${name} is`);
    fs.rmSync(path.join(app, name));
  }
});

it('refuses an archive that is not what its header says', () => {
  const page = 'page/index.desktop.html';
  const contents = { ...ARCHIVE, [page]: '<html>' };
  const refuse = (asar, problem) =>
    expect(() => audit({}, { 'resources/app.asar': asar }), problem).toThrow(
      problem,
    );
  const intact = makeAsar(contents);
  expect(() => audit({}, { 'resources/app.asar': intact })).not.toThrow();
  refuse(intact.replace('<html>', '<htmk>'), `app.asar/${page} was changed`);
  refuse(intact.slice(0, -1), 'ends after the archive');
  refuse(`${intact} `, 'bytes of no file');
  refuse(intact.slice(0, 40), 'cut off');
  refuse(intact.slice(0, 8), 'cut off');

  const changes = [
    [(entry) => delete entry.integrity, 'no valid hashes'],
    [(entry) => (entry.integrity.algorithm = 'MD5'), 'no valid hashes'],
    [(entry) => (entry.integrity.hash = ''), 'no valid hashes'],
    [(entry) => (entry.integrity.blockSize = 0), 'no valid hashes'],
    [(entry) => delete entry.integrity.blocks, 'no valid hashes'],
    [(entry) => (entry.integrity.blocks = []), 'was changed'],
    [(entry) => (entry.integrity.blocks = [sha256('')]), 'was changed'],
    [(entry) => (entry.integrity.hash = sha256('')), 'was changed'],
    [(entry) => (entry.size = -1), 'malformed place'],
    [(entry) => (entry.size = 1.5), 'malformed place'],
    [(entry) => (entry.size = 1e9), 'ends after the archive'],
    [(entry) => (entry.offset = '-1'), 'malformed place'],
    [(entry) => (entry.offset = 0), 'malformed place'],
    [(entry) => (entry.offset = '9'.repeat(30)), 'malformed place'],
    [(entry) => (entry.unpacked = true), 'not inside the archive'],
    [(entry) => (entry.link = 'package.json'), 'not inside the archive'],
  ];
  for (const [change, problem] of changes) {
    const damage = ({ page: { files } }) => change(files['index.desktop.html']);
    refuse(makeAsar(contents, damage), problem);
  }
  const twice = (files) =>
    (files['icons'].files['b.png'] = files['package.json']);
  refuse(makeAsar(contents, twice), 'bytes of no file or of two');
  const name = (files) => (files['..'] = files['package.json']);
  refuse(makeAsar(contents, name), 'unsafe name');
});

/** On Windows, a junction, which every user may make. */
const link = (target, name) =>
  fs.symlinkSync(target, path.join(app, name), 'junction');

it('refuses links that lead out, before it reads through them', () => {
  const outside = fs.mkdtempSync(path.join(os.tmpdir(), 'rust-srec-outside-'));
  onTestFinished(() => fs.rmSync(outside, { recursive: true }));
  audit();
  fs.cpSync(path.join(app, 'resources'), outside, { recursive: true });
  // Reading it would fail in another way.
  fs.writeFileSync(path.join(outside, 'app.asar'), '');
  fs.rmSync(path.join(app, 'resources'), { recursive: true });
  link(outside, 'resources');
  const read = vi.spyOn(fs, 'readFileSync');
  onTestFinished(() => read.mockRestore());
  expect(() => auditPackage(app, [BUILD])).toThrow(
    'resources leads out of the package',
  );
  expect(read).not.toHaveBeenCalled();
});

// Node.js makes the targets of junctions absolute.
it.skipIf(process.platform === 'win32')('follows links only inside', () => {
  audit();
  link('resources/ffmpeg', 'inside');
  link('../../../rust-srec-desktop', 'resources/ffmpeg/lib/libavutil.so.62');
  expect(() => audit()).not.toThrow();
  for (const target of ['..', 'inside/../../..', '/etc', '../../x']) {
    link(target, 'link');
    expect(() => audit(), target).toThrow('link leads out of the package');
    fs.rmSync(path.join(app, 'link'));
  }
  link('nowhere', 'link');
  expect(() => audit()).toThrow('link leads nowhere');
  fs.rmSync(path.join(app, 'link'));
  // An archive elsewhere in the package is not the one that Electron reads.
  fs.renameSync(path.join(app, 'resources/app.asar'), path.join(app, 'other'));
  link('../other', 'resources/app.asar');
  expect(() => auditPackage(app, [BUILD])).toThrow('app.asar is not a file');
});

it('refuses secrets and traces of the machine that built it', () => {
  // Put together here, so that this file does not look like it has any.
  const key = `-----BEGIN ${'PRIVATE KEY'}-----\n${'A'.repeat(64)}`;
  const token = `gh${'p_'}${'a1B2'.repeat(9)}`;
  const page = 'page/assets/app-B_x-1.js';
  for (const [text, problem] of [
    [key, 'a private key'],
    [JSON.stringify(key), 'a private key'],
    [`"${token}"`, 'a GitHub token'],
    [BUILD, 'names a folder'],
    [JSON.stringify(BUILD), 'names a folder'],
    ['//# sourceMappingURL=data:application/json;base64,e30=', 'its sources'],
  ]) {
    expect(() => audit({ [page]: text }), problem).toThrow(problem);
  }
  expect(() => audit({}, { 'resources/rust-srec-desktop-host': key })).toThrow(
    'rust-srec-desktop-host contains a private key',
  );
});
