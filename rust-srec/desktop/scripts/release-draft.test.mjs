import { spawnSync } from 'node:child_process';
import { once } from 'node:events';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { Worker } from 'node:worker_threads';

import { beforeEach, expect, it, onTestFinished, vi } from 'vitest';

import { checkDraft, create, run } from './release-draft.mjs';

const RELEASE = 'rust-srec-v1.2.3';
const TAG = `refs/tags/${RELEASE}`;
const REVISION = 'a'.repeat(40);
const OTHER = 'b'.repeat(40);
const DEB = 'rust-srec-desktop-x86_64-unknown-linux-gnu.deb';

let folder;
let options;

beforeEach(() => {
  folder = fs.mkdtempSync(path.join(os.tmpdir(), 'rust-srec-draft-test-'));
  onTestFinished(() => fs.rmSync(folder, { recursive: true }));
  const dir = path.join(folder, 'publish');
  fs.mkdirSync(dir);
  fs.writeFileSync(path.join(dir, DEB), 'deb');
  options = {
    dir,
    release: RELEASE,
    revision: REVISION,
    ref: TAG,
    notes: 'notes.md',
    list: path.join(folder, 'expected.txt'),
  };
});

/**
 * Stands in for `git` and `gh`: `tags` is what the first one prints, and `pages`
 * the releases on GitHub. Keeps the commands that change something.
 */
function github({ tags = `${REVISION}\t${TAG}\n`, pages = [[]], fails } = {}) {
  const changes = [];
  const exec = (program, args) => {
    const command = [program, ...args].join(' ');
    if (fails && command.includes(fails)) throw new Error(`Failed: ${fails}`);
    if (command.startsWith('git ls-remote https://github.com/')) return tags;
    if (command.startsWith('gh api --method GET --paginate --jq ')) {
      if (typeof pages === 'string') return pages;
      return pages.map((page) => `${JSON.stringify(page)}\n`).join('');
    }
    changes.push(args);
    return '';
  };
  return { changes, exec };
}
const published = { tag_name: RELEASE, draft: false, html_url: 'url' };
const draft = { ...published, draft: true };
const another = { ...published, tag_name: 'rust-srec-v1.2.2' };

it('makes one new draft and lists its files', async () => {
  const { changes, exec } = github({ pages: [[another], [another]] });
  await create(options, exec);
  const command = [
    `release create ${RELEASE} --repo hua0512/rust-srec --draft --verify-tag`,
    `--title ${RELEASE} --notes-file notes.md ${path.join(options.dir, DEB)}`,
  ];
  expect(changes.map((args) => args.join(' '))).toEqual([command.join(' ')]);
  expect(fs.readFileSync(options.list, 'utf8')).toMatch(
    new RegExp(`^[0-9a-f]{64}  ${DEB}\\n$`),
  );
});

it('changes nothing where a release may be there', async () => {
  for (const [state, problem] of [
    [{ pages: [[another], [published]] }, 'a published release'],
    [{ pages: [[another], [draft]] }, 'a draft'],
    [{ fails: 'gh api' }, 'Failed: gh api'],
    [{ fails: 'git ls-remote' }, 'Failed: git'],
    [{ pages: '' }, 'did not answer with a list'],
    [{ pages: [] }, 'did not answer with a list'],
    [{ pages: [[another], { message: 'Not Found' }] }, 'did not answer'],
    [{ pages: [[another], [{}]] }, 'did not answer with a list'],
    [{ pages: [[null]] }, 'did not answer with a list'],
    [{ pages: [[{ tag_name: RELEASE }]] }, 'did not answer with a list'],
    [{ pages: '[[' }, 'JSON'],
  ]) {
    const { changes, exec } = github(state);
    await expect(create(options, exec), problem).rejects.toThrow(problem);
    expect(changes).toEqual([]);
    expect(fs.existsSync(options.list)).toBe(false);
  }
});

