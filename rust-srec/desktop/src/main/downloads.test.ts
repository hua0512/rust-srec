import { EventEmitter } from 'node:events';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

import { type Session } from 'electron';
import { expect, it, onTestFinished, vi } from 'vitest';

import { saveDownloads } from './downloads';

const folder = vi.hoisted(() => ({ path: '' }));
vi.mock('electron', () => ({ app: { getPath: () => folder.path } }));

class Download extends EventEmitter {
  readonly url: string;
  target = '';

  constructor(url: string) {
    super();
    this.url = url;
  }

  getURL() {
    return this.url;
  }

  getFilename() {
    return 'notes.txt';
  }

  setSavePath(target: string) {
    this.target = target;
  }
}

it('keeps a name for each running download and tells which one failed', () => {
  folder.path = fs.mkdtempSync(path.join(os.tmpdir(), 'rust-srec-test-'));
  onTestFinished(() => fs.rmSync(folder.path, { recursive: true }));
  const session = new EventEmitter();
  const report = vi.fn();
  saveDownloads(session as unknown as Session, report);

  // Neither has written anything yet when the second one begins.
  const first = new Download('blob:1');
  const second = new Download('blob:2');
  session.emit('will-download', {}, first);
  session.emit('will-download', {}, second);
  expect(path.basename(first.target)).toBe('notes.txt');
  expect(path.basename(second.target)).toBe('notes (1).txt');

  report.mockClear();
  fs.writeFileSync(second.target, 'half');
  second.emit('done', {}, 'interrupted');
  first.emit('done', {}, 'completed');
  expect(report.mock.calls).toEqual([
    [{ status: 'failed', url: 'blob:2' }],
    // Reported as complete, but there is no file.
    [{ status: 'failed', url: 'blob:1' }],
  ]);
});
