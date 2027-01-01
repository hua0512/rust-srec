import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

import { expect, it, onTestFinished, vi } from 'vitest';

import { hostLaunch, withFfmpeg, withoutAppImage } from './host-launch';

const { getPath } = vi.hoisted(() => ({
  getPath: vi.fn<(name: string) => string>(),
}));

vi.mock('electron', () => ({
  app: { isPackaged: false, getAppPath: () => '/app', getPath },
}));

it("keeps an AppImage's own libraries away from the user's programs", () => {
  const mount = '/tmp/.mount_Rust-Sabc';
  expect(
    withoutAppImage({
      APPDIR: mount,
      APPIMAGE: '/home/me/Rust-Srec.AppImage',
      ARGV0: './Rust-Srec.AppImage',
      OWD: '/home/me',
      HOME: '/home/me',
      PATH: `${mount}/usr/bin:/usr/local/bin:/usr/bin`,
      LD_LIBRARY_PATH: `${mount}/usr/lib:`,
      XDG_DATA_DIRS: `/usr/share:${mount}/usr/share`,
    }),
  ).toEqual({
    HOME: '/home/me',
    PATH: '/usr/local/bin:/usr/bin',
    XDG_DATA_DIRS: '/usr/share',
  });
  const env = { LD_LIBRARY_PATH: '/opt/cuda/lib', PATH: '/usr/bin' };
  expect(withoutAppImage(env)).toEqual(env);
});

it("uses the packaged FFmpeg for playback and where the user's own is missing", () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'rust-srec-test-'));
  onTestFinished(() => fs.rmSync(root, { recursive: true }));
  const folder = (name: string, tools: string[]): string => {
    const created = path.join(root, name);
    fs.mkdirSync(created);
    for (const tool of tools) {
      fs.writeFileSync(path.join(created, tool), '', { mode: 0o755 });
    }
    return created;
  };
  const packaged = folder('packaged', ['ffmpeg', 'ffprobe']);
  const installed = folder('installed', ['ffmpeg']);
  const ffmpeg = path.join(packaged, 'ffmpeg');
  const ffprobe = path.join(packaged, 'ffprobe');

  expect(withFfmpeg({ PATH: '/nowhere' }, packaged)).toEqual({
    PATH: '/nowhere',
    PLAYBACK_FFMPEG_PATH: ffmpeg,
    FFMPEG_PATH: ffmpeg,
    FFPROBE_PATH: ffprobe,
  });
  const searchPath = ['/nowhere', installed].join(path.delimiter);
  expect(withFfmpeg({ PATH: searchPath }, packaged)).toEqual({
    PATH: searchPath,
    PLAYBACK_FFMPEG_PATH: ffmpeg,
    FFPROBE_PATH: ffprobe,
  });
  const chosen = {
    PLAYBACK_FFMPEG_PATH: '/my/ffmpeg',
    FFMPEG_PATH: '/my/ffmpeg',
    FFPROBE_PATH: '/my/ffprobe',
  };
  expect(withFfmpeg(chosen, packaged)).toEqual(chosen);
  expect(withFfmpeg({}, folder('empty', []))).toEqual({});
});

it('starts the backend without a Videos folder', () => {
  vi.spyOn(console, 'error').mockImplementation(() => {});
  // Only Electron sets it.
  Object.assign(process, { resourcesPath: '/app' });
  const videosArgs = (): string[] =>
    hostLaunch(0).args.filter((arg) => arg.startsWith('--videos-dir'));

  getPath.mockImplementation((name) => `/home/me/${name}`);
  expect(videosArgs()).toEqual(['--videos-dir=/home/me/videos']);

  getPath.mockImplementation((name) => {
    if (name === 'videos') throw new Error("Failed to get 'videos' path");
    return `/home/me/${name}`;
  });
  expect(videosArgs()).toEqual([]);
});