it('works only for the tag that started it, on the same commit', async () => {
  const attempt = async (changed, state) => {
    const { changes, exec } = github(state);
    try {
      await create({ ...options, ...changed }, exec);
    } finally {
      expect(changes).toHaveLength(0);
    }
  };
  for (const ref of ['refs/heads/main', `refs/heads/${RELEASE}`, `${TAG}0`]) {
    await expect(attempt({ ref })).rejects.toThrow('Run this workflow for');
  }
  await expect(attempt({ release: 'main' })).rejects.toThrow('Not the tag');
  await expect(attempt({ revision: 'HEAD' })).rejects.toThrow('Not a commit');
  await expect(attempt({}, { tags: '' })).rejects.toThrow('There is no tag');
  await expect(attempt({ revision: OTHER })).rejects.toThrow('and not');
  // Of an annotated tag, the commit counts and not the tag itself.
  const annotated = `${REVISION}\t${TAG}\n${OTHER}\t${TAG}^{}\n`;
  await expect(attempt({}, { tags: annotated })).rejects.toThrow('and not');
});

it('finds only a single draft on the right commit ready', async () => {
  const ready = (state, revision = REVISION) =>
    checkDraft({ release: RELEASE, revision }, github(state).exec);
  await expect(ready({ pages: [[another, draft]] })).resolves.toContain('one');
  for (const [state, problem] of [
    [{ pages: [[]] }, 'There are 0'],
    [{ pages: [[draft], [draft]] }, 'There are 2'],
    [{ pages: [[draft, published]] }, 'There are 2'],
    [{ pages: [[published]] }, 'already published'],
    [{ pages: [[draft]], fails: 'gh api' }, 'Failed'],
  ]) {
    await expect(ready(state), problem).rejects.toThrow(problem);
  }
  await expect(ready({ pages: [[draft]] }, OTHER)).rejects.toThrow('and not');
});

/** Serves `pages` as GitHub does, in a thread, since `run` blocks this one. */
async function serve(pages) {
  const code = `
    const { parentPort, workerData: pages } = require('node:worker_threads');
    const server = require('node:http').createServer((request, response) => {
      const { host } = request.headers;
      const page = Number(new URL(request.url, 'http://x').searchParams.get('page') ?? 1);
      const isRead = request.method === 'GET';
      const body = isRead ? pages[page - 1] : null;
      response.statusCode = body === null ? 503 : 200;
      response.setHeader('Content-Type', 'application/json');
      if (page < pages.length) {
        response.setHeader('Link', \`<http://\${host}/?page=\${page + 1}>; rel="next"\`);
      }
      response.end(JSON.stringify(body));
    });
    server.listen(0, '127.0.0.1', () => parentPort.postMessage(server.address().port));`;
  const worker = new Worker(code, { eval: true, workerData: pages });
  onTestFinished(() => worker.terminate());
  const [port] = await once(worker, 'message');
  return `http://127.0.0.1:${port}/`;
}

// The runners of GitHub have it, so there the test is never left out.
const hasGh = Boolean(process.env.CI) || !spawnSync('gh', ['--version']).error;
it.skipIf(!hasGh)('reads a long history of releases with gh', async () => {
  // Never the account of whoever runs the tests.
  vi.stubEnv('GH_CONFIG_DIR', folder);
  vi.stubEnv('GH_TOKEN', 'none');
  vi.stubEnv('GH_ENTERPRISE_TOKEN', 'none');
  onTestFinished(() => vi.unstubAllEnvs());
  const body = 'x'.repeat(400_000);
  const old = Array.from({ length: 4 }, () => ({ ...another, body }));
  expect(JSON.stringify(old).length).toBeGreaterThan(1024 * 1024);

  const { changes, exec } = github();
  const attempt = async (command, pages) => {
    const url = await serve(pages);
    return command(options, (program, args) =>
      args[0] === 'api'
        ? run(program, args.with(-1, url))
        : exec(program, args),
    );
  };
  const waiting = { ...draft, body };
  await expect(attempt(checkDraft, [old, [waiting]])).resolves.toContain('one');
  for (const [command, pages, problem] of [
    [checkDraft, [old, [waiting], [waiting]], 'There are 2'],
    [create, [old, [waiting]], 'There is a draft'],
    [create, [old, [{ ...published, body }]], 'There is a published release'],
    // The first page alone looks as if there were none.
    [create, [old, null], 'Command failed'],
    [create, [old, { message: 'Not Found' }], 'Command failed'],
  ]) {
    await expect(attempt(command, pages), problem).rejects.toThrow(problem);
  }
  expect(changes).toEqual([]);
  await attempt(create, [old, [another]]);
  expect(changes).toHaveLength(1);
});
