import fs from 'node:fs';
import path from 'node:path';

import { app, type DownloadItem, type Session } from 'electron';

import { logProblem } from './log';

/** What the page's `save-file.ts` reads. */
type FileSave =
  | { status: 'started'; url: string }
  | { status: 'saved'; url: string; path: string; size: number }
  | { status: 'failed'; url: string };

/** Files being written now, which may not exist yet. */
const taken = new Set<string>();

/** Whether a file of the page is still being written. */
export function savesRunning(): boolean {
  return taken.size > 0;
}

/** A path in `folder` for `name` that no other file has, `name (1).ext` and so on. */
export function freePath(folder: string, name: string): string {
  const { name: stem, ext } = path.parse(path.basename(name) || 'download');
  for (let copy = 0; ; copy++) {
    const file = copy === 0 ? `${stem}${ext}` : `${stem} (${copy})${ext}`;
    const candidate = path.join(folder, file);
    if (
      !taken.has(candidate) &&
      !fs.lstatSync(candidate, { throwIfNoEntry: false })
    ) {
      return candidate;
    }
  }
}

/** Saves the page's files to the Downloads folder without asking each time. */
export function saveDownloads(
  session: Session,
  report: (save: FileSave) => void,
): void {
  session.on('will-download', (event, item: DownloadItem) => {
    const url = item.getURL();
    let target: string;
    try {
      const folder = app.getPath('downloads');
      fs.mkdirSync(folder, { recursive: true });
      target = freePath(folder, item.getFilename());
    } catch (error) {
      logProblem('Cannot save a file to the Downloads folder:', error);
      event.preventDefault();
      report({ status: 'failed', url });
      return;
    }
    taken.add(target);
    item.setSavePath(target);
    report({ status: 'started', url });
    item.once('done', (_event, state) => {
      taken.delete(target);
      const file = fs.statSync(target, { throwIfNoEntry: false });
      report(
        state === 'completed' && file
          ? { status: 'saved', url, path: target, size: file.size }
          : { status: 'failed', url },
      );
    });
  });
}
