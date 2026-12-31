// Signs the checksums of a release and checks them, both without a network:
//
//   node release-checksums.mjs sign --dir <folder> --release rust-srec-vX.Y.Z
//        --expected <list of the workflow> --key <file>
//   node release-checksums.mjs verify --dir <folder> --release rust-srec-vX.Y.Z
//
// The folder holds all files of the release and nothing else, and `sign` fails
// unless they are the ones that `release-draft.mjs` listed. `SHA256SUMS` is a
// list as `sha256sum` writes it, and `SHA256SUMS.sig` its signature by
// `ssh-keygen`. The signature is made for the tag of the release, so that of
// another release does not fit. The public keys come from `--signers`, by default
// the ones that the documentation site serves, and never from the release.
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { pipeline } from 'node:stream/promises';
import { parseArgs } from 'node:util';

const SUMS = 'SHA256SUMS';
const SIGNATURE = `${SUMS}.sig`;
const IDENTITY = 'rust-srec-release';
const SIGNERS = path.resolve(
  import.meta.dirname,
  '../../docs/public/release-signers',
);

const RELEASE = /^rust-srec-v(0|[1-9]\d*)(\.(0|[1-9]\d*)){2}$/;
/** Without separators, so a name cannot lead out of the folder. */
const NAME = /^rust-srec-[A-Za-z0-9._-]*[A-Za-z0-9]$/;
const LINE = /^([0-9a-f]{64}) {2}(\S+)$/;
/** One key per line, for nothing but releases of rust-srec. */
const SIGNER =
  /^rust-srec-release namespaces="rust-srec-v\*" (sk-ssh-ed25519@openssh\.com|ssh-ed25519) [A-Za-z0-9+/]+=*( [\w@.-]+)?$/;

/** Something about the release, and not about this program, is wrong. */
export class ReleaseError extends Error {}

export function check(isTrue, message) {
  if (!isTrue) throw new ReleaseError(message);
}

export function checkRelease(release) {
  check(RELEASE.test(release ?? ''), `Not the tag of a release: ${release}`);
}

/** The names must also be different where upper and lower case are the same. */
function checkNames(names) {
  for (const name of names) check(NAME.test(name), `Unsafe name: ${name}`);
  const different = new Set(names.map((name) => name.toLowerCase()));
  check(different.size === names.length, 'Two files have the same name.');
}

/** The names of the files in the folder, without the list and its signature. */
function releaseFiles(folder) {
  const names = [];
  for (const entry of fs.readdirSync(folder, { withFileTypes: true })) {
    check(entry.isFile(), `Not a regular file: ${entry.name}`);
    if (![SUMS, SIGNATURE].includes(entry.name)) names.push(entry.name);
  }
  check(names.length > 0, 'The folder has no files of a release.');
  checkNames(names);
  return names.sort();
}

async function sha256(file) {
  const hash = createHash('sha256');
  await pipeline(fs.createReadStream(file), hash);
  return hash.digest('hex');
}

function render(sums) {
  let text = '';
  for (const [name, sum] of sums) text += `${sum}  ${name}\n`;
  return text;
}

/** The list for the files in a folder that has none yet. */
export async function checksums(folder) {
  for (const name of [SUMS, SIGNATURE]) {
    check(!fs.existsSync(path.join(folder, name)), `${name} is already there.`);
  }
  const sums = new Map();
  for (const name of releaseFiles(folder)) {
    sums.set(name, await sha256(path.join(folder, name)));
  }
  return render(sums);
}

/** Accepts only what `render` writes, so there is one way to read a list. */
function parse(text, shown = SUMS) {
  const sums = new Map();
  for (const line of text.split('\n').slice(0, -1)) {
    const [, sum, name] = LINE.exec(line) ?? [];
    check(name && !sums.has(name), `Malformed line in ${shown}: ${line}`);
    sums.set(name, sum);
  }
  check(sums.size > 0 && render(sums) === text, `${shown} is malformed.`);
  checkNames([...sums.keys()]);
  return sums;
}

/** Without `input` it can ask for the passphrase of a key on the terminal. */
function sshKeygen(args, input) {
  const { error, status, stdout, stderr } = spawnSync('ssh-keygen', args, {
    input,
    encoding: 'utf8',
    stdio: [input === undefined ? 'inherit' : 'pipe', 'pipe', 'pipe'],
  });
  if (error) throw error;
  return { ok: status === 0, message: `${stdout}${stderr}`.trim() };
}

