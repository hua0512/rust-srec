// What a package needs so that Electron notices when `app.asar` was changed.
// `package.mjs` checks every new package for it, and `check-integrity.mjs` shows
// that the app then does not run.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';

/** Marks the settings of Electron's fuses inside its program. */
const FUSES = 'dL7pKGdnNz796PbbjQWNKmHXBZaB9tsX';

/** By their position. The rest keep Electron's defaults. */
const expectedFuses = (system) => ({
  runAsNode: [0, '0'],
  enableNodeOptionsEnvironmentVariable: [2, '0'],
  enableNodeCliInspectArguments: [3, '0'],
  // Electron checks its archive on Windows and macOS only.
  enableEmbeddedAsarIntegrityValidation: [4, system === 'linux' ? '0' : '1'],
  onlyLoadAppFromAsar: [5, '1'],
  grantFileProtocolExtraPrivileges: [7, '0'],
});

export const sha256 = (bytes) =>
  createHash('sha256').update(bytes).digest('hex');

/** The files in `app`: the folder with its program, or `rust-srec.app`. */
export function appFiles(app) {
  if (app.endsWith('.app')) {
    const contents = path.join(app, 'Contents');
    return {
      system: 'darwin',
      host: path.join(contents, 'Resources', 'rust-srec-desktop-host'),
      program: path.join(contents, 'MacOS/rust-srec-desktop'),
      fuses: path.join(
        contents,
        'Frameworks/Electron Framework.framework/Electron Framework',
      ),
      resources: path.join(contents, 'Resources'),
      info: path.join(contents, 'Info.plist'),
    };
  }
  const windows = path.join(app, 'rust-srec-desktop.exe');
  const system = fs.existsSync(windows) ? 'win32' : 'linux';
  const program =
    system === 'win32' ? windows : path.join(app, 'rust-srec-desktop');
  const resources = path.join(app, 'resources');
  const suffix = system === 'win32' ? '.exe' : '';
  const host = path.join(resources, `rust-srec-desktop-host${suffix}`);
  return { system, host, program, fuses: program, resources };
}

const isCount = (value) => Number.isSafeInteger(value) && value >= 0;
const isHash = (value) =>
  typeof value === 'string' && /^[\da-f]{64}$/.test(value);

function* entriesOf(folder, base = '') {
  const { files } = folder;
  assert.ok(files && typeof files === 'object', `No files in ${base || '/'}`);
  for (const [name, entry] of Object.entries(files)) {
    const shown = `app.asar/${base}${name}`;
    assert.ok(!/^\.{0,2}$|[/\\\0]/.test(name), `${shown} has an unsafe name`);
    assert.ok(entry && typeof entry === 'object', `${shown} is malformed`);
    if (entry.files !== undefined) yield* entriesOf(entry, `${base}${name}/`);
    else yield { name: base + name, shown, entry };
  }
}

/** Fails unless `content` is what the hashes of its entry are for. */
function assertContent(shown, content, integrity) {
  const { algorithm, hash, blockSize, blocks } = integrity ?? {};
  assert.ok(
    algorithm === 'SHA256' &&
      isHash(hash) &&
      isCount(blockSize) &&
      blockSize > 0 &&
      Array.isArray(blocks) &&
      blocks.every(isHash),
    `${shown} has no valid hashes`,
  );
  const found = [];
  for (let at = 0; at < content.length; at += blockSize) {
    found.push(sha256(content.subarray(at, at + blockSize)));
  }
  // `@electron/asar` ends with an empty block where the last one is full.
  if (blocks.length === found.length + 1) found.push(sha256(''));
  assert.ok(
    sha256(content) === hash && blocks.join() === found.join(),
    `${shown} was changed`,
  );
}

/**
 * Reads the archive of the app and fails unless it holds the files that its
 * header describes, each with the content that its hashes are for, and nothing
 * else. This finds damage: whoever can write the archive can write new hashes.
 */
export function readAsar(file) {
  const bytes = fs.readFileSync(file);
  assert.ok(bytes.length >= 16, 'app.asar is cut off');
  const [four, headerSize, inner, length] = [0, 4, 8, 12].map((at) =>
    bytes.readUInt32LE(at),
  );
  const start = 8 + headerSize;
  assert.ok(
    four === 4 &&
      headerSize === inner + 4 &&
      inner === 4 + Math.ceil(length / 4) * 4 &&
      start <= bytes.length,
    'app.asar has a malformed header or is cut off',
  );
  const header = bytes.subarray(16, 16 + length);
  const tree = JSON.parse(header.toString());
  // Otherwise a name could be there twice, and Electron might read the other.
  assert.equal(JSON.stringify(tree), header.toString(), 'An ambiguous header');

  const files = new Map();
  for (const { name, shown, entry } of entriesOf(tree)) {
    assert.ok(
      entry.link === undefined && !entry.unpacked,
      `${shown} is not inside the archive`,
    );
    const { size, offset } = entry;
    const from = start + Number(offset);
    const to = from + size;
    assert.ok(
      isCount(size) &&
        typeof offset === 'string' &&
        /^(0|[1-9]\d*)$/.test(offset) &&
        isCount(to),
      `${shown} has a malformed place`,
    );
    assert.ok(to <= bytes.length, `${shown} ends after the archive`);
    assertContent(shown, bytes.subarray(from, to), entry.integrity);
    files.set(name, { entry, from, to });
  }
  let end = start;
  const places = [...files.values()].sort(
    (a, b) => a.from - b.from || a.to - b.to,
  );
  for (const { from, to } of places) {
    assert.equal(from, end, 'app.asar has bytes of no file or of two');
    end = to;
  }
  assert.equal(end, bytes.length, 'app.asar has bytes of no file');
  return { bytes, header, files };
}

/**
 * Fails unless the archive is intact and, where Electron can check it, protected
 * by the fuses and the hash that Electron compares it with.
 */
export function assertProtected(app) {
  const files = appFiles(app);
  const electron = fs.readFileSync(files.fuses);
  const marks = [];
  for (let at = -1; (at = electron.indexOf(FUSES, at + 1)) !== -1;) {
    marks.push(at + FUSES.length);
  }
  assert.equal(marks.length, 1, 'Electron has its fuses once');
  // After the version and the number of fuses.
  const states = electron.toString('latin1', marks[0] + 2, marks[0] + 10);
  assert.equal(electron[marks[0]], 1, 'The version of the fuses');
  for (const [name, [position, state]] of Object.entries(
    expectedFuses(files.system),
  )) {
    assert.equal(states[position], state, `The fuse ${name}`);
  }

  const asar = readAsar(path.join(files.resources, 'app.asar'));
  const headerHash = sha256(asar.header);
  if (files.system === 'darwin') {
    const query = ['-extract', 'ElectronAsarIntegrity', 'json', '-o', '-'];
    const record = execFileSync('plutil', [...query, files.info]);
    assert.deepEqual(JSON.parse(record.toString()), {
      'Resources/app.asar': { algorithm: 'SHA256', hash: headerHash },
    });
  }
  if (files.system === 'win32') {
    // As electron-builder writes it into the resources of the program.
    const file = String.raw`resources\app.asar`;
    const record = JSON.stringify([{ file, alg: 'SHA256', value: headerHash }]);
    assert.ok(electron.includes(record), 'The archive hash');
  }
  if (files.system === 'darwin') {
    const verify = ['--verify', '--deep', '--strict', '--verbose=2'];
    execFileSync('codesign', [...verify, app], { stdio: 'inherit' });
  }
}
