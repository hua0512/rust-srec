import type { ElementType } from 'react';
import type { MessageDescriptor } from '@lingui/core';
import { msg } from '@lingui/core/macro';
import {
  Archive,
  Cloud,
  CloudUpload,
  Combine,
  Copy,
  FileVideo,
  Flame,
  Image as ImageIcon,
  Link,
  Scissors,
  Ship,
  Tag,
  Terminal,
  Trash,
  Type,
} from 'lucide-react';

/**
 * Display name (the action name users see) and icon of each processor the
 * backend runs, in the order the preset editor lists them. The processor
 * registry and the step icons read from here so every page names a processor
 * the same way. This module must not import the registry: the app shell names
 * jobs through it, and the registry would bring the config forms into every
 * page.
 */
export const PROCESSOR_META = {
  remux: { label: msg`Convert`, icon: FileVideo },
  merge: { label: msg`Merge`, icon: Combine },
  thumbnail: { label: msg`Thumbnail`, icon: ImageIcon },
  audio_extract: { label: msg`Extract audio`, icon: Scissors },
  compression: { label: msg`Archive`, icon: Archive },
  copy_move: { label: msg`Copy or move`, icon: Copy },
  strm: { label: msg`Create STRM`, icon: Link },
  delete: { label: msg`Delete`, icon: Trash },
  metadata: { label: msg`Embed metadata`, icon: Tag },
  rclone: { label: msg`Upload (rclone)`, icon: Cloud },
  rship: { label: msg`Upload (Rship)`, icon: Ship },
  baidupcs: { label: msg`Upload (Baidu Netdisk)`, icon: CloudUpload },
  aliyunpan: { label: msg`Upload (Aliyun Drive)`, icon: CloudUpload },
  clouddrive2: { label: msg`Upload (CloudDrive2)`, icon: CloudUpload },
  execute: { label: msg`Run command`, icon: Terminal },
  danmaku_factory: { label: msg`Chat to subtitles`, icon: Type },
  ass_burnin: { label: msg`Burn chat in`, icon: Flame },
} satisfies Record<string, { label: MessageDescriptor; icon: ElementType }>;

export type ProcessorType = keyof typeof PROCESSOR_META;

/**
 * Alternate names the backend also accepts for a processor (each processor's
 * `job_types()` under `rust-srec/crates/srec-processors/src/processors`). Steps created
 * through the API or an import may use them.
 */
const PROCESSOR_ALIASES: Record<string, ProcessorType> = {
  transcode: 'remux',
  convert: 'remux',
  concat: 'merge',
  join: 'merge',
  upload: 'rclone',
  extract_audio: 'audio_extract',
  compress: 'compression',
  archive: 'compression',
  cleanup: 'delete',
  embed_metadata: 'metadata',
  command: 'execute',
  danmu_to_ass: 'danmaku_factory',
  danmu: 'danmaku_factory',
  burn_ass: 'ass_burnin',
  burn_subtitles: 'ass_burnin',
};

/** The processor `name` refers to, by its own name or one of its aliases. */
export function resolveProcessorType(name: string): ProcessorType | undefined {
  if (Object.hasOwn(PROCESSOR_META, name)) return name as ProcessorType;
  return Object.hasOwn(PROCESSOR_ALIASES, name)
    ? PROCESSOR_ALIASES[name]
    : undefined;
}
