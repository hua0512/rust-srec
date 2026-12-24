import path from 'node:path';

import { app } from 'electron';

import type { HostLaunch } from './host-process';
import { dataDir, hostProgram, logDir } from './paths';

/** Set by the AppImage runtime for the app itself. */
const APPIMAGE_VARIABLES = ['APPDIR', 'APPIMAGE', 'ARGV0', 'OWD'];

/**
 * The environment without what an AppImage added for itself. Its libraries
 * and tools would otherwise be used by the user's own ffmpeg and streamlink.
 */
export function withoutAppImage(env: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  const mount = env['APPDIR'];
  if (!mount) return { ...env };
  const cleaned: NodeJS.ProcessEnv = {};
  for (const [name, value] of Object.entries(env)) {
    if (value === undefined || APPIMAGE_VARIABLES.includes(name)) continue;
    if (!value.includes(mount)) {
      cleaned[name] = value;
      continue;
    }
    const kept = value
      .split(':')
      .filter((entry) => entry !== '' && !entry.startsWith(mount));
    if (kept.length > 0) cleaned[name] = kept.join(':');
  }
  return cleaned;
}

/** The program that starts this app again, also when it runs as an AppImage. */
export function appProgram(): string {
  return process.env['APPIMAGE'] ?? app.getPath('exe');
}

export function hostLaunch(port: number): HostLaunch {
  const args = [
    `--data-dir=${dataDir()}`,
    `--log-dir=${logDir()}`,
    `--port=${port}`,
  ];
  // Starting with the computer needs an installed app to start.
  if (app.isPackaged) args.push(`--app-path=${path.resolve(appProgram())}`);
  return {
    program: hostProgram(),
    args,
    env: withoutAppImage(process.env),
  };
}
