// The FFmpeg inside the Linux packages: a ready-made build, pinned by its
// checksum. The builds of the last day of a month stay online for two years.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const BUILDS = 'https://github.com/BtbN/FFmpeg-Builds';
const TAG = 'autobuild-2026-11-30-12-45';
const VERSION = 'n9.1-7-gb19b76de55';
const COMMIT = 'b19b76de55';
const FILES = {
  x64: {
    name: `ffmpeg-${VERSION}-linux64-gpl-shared-9.1`,
    sha256: '85073619134aceab23f39b27e60fc7fed27a59e15b40ad12555b172bf4b595a5',
  },
  arm64: {
    name: `ffmpeg-${VERSION}-linuxarm64-gpl-shared-9.1`,
    sha256: 'f7eafbd3f87f37ebf07e4185c1e69132476eb9f9640d36873f999307ad0be32a',
  },
};

const NOTICE = `FFmpeg ${VERSION}, a separate program that Rust-Srec starts.

It is licensed under the GNU General Public License, version 3 or later. The
text is in LICENSE.txt.

Source:        https://github.com/FFmpeg/FFmpeg/tree/${COMMIT}
Build scripts: ${BUILDS}/tree/${TAG}
Binaries:      ${BUILDS}/releases/tag/${TAG}
`;

/** Puts `ffmpeg`, `ffprobe` and their libraries into `target`. */
export async function installFfmpeg(arch, target) {
  const { name, sha256 } = FILES[arch];
  const url = `${BUILDS}/releases/download/${TAG}/${name}.tar.xz`;
  console.log(`Downloading ${url}`);
  const reply = await fetch(url);
  if (!reply.ok) throw new Error(`HTTP ${reply.status} for ${url}`);
  const archive = Buffer.from(await reply.arrayBuffer());
  const actual = createHash('sha256').update(archive).digest('hex');
  if (actual !== sha256) {
    throw new Error(`${name} has the checksum ${actual}, not ${sha256}.`);
  }

  const work = fs.mkdtempSync(path.join(os.tmpdir(), 'rust-srec-ffmpeg-'));
  try {
    const file = path.join(work, 'ffmpeg.tar.xz');
    fs.writeFileSync(file, archive);
    execFileSync('tar', ['-xJf', file, '-C', work, '--strip-components=1']);
    for (const tool of ['bin/ffmpeg', 'bin/ffprobe']) copy(tool);
    for (const library of fs.readdirSync(path.join(work, 'lib'))) {
      // The programs ask for `libavcodec.so.63`. The other names are for
      // building with it.
      if (/^lib\w+\.so\.\d+$/.test(library)) copy(`lib/${library}`);
    }
    copy('LICENSE.txt');
    fs.writeFileSync(path.join(target, 'README.txt'), NOTICE);
  } finally {
    fs.rmSync(work, { recursive: true, force: true });
  }

  function copy(relative) {
    const to = path.join(target, relative);
    fs.mkdirSync(path.dirname(to), { recursive: true });
    fs.copyFileSync(fs.realpathSync(path.join(work, relative)), to);
  }
}
