import path from 'node:path';

import { app } from 'electron';

export const IDENTIFIER = 'com.hua0512.rust-srec';

/** The page's address; its storage and sessions belong to this origin. */
const PAGE_URL = 'app://rust-srec/index.desktop.html';

/** Set by `pnpm dev` and by tests. Ignored in the installed app. */
function devOverride(name: string): string | undefined {
  return app.isPackaged ? undefined : process.env[name];
}

export function pageUrl(): string {
  return devOverride('RUST_SREC_DESKTOP_PAGE') ?? PAGE_URL;
}

/** `URL.origin` is `null` for schemes the URL standard does not list. */
export function originOf(url: string): string | null {
  const parsed = URL.parse(url);
  return parsed ? `${parsed.protocol}//${parsed.host}` : null;
}

/**
 * Where in the app `url` is, as the fragment that opens it again, or an empty
 * string when it is not an address of the app's page.
 */
export function routeOf(url: string): string {
  const parsed = URL.parse(url);
  const page = URL.parse(pageUrl());
  if (!parsed || !page) return '';
  const { hash } = parsed;
  parsed.hash = '';
  return parsed.href === page.href && /^#\/(?!\/)/.test(hash) ? hash : '';
}

/** Folder of the built page. */
export function pageRoot(): string {
  return app.isPackaged
    ? path.join(app.getAppPath(), 'page')
    : path.join(app.getAppPath(), '../frontend/dist-desktop');
}

export function iconPath(name: string): string {
  return path.join(app.getAppPath(), 'icons', name);
}

export function hostProgram(): string {
  const file =
    process.platform === 'win32'
      ? 'rust-srec-desktop-host.exe'
      : 'rust-srec-desktop-host';
  return (
    devOverride('RUST_SREC_DESKTOP_HOST') ??
    (app.isPackaged
      ? path.join(process.resourcesPath, file)
      : path.join(app.getAppPath(), '../../target/debug', file))
  );
}

/** The programs of the FFmpeg that some packages bring along. */
export function ffmpegDir(): string {
  return path.join(process.resourcesPath, 'ffmpeg/bin');
}

/** The XDG rules have a relative path ignored. */
export function linuxDataHome(): string {
  const chosen = process.env['XDG_DATA_HOME'];
  return chosen && path.isAbsolute(chosen)
    ? chosen
    : path.join(app.getPath('home'), '.local/share');
}

/** Where the database and the recordings folder of a new install are. */
export function dataDir(): string {
  return path.join(
    process.platform === 'linux' ? linuxDataHome() : app.getPath('appData'),
    IDENTIFIER,
  );
}

export function logDir(): string {
  switch (process.platform) {
    case 'darwin':
      return path.join(app.getPath('home'), 'Library/Logs', IDENTIFIER);
    case 'win32':
      return path.join(
        process.env['LOCALAPPDATA'] ??
          path.join(app.getPath('home'), 'AppData/Local'),
        IDENTIFIER,
        'logs',
      );
    default:
      return path.join(dataDir(), 'logs');
  }
}

/**
 * Where Chromium keeps the page's storage and its caches. Not inside the data
 * folder, so a copy of that folder holds only what belongs to the recorder.
 */
export function shellDir(): string {
  return path.join(app.getPath('appData'), 'rust-srec-desktop');
}
