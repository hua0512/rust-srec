import { execFile } from 'node:child_process';
import fs from 'node:fs/promises';
import path from 'node:path';
import { promisify } from 'node:util';

import { app } from 'electron';

import { appImage, appProgram, withoutAppImage } from './host-launch';
import { logProblem } from './log';
import { linuxDataHome } from './paths';

/** Links such as `rust-srec://license?token=...`. */
const LINK_SCHEME = 'rust-srec';

/** Earlier versions wrote a file of this name, so it is replaced. */
const HANDLER_FILE = 'rust-srec-desktop-handler.desktop';

const run = promisify(execFile);

/** The links among the arguments the app was started with. */
export function linksIn(args: string[]): string[] {
  return args.filter((arg) => arg.startsWith(`${LINK_SCHEME}:`));
}

/**
 * A desktop file that opens links with `program`. The quotes of `Exec` need
 * one round of backslashes, and values in the file need another one.
 */
export function handlerEntry(program: string): string {
  const quoted = program
    .replace(/["`$\\]/g, '\\$&')
    .replaceAll('\\', '\\\\')
    .replaceAll('%', '%%');
  return [
    '[Desktop Entry]',
    'Type=Application',
    'Name=Rust-Srec',
    `Exec="${quoted}" %u`,
    'Terminal=false',
    'NoDisplay=true',
    `MimeType=x-scheme-handler/${LINK_SCHEME};`,
    '',
  ].join('\n');
}

async function registerOnLinux(): Promise<void> {
  const folder = path.join(linuxDataHome(), 'applications');
  const file = path.join(folder, HANDLER_FILE);
  const current = await fs.readFile(file, 'utf8').catch(() => null);
  // Packages bring an entry of their own, but one that an AppImage left behind
  // comes before it.
  if (current === null && !appImage()) return;
  const entry = handlerEntry(appProgram());
  if (current === entry) return;

  await fs.mkdir(folder, { recursive: true });
  await fs.writeFile(file, entry);
  const env = withoutAppImage(process.env);
  await run(
    'xdg-mime',
    ['default', HANDLER_FILE, `x-scheme-handler/${LINK_SCHEME}`],
    { env },
  );
  await run('update-desktop-database', [folder], { env });
}

/** Has the system open the app's links with this copy of it. */
export function registerLinks(): void {
  // The system would keep pointing to a development build.
  if (!app.isPackaged) return;
  if (process.platform === 'win32') {
    app.setAsDefaultProtocolClient(LINK_SCHEME);
  } else if (process.platform === 'linux') {
    registerOnLinux().catch((error: unknown) =>
      logProblem('Could not register for links:', error),
    );
  }
  // On macOS the app's `Info.plist` does it.
}
