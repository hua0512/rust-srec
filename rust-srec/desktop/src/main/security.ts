import { session, shell, type WebContents, type WebFrameMain } from 'electron';

import { logProblem } from './log';
import { originOf, pageUrl } from './paths';

const ALLOWED_PERMISSIONS = new Set([
  'fullscreen',
  'clipboard-sanitized-write',
]);

/** Whether a message comes from the app's own page and not from a frame in it. */
export function isPage(frame: WebFrameMain | null): boolean {
  return (
    frame !== null &&
    frame.parent === null &&
    originOf(frame.url) === originOf(pageUrl())
  );
}

/** Opens `url` in the user's browser. Other schemes could start programs. */
export async function openExternal(url: string): Promise<void> {
  const protocol = URL.parse(url)?.protocol;
  if (protocol !== 'http:' && protocol !== 'https:') {
    throw new Error('Only web addresses can be opened.');
  }
  await shell.openExternal(url);
}

export function restrictPermissions(): void {
  session.defaultSession.setPermissionRequestHandler(
    (_contents, permission, decide) =>
      decide(ALLOWED_PERMISSIONS.has(permission)),
  );
  session.defaultSession.setPermissionCheckHandler((_contents, permission) =>
    ALLOWED_PERMISSIONS.has(permission),
  );
}

/**
 * Keeps `contents` on the app's page. Links to files of the backend are saved,
 * everything else opens in the user's browser.
 */
export function confineToPage(
  contents: WebContents,
  backendUrl: () => string | null | undefined,
): void {
  const openInBrowser = (url: string) => {
    openExternal(url).catch((error: unknown) =>
      logProblem('Did not open a link:', error),
    );
  };

  contents.setWindowOpenHandler(({ url }) => {
    openInBrowser(url);
    return { action: 'deny' };
  });
  contents.on('will-attach-webview', (event) => event.preventDefault());
  contents.on('will-navigate', (event) => {
    const origin = originOf(event.url);
    if (origin === originOf(pageUrl())) return;
    event.preventDefault();
    const backend = backendUrl();
    // As a download, an error reply cannot replace the page.
    if (backend && origin === originOf(backend)) {
      contents.downloadURL(event.url);
    } else {
      openInBrowser(event.url);
    }
  });
}
