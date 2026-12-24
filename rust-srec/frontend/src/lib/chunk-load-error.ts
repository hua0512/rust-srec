import { isDesktopBuild } from '@/utils/desktop';
import { reloadPage } from '@/utils/reload-page';

/**
 * Pages are code-split, and an upgrade of the server replaces the files they
 * are split into. A tab opened before the upgrade still asks for the old
 * names, so a page it has not visited yet cannot load until the tab does.
 * The desktop app ships its files with itself and never sees this.
 */

/** What Chromium, Firefox and Safari say when an `import()` finds no module. */
const IMPORT_FAILURE =
  /dynamically imported module|Importing a module script failed/i;

/** Failures Vite reports, which include a chunk's missing stylesheet. */
const reportedByVite = new WeakSet<Error>();

if (typeof window !== 'undefined') {
  window.addEventListener('vite:preloadError', (event) => {
    reportedByVite.add(event.payload);
  });
}

/** True when `error` is a part of the web app that could not be downloaded. */
export function isChunkLoadError(error: unknown): boolean {
  if (isDesktopBuild() || !(error instanceof Error)) return false;
  return reportedByVite.has(error) || IMPORT_FAILURE.test(error.message);
}

const LAST_RELOAD_KEY = 'rust-srec:chunk-reload-at';

/**
 * A page that fails again this soon after its reload is not fixed by one. Long
 * enough for a slow load to fail in, short enough that the tab recovers from
 * the next upgrade by itself too.
 */
const RELOAD_INTERVAL_MS = 5 * 60_000;

/** A chunk also fails to load while the server restarts or is unreachable. */
async function serverAnswers(signal: AbortSignal): Promise<boolean> {
  try {
    const response = await fetch(window.location.href, {
      method: 'HEAD',
      cache: 'no-store',
      signal,
    });
    return response.status < 500;
  } catch {
    return false;
  }
}

/**
 * Reloads the page for a missing chunk, unless it was reloaded for one just
 * before or the server does not answer: the page would then give way to the
 * browser's own error. Call it only once the page being left is gone, and
 * abort `signal` when another one takes its place: a failed import is also
 * reported for a link that was merely hovered, while the form the user is
 * filling in is still on screen.
 */
export async function reloadForMissingChunk(
  signal: AbortSignal,
): Promise<void> {
  if (!(await serverAnswers(signal)) || signal.aborted) return;
  try {
    const last = Number(window.sessionStorage.getItem(LAST_RELOAD_KEY));
    if (Date.now() - last < RELOAD_INTERVAL_MS) return;
    window.sessionStorage.setItem(LAST_RELOAD_KEY, String(Date.now()));
  } catch {
    // Without storage nothing would stop a loop, so the user reloads by hand.
    return;
  }
  reloadPage();
}
