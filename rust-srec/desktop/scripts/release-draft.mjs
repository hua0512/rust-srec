// Handles the draft that a signed release waits in, before its files are signed
// and published as `.agents/skills/release-rust-srec/references/publish.md` has
// it:
//
//   node release-draft.mjs create --dir <folder> --release rust-srec-vX.Y.Z
//        --revision <commit> --ref <ref of the workflow> --notes <file> --list <file>
//   node release-draft.mjs check --release rust-srec-vX.Y.Z --revision <commit>
//
// `create` is for the release workflow. It makes a new draft or fails, and never
// changes a release or a draft that is there. It also writes the names and
// SHA-256 of the files to `--list`, for the owner of the key to compare. `check`
// changes nothing, and fails unless there is one draft for the tag and no
// published release, and the tag is still on the commit.
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { parseArgs } from 'node:util';

import {
  ReleaseError,
  check,
  checkRelease,
  checksums,
} from './release-checksums.mjs';

const REPOSITORY = 'hua0512/rust-srec';

/** Runs a program and returns its output. Throws if the program fails. */
export function run(program, args) {
  return execFileSync(program, args, {
    encoding: 'utf8',
    env: { ...process.env, GIT_TERMINAL_PROMPT: '0' },
    stdio: ['ignore', 'pipe', 'inherit'],
  });
}

/** Fails unless the tag on GitHub is for `revision`. */
function checkTag(release, revision, exec) {
  check(/^[\da-f]{40}$/.test(revision ?? ''), `Not a commit: ${revision}`);
  const tag = `refs/tags/${release}`;
  const url = `https://github.com/${REPOSITORY}.git`;
  const refs = new Map();
  const output = exec('git', ['ls-remote', url, tag, `${tag}^{}`]);
  for (const line of output.split('\n').filter(Boolean)) {
    const [commit, name] = line.split('\t');
    refs.set(name, commit);
  }
  // An annotated tag is an object of its own, and the second name its commit.
  const commit = refs.get(`${tag}^{}`) ?? refs.get(tag);
  check(commit, `There is no tag ${release} on GitHub.`);
  check(commit === revision, `${release} is ${commit} and not ${revision}.`);
}

/**
 * Has `gh` print one line per page, with only what is needed here: the notes and
 * files of all releases together are more than `run` takes.
 */
const PAGE = `if type == "array" then map({tag_name, draft, html_url})
  else error("not a list of releases") end`;

/** All releases for the tag. Only the list has drafts, which have no tag yet. */
function releasesFor(release, exec) {
  const url = `repos/${REPOSITORY}/releases?per_page=100`;
  const args = ['api', '--method', 'GET', '--paginate', '--jq', PAGE, url];
  const lines = exec('gh', args).split('\n').filter(Boolean);
  const pages = lines.map((line) => JSON.parse(line));
  check(
    pages.length > 0 &&
      pages.every(Array.isArray) &&
      pages
        .flat()
        .every(
          (item) =>
            typeof item?.tag_name === 'string' &&
            typeof item.draft === 'boolean',
        ),
    'GitHub did not answer with a list of releases.',
  );
  return pages.flat().filter(({ tag_name: tag }) => tag === release);
}

/** Makes the draft with all its files at once, or fails. */
export async function create(
  { dir, release, revision, ref, notes, list },
  exec = run,
) {
  checkRelease(release);
  check(
    ref === `refs/tags/${release}`,
    `Run this workflow for the tag ${release} and not for ${ref}.`,
  );
  const text = await checksums(dir);
  checkTag(release, revision, exec);
  for (const { draft, html_url: url } of releasesFor(release, exec)) {
    const kind = draft ? 'a draft' : 'a published release';
    check(
      false,
      `There is ${kind} for ${release}, which stays as it is: ${url}`,
    );
  }
  fs.writeFileSync(list, text, { flag: 'wx' });
  const files = fs.readdirSync(dir).map((name) => path.join(dir, name));
  const options = ['--repo', REPOSITORY, '--draft', '--verify-tag'];
  const about = ['--title', release, '--notes-file', notes];
  exec('gh', ['release', 'create', release, ...options, ...about, ...files]);
  return `The draft for ${release} waits for its signature. Its files:\n${text}`;
}

/** Fails unless the release can still be signed or published. */
export async function checkDraft({ release, revision }, exec = run) {
  checkRelease(release);
  checkTag(release, revision, exec);
  const releases = releasesFor(release, exec);
  check(
    releases.length === 1,
    `There are ${releases.length} releases and drafts for ${release}, not one.`,
  );
  check(releases[0].draft === true, `${release} is already published.`);
  return `There is one draft for ${release}, and the tag is ${revision}.`;
}

const COMMANDS = new Map([
  ['create', { run: create, needs: ['dir', 'ref', 'notes', 'list'] }],
  ['check', { run: checkDraft, needs: [] }],
]);

if (import.meta.main) {
  const { values, positionals } = parseArgs({
    allowPositionals: true,
    options: {
      dir: { type: 'string' },
      release: { type: 'string' },
      revision: { type: 'string' },
      ref: { type: 'string' },
      notes: { type: 'string' },
      list: { type: 'string' },
    },
  });
  try {
    const command = COMMANDS.get(positionals[0]);
    const needs = ['release', 'revision', ...(command?.needs ?? [])];
    check(
      command &&
        positionals.length === 1 &&
        needs.every((name) => values[name]) &&
        Object.keys(values).length === needs.length,
      'Use `create` or `check` with the options at the top of this file.',
    );
    console.log(await command.run(values));
  } catch (error) {
    if (!(error instanceof ReleaseError)) throw error;
    console.error(error.message);
    process.exitCode = 1;
  }
}
