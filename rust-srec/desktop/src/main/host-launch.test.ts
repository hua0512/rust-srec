import { expect, it, vi } from 'vitest';

import { withoutAppImage } from './host-launch';

vi.mock('electron', () => ({ app: {} }));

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
