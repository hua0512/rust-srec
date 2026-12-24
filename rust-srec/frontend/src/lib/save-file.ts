import type { I18n } from '@lingui/core';
import { msg } from '@lingui/core/macro';
import { toast } from 'sonner';
import { z } from 'zod';

import { errorMessage } from '@/lib/api-error';
import { isDesktopBuild } from '@/utils/desktop';
import { isTauriRuntime } from '@/utils/tauri';

/** Sent by the desktop shell for every file its window saves. */
const FILE_SAVE_EVENT = 'rust-srec://file-save';

const FileSaveEventSchema = z.discriminatedUnion('status', [
  z.object({ status: z.literal('started'), url: z.string() }),
  z.object({
    status: z.literal('saved'),
    url: z.string(),
    path: z.string(),
    size: z.number(),
  }),
  z.object({ status: z.literal('failed'), url: z.string() }),
]);
type FileSaveEvent = z.infer<typeof FileSaveEventSchema>;

/** How long the desktop window may take to begin a save after the click. */
const SAVE_START_TIMEOUT_MS = 30_000;

/** How long a browser may take to read a blob after the click. */
const BLOB_URL_LIFETIME_MS = 10_000;

/** The desktop app could not write the whole file, or never began to. */
export class FileNotSavedError extends Error {
  constructor() {
    super('The file could not be saved');
    this.name = 'FileNotSavedError';
  }
}

function followDownloadLink(href: string, filename: string) {
  const anchor = document.createElement('a');
  anchor.href = href;
  anchor.download = filename;
  anchor.rel = 'noopener';
  document.body.appendChild(anchor);
  anchor.click();
  document.body.removeChild(anchor);
}

/** The desktop saves that have not ended, by the address the shell reports. */
const runningSaves = new Map<string, Promise<string>>();

async function save(
  href: string,
  filename: string,
  expectedSize?: number,
): Promise<string | null> {
  if (!isDesktopBuild() || !isTauriRuntime()) {
    followDownloadLink(href, filename);
    return null;
  }

  // The shell tells saves apart only by address, so a file is not fetched
  // again while it is still being written.
  const url = new URL(href, window.location.href).href;
  let saving = runningSaves.get(url);
  if (!saving) {
    saving = saveInApp(url, href, filename, expectedSize).finally(() =>
      runningSaves.delete(url),
    );
    runningSaves.set(url, saving);
  }
  return await saving;
}

async function saveInApp(
  url: string,
  href: string,
  filename: string,
  expectedSize?: number,
): Promise<string> {
  const { listen } = await import('@tauri-apps/api/event');
  let handleEvent: (event: FileSaveEvent) => void = () => {};
  const unlisten = await listen<unknown>(FILE_SAVE_EVENT, ({ payload }) => {
    const event = FileSaveEventSchema.safeParse(payload);
    if (event.success && event.data.url === url) handleEvent(event.data);
  });
  try {
    return await new Promise<string>((resolve, reject) => {
      const startTimer = setTimeout(
        () => reject(new FileNotSavedError()),
        SAVE_START_TIMEOUT_MS,
      );
      handleEvent = (event) => {
        clearTimeout(startTimer);
        if (event.status === 'started') return;
        if (
          event.status === 'saved' &&
          (expectedSize === undefined || event.size === expectedSize)
        ) {
          resolve(event.path);
        } else {
          reject(new FileNotSavedError());
        }
      };
      followDownloadLink(href, filename);
    });
  } finally {
    unlisten();
  }
}

/**
 * Save `blob` as a file.
 *
 * Resolves to the file's path once the desktop app has written it, and to
 * `null` in a browser, which takes the file over and never tells the page
 * whether it was kept. Rejects when the desktop app did not write the file.
 */
export async function saveBlob(
  blob: Blob,
  filename: string,
): Promise<string | null> {
  const url = URL.createObjectURL(blob);
  try {
    return await save(url, filename, blob.size);
  } finally {
    setTimeout(() => URL.revokeObjectURL(url), BLOB_URL_LIFETIME_MS);
  }
}

/**
 * Where the file is after a proxy redirected the check, for example to HTTPS.
 * The desktop window reports the address it ended up at, not the one followed.
 */
function redirectedLink(url: string, checkUrl: string, checkedAt: string) {
  if (url === checkUrl) return checkedAt;
  const link = new URL(url, window.location.href);
  const { protocol, host } = new URL(checkedAt);
  link.protocol = protocol;
  link.host = host;
  return link.href;
}

/**
 * Save the file a backend URL serves, without the page ever holding it.
 * Resolves like {@link saveBlob}.
 *
 * Following the link says nothing about the reply: an error (expired token,
 * file gone) would be saved in place of the file or, from another origin,
 * replace the page. A `HEAD` request finds that out first and rejects.
 *
 * `filename` applies only to a URL of the page's own origin; otherwise, and
 * when it is empty, the reply's `Content-Disposition` names the file.
 * `checkUrl` takes the `HEAD` request for a link that works only once.
 */
export async function saveUrl(
  url: string,
  filename = '',
  checkUrl = url,
): Promise<string | null> {
  const response = await fetch(checkUrl, { method: 'HEAD' });
  if (!response.ok) {
    throw new Error(`${response.status} ${response.statusText}`.trim());
  }
  // Absent for a file the server builds while it sends it.
  const size = response.headers.get('Content-Length');
  return await save(
    response.redirected ? redirectedLink(url, checkUrl, response.url) : url,
    filename,
    size === null ? undefined : Number(size),
  );
}

/** Tell the user how a save goes, from its start to its end. */
export async function toastSave(
  i18n: I18n,
  saving: Promise<string | null>,
): Promise<void> {
  const id = toast.loading(
    isDesktopBuild()
      ? i18n._(msg`Downloading...`)
      : i18n._(msg`Preparing download...`),
  );
  try {
    const path = await saving;
    toast.success(
      path ? i18n._(msg`Saved to ${path}`) : i18n._(msg`Download started`),
      { id },
    );
  } catch (error) {
    const fallback = i18n._(msg`The file could not be saved`);
    toast.error(
      error instanceof FileNotSavedError
        ? fallback
        : i18n._(msg`Download failed: ${errorMessage(error, fallback)}`),
      { id },
    );
  }
}