function checkSigners(signers, folder) {
  check(
    fs.existsSync(signers),
    `There are no public keys in ${signers}, so releases are not signed.`,
  );
  const inside = path.relative(
    fs.realpathSync(folder),
    fs.realpathSync(signers),
  );
  check(
    path.isAbsolute(inside) || inside.split(path.sep)[0] === '..',
    'The public keys must not come with the files that they are for.',
  );
  const lines = fs
    .readFileSync(signers, 'utf8')
    .split(/\r?\n/)
    .filter((line) => line !== '' && !line.startsWith('#'));
  check(lines.length > 0, `There are no public keys in ${signers}.`);
  for (const line of lines) {
    check(SIGNER.test(line), `Not a key for releases in ${signers}: ${line}`);
  }
}

/** Fails unless the signature of the list is by a known key for this release. */
function checkSignature(list, signature, release, signers) {
  const args = ['-Y', 'verify', '-f', signers, '-I', IDENTITY, '-n', release];
  const { ok, message } = sshKeygen([...args, '-s', signature], list);
  check(ok, `The signature is not valid for ${release}: ${message}`);
  return message;
}

/** Fails with every file that differs between two lists. */
function compare(found, wanted, message) {
  const problems = [...found.keys()]
    .filter((name) => !wanted.has(name))
    .map((name) => `${name} is not in the list`);
  for (const [name, sum] of wanted) {
    if (!found.has(name)) problems.push(`${name} is missing`);
    else if (found.get(name) !== sum) problems.push(`${name} was changed`);
  }
  check(problems.length === 0, `${message}\n${problems.join('\n')}`);
}

export async function sign({ dir, release, expected, key, signers = SIGNERS }) {
  checkRelease(release);
  checkSigners(signers, dir);
  const text = await checksums(dir);
  const wanted = parse(fs.readFileSync(expected, 'utf8'), expected);
  compare(parse(text), wanted, 'Not signed, since these are other files:');

  const work = fs.mkdtempSync(path.join(os.tmpdir(), 'rust-srec-sign-'));
  try {
    const list = path.join(work, SUMS);
    const signature = path.join(work, SIGNATURE);
    fs.writeFileSync(list, text);
    const signed = sshKeygen(['-Y', 'sign', '-f', key, '-n', release, list]);
    check(signed.ok, `Could not sign: ${signed.message}`);
    // Nothing that users could not check gets to the files of the release.
    checkSignature(fs.readFileSync(list), signature, release, signers);
    for (const file of [list, signature]) {
      const target = path.join(dir, path.basename(file));
      fs.copyFileSync(file, target, fs.constants.COPYFILE_EXCL);
    }
  } finally {
    fs.rmSync(work, { recursive: true, force: true });
  }
  return verify({ dir, release, signers });
}

export async function verify({ dir, release, signers = SIGNERS }) {
  checkRelease(release);
  checkSigners(signers, dir);
  const names = releaseFiles(dir);
  for (const name of [SUMS, SIGNATURE]) {
    check(
      fs.existsSync(path.join(dir, name)),
      `${name} is missing: this release is NOT signed.`,
    );
  }
  const list = fs.readFileSync(path.join(dir, SUMS));
  const signature = path.join(dir, SIGNATURE);
  const message = checkSignature(list, signature, release, signers);

  const sums = parse(list.toString());
  const found = new Map();
  for (const name of names) {
    found.set(name, await sha256(path.join(dir, name)));
  }
  compare(found, sums, 'Not as signed:');
  return `${message}\nAll ${sums.size} files are those of ${release}.`;
}

const COMMANDS = new Map([
  ['sign', sign],
  ['verify', verify],
]);

async function main() {
  const { values, positionals } = parseArgs({
    allowPositionals: true,
    options: {
      dir: { type: 'string' },
      release: { type: 'string' },
      expected: { type: 'string' },
      key: { type: 'string' },
      signers: { type: 'string' },
    },
  });
  const [command, ...rest] = positionals;
  const known = COMMANDS.get(command);
  check(
    known && rest.length === 0 && values.dir,
    'Use `sign` or `verify` with `--dir` and `--release`.',
  );
  const isSign = command === 'sign';
  for (const name of ['expected', 'key']) {
    check(
      isSign === (values[name] !== undefined),
      `\`--${name}\` is for \`sign\`, which needs it.`,
    );
  }
  console.log(await known(values));
}

if (
  process.argv[1] &&
  fs.realpathSync(process.argv[1]) === import.meta.filename
) {
  try {
    await main();
  } catch (error) {
    if (!(error instanceof ReleaseError)) throw error;
    console.error(error.message);
    process.exitCode = 1;
  }
}
