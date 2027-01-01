import fs from 'node:fs';
import path from 'node:path';

import { app } from 'electron';

import type { HostLaunch } from './host-process';
import { logProblem } from './log';
import { dataDir, ffmpegDir, hostProgram, logDir } from './paths';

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

function isInstalled(program: string, searchPath = ''): boolean {
  return searchPath.split(path.delimiter).some((folder) => {
    if (!path.isAbsolute(folder)) return false;
    try {
      fs.accessSync(path.join(folder, program), fs.constants.X_OK);
      return true;
    } catch {
      return false;
    }
  });
}

/**
 * The environment with the FFmpeg in `folder`, if there is one. Playback always
 * uses it, because some distributions build theirs without HEVC. For
 * everything else the user's own comes first: presets may depend on it.
 */
export function withFfmpeg(
  env: NodeJS.ProcessEnv,
  folder: string,
): NodeJS.ProcessEnv {
  const ffmpeg = path.join(folder, 'ffmpeg');
  if (!fs.existsSync(ffmpeg)) return env;
  const added: NodeJS.ProcessEnv = { PLAYBACK_FFMPEG_PATH: ffmpeg };
  if (!isInstalled('ffmpeg', env['PATH'])) added['FFMPEG_PATH'] = ffmpeg;
  if (!isInstalled('ffprobe', env['PATH'])) {
    added['FFPROBE_PATH'] = path.join(folder, 'ffprobe');
  }
  return { ...added, ...env };
}

/**
 * The AppImage file this app runs from, if any. Programs that another AppImage
 * started have its variables too, so the folder has to be this app's.
 */
export function appImage(): string | undefined {
  const { APPDIR: mount, APPIMAGE: file } = process.env;
  return mount && app.getPath('exe').startsWith(`${mount}/`) ? file : undefined;
}

/** The program that starts this app again. */
export function appProgram(): string {
  return appImage() ?? app.getPath('exe');
}

/**
 * Electron throws on Windows if the folder does not exist, for example because
 * it is on a drive that is gone. The backend then uses a folder of its own.
 */
function videosDir(): string | null {
  try {
    return app.getPath('videos');
  } catch {
    // The error has paths of the user in its stack.
    logProblem('Cannot find the Videos folder.');
    return null;
  }
}

export function hostLaunch(port: number): HostLaunch {
  const args = [
    `--data-dir=${dataDir()}`,
    `--log-dir=${logDir()}`,
    `--port=${port}`,
  ];
  const videos = videosDir();
  if (videos) args.push(`--videos-dir=${videos}`);
  // Starting with the computer needs an installed app to start.
  if (app.isPackaged) args.push(`--app-path=${path.resolve(appProgram())}`);
  return {
    program: hostProgram(),
    args,
    env: withFfmpeg(withoutAppImage(process.env), ffmpegDir()),
  };
}
