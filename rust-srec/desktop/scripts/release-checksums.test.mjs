import { execFileSync, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

import { afterAll, beforeAll, beforeEach, expect, it } from 'vitest';

import { checksums, sign, verify } from './release-checksums.mjs';

const RELEASE = 'rust-srec-v1.2.3';
const DEB = 'rust-srec-desktop-x86_64-unknown-linux-gnu.deb';
const MSI = 'rust-srec-desktop-x86_64-pc-windows-msvc.msi';

let work;
let dir;
let key;
let signers;
let expected;

/** Makes a key that is thrown away after the tests. */
function makeKey(name) {
  const file = path.join(work, name);
  const args = ['-q', '-t', 'ed25519', '-N', '', '-C', 'test', '-f', file];
  execFileSync('ssh-keygen', args);
  return file;
}

function signersFor(file) {
  const target = `${file}.signers`;
  const line = fs.readFileSync(`${file}.pub`, 'utf8');
  fs.writeFileSync(
    target,
    `# Test\nrust-srec-release namespaces="rust-srec-v*" ${line}`,
  );
  return target;
}

const inDir = (name) => path.join(dir, name);

beforeAll(() => {
  work = fs.mkdtempSync(path.join(os.tmpdir(), 'rust-srec-release-test-'));
  key = makeKey('key');
  signers = signersFor(key);
});
afterAll(() => fs.rmSync(work, { recursive: true, force: true }));

beforeEach(async () => {
  dir = fs.mkdtempSync(path.join(work, 'release-'));
  fs.writeFileSync(inDir(DEB), 'deb');
  fs.writeFileSync(inDir(MSI), 'msi');
  expected = `${dir}.txt`;
  fs.writeFileSync(expected, await checksums(dir));
});

/** Signs a list as it is, which `sign` would never write. */
function signList(text) {
  fs.writeFileSync(inDir('SHA256SUMS'), text);
  fs.rmSync(inDir('SHA256SUMS.sig'), { force: true });
  const args = ['-q', '-Y', 'sign', '-f', key, '-n', RELEASE];
  execFileSync('ssh-keygen', [...args, inDir('SHA256SUMS')], {
    stdio: 'ignore',
  });
}

it('signs what the usual tools can check', async () => {
  const message = await sign({ dir, release: RELEASE, key, signers, expected });
  expect(message).toContain(`Good "${RELEASE}" signature`);
  expect(message).toContain(`All 2 files are those of ${RELEASE}`);
  expect(fs.readFileSync(inDir('SHA256SUMS'), 'utf8')).toMatch(
    new RegExp(`^[0-9a-f]{64}  ${MSI}\\n[0-9a-f]{64}  ${DEB}\\n$`),
  );
  // It never replaces a list that is already there.
  await expect(
    sign({ dir, release: RELEASE, key, signers, expected }),
  ).rejects.toThrow('already there');
});

it('accepts only the signature of a known key for the same release', async () => {
  await sign({ dir, release: RELEASE, key, signers, expected });
  const other = signersFor(makeKey(`other-${path.basename(dir)}`));
  await expect(
    verify({ dir, release: RELEASE, signers: other }),
  ).rejects.toThrow('signature is not valid');
  await expect(
    verify({ dir, release: 'rust-srec-v1.2.4', signers }),
  ).rejects.toThrow('not valid for rust-srec-v1.2.4');
});

it('leaves nothing behind when the key is not a known one', async () => {
  const other = makeKey(`other-${path.basename(dir)}`);
  await expect(
    sign({ dir, release: RELEASE, key: other, signers, expected }),
  ).rejects.toThrow('signature is not valid');
  expect(fs.readdirSync(dir).sort()).toEqual([MSI, DEB].sort());
});

it('signs only the files that were expected', async () => {
  const attempt = () => sign({ dir, release: RELEASE, key, signers, expected });
  fs.writeFileSync(inDir(DEB), 'bed');
  fs.rmSync(inDir(MSI));
  fs.writeFileSync(inDir('rust-srec-extra'), '');
  await expect(attempt()).rejects.toThrow(
    `other files:\nrust-srec-extra is not in the list\n${MSI} is missing\n${DEB} was changed`,
  );
  fs.writeFileSync(expected, '');
  await expect(attempt()).rejects.toThrow('malformed');
  expect(fs.existsSync(inDir('SHA256SUMS'))).toBe(false);
});

it('finds changed, missing and added files', async () => {
  await sign({ dir, release: RELEASE, key, signers, expected });
  fs.writeFileSync(inDir(DEB), 'bed');
  fs.rmSync(inDir(MSI));
  fs.writeFileSync(inDir('rust-srec-extra'), '');
  await expect(verify({ dir, release: RELEASE, signers })).rejects.toThrow(
    `Not as signed:\nrust-srec-extra is not in the list\n${MSI} is missing\n${DEB} was changed`,
  );
});

it('does not take a changed list or an unsigned release for signed', async () => {
  await expect(verify({ dir, release: RELEASE, signers })).rejects.toThrow(
    'NOT signed',
  );
  await sign({ dir, release: RELEASE, key, signers, expected });
  fs.appendFileSync(inDir('SHA256SUMS'), '\n');
  await expect(verify({ dir, release: RELEASE, signers })).rejects.toThrow(
    'signature is not valid',
  );
  fs.rmSync(inDir('SHA256SUMS.sig'));
  await expect(verify({ dir, release: RELEASE, signers })).rejects.toThrow(
    'NOT signed',
  );
});

it('refuses lists that can be read in more than one way', async () => {
  const sum = 'a'.repeat(64);
  const line = `${sum}  ${DEB}\n`;
  for (const text of [
    '',
    line + line,
    line.trimEnd(),
    line.replace('\n', '\r\n'),
    line.replace('  ', ' *'),
    `${line}\n`,
    line.toUpperCase(),
    `${sum}  ../${DEB}\n`,
    `${sum}  /etc/rust-srec-x\n`,
    `${sum}  rust-srec-a/../../b\n`,
    `${sum}  rust-srec-a\\b\n`,
    `${sum}  rust-srec-a:b\n`,
    `${line}${sum}  ${DEB.replace('desktop', 'Desktop')}\n`,
  ]) {
    signList(text);
    await expect(
      verify({ dir, release: RELEASE, signers }),
      JSON.stringify(text),
    ).rejects.toThrow(/alformed|Unsafe name|same name/);
  }
});

it('refuses folders and names that do not belong to a release', async () => {
  const attempt = () => sign({ dir, release: RELEASE, key, signers, expected });
  fs.mkdirSync(inDir('rust-srec-folder'));
  await expect(attempt()).rejects.toThrow('Not a regular file');
  fs.rmdirSync(inDir('rust-srec-folder'));
  fs.writeFileSync(inDir('notes.txt'), '');
  await expect(attempt()).rejects.toThrow('Unsafe name');
  fs.rmSync(inDir('notes.txt'));
  for (const release of [
    undefined,
    'v1.2.3',
    'main',
    'rust-srec-v1.2',
    'rust-srec-v1.2.3-rc1',
    'rust-srec-v01.2.3',
    'rust-srec-v1.2.3\n',
  ]) {
    await expect(
      sign({ dir, release, key, signers, expected }),
    ).rejects.toThrow('Not the tag of a release');
  }
});

it('trusts only separate public keys that are for releases alone', async () => {
  await sign({ dir, release: RELEASE, key, signers, expected });
  const publicKey = fs.readFileSync(`${key}.pub`, 'utf8');
  const attempt = (file) => verify({ dir, release: RELEASE, signers: file });
  await expect(attempt(path.join(work, 'none'))).rejects.toThrow(
    'releases are not signed',
  );
  const bad = path.join(work, 'bad.signers');
  for (const text of [
    '',
    `* ${publicKey}`,
    `rust-srec-release ${publicKey}`,
    `rust-srec-release cert-authority,namespaces="rust-srec-v*" ${publicKey}`,
  ]) {
    fs.writeFileSync(bad, text);
    await expect(attempt(bad)).rejects.toThrow(/no public keys|Not a key for/);
  }
  const own = fs.mkdtempSync(path.join(work, 'release-'));
  const inside = path.join(own, 'release-signers');
  fs.copyFileSync(signers, inside);
  await expect(
    verify({ dir: own, release: RELEASE, signers: inside }),
  ).rejects.toThrow('must not come with');
});

it('says by its exit code whether a release is signed', () => {
  const run = (...args) =>
    spawnSync(
      process.execPath,
      [path.join(import.meta.dirname, 'release-checksums.mjs'), ...args],
      { encoding: 'utf8' },
    );
  const options = ['--dir', dir, '--release', RELEASE, '--signers', signers];
  const signing = [...options, '--key', key, '--expected', expected];
  const unsigned = run('verify', ...options);
  expect([unsigned.status, unsigned.stdout]).toEqual([1, '']);
  expect(run('sign', ...signing).status).toBe(0);
  expect(run('verify', ...options).status).toBe(0);
  expect(run('verify', ...signing).status).toBe(1);
  expect(run('sign', ...options, '--key', key).status).toBe(1);
  // Names that every object has are no commands either.
  for (const name of [undefined, 'constructor', 'toString', '__proto__']) {
    const other = run(...(name ? [name] : []), ...options);
    expect([other.status, other.stdout], name).toEqual([1, '']);
    expect(other.stderr).toContain('Use `sign` or `verify`');
  }
});
