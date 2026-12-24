import type { I18n, MessageDescriptor } from '@lingui/core';
import { msg } from '@lingui/core/macro';
import type { JobPreset, PipelinePreset, PipelineStep } from '@/api/schemas';
import {
  PROCESSOR_META,
  resolveProcessorType,
  type ProcessorType,
} from './constants';
import {
  getJobPresetName,
  getPipelinePresetName,
} from './presets/default-presets-i18n';
import {
  getQualityControlSpec,
  getVideoCodecSummaryLabel,
} from './presets/processors/video-encoding';

export type IntentGroupId =
  | 'convert'
  | 'create'
  | 'chat'
  | 'upload'
  | 'organise'
  | 'cleanup'
  | 'custom';

export interface IntentGroup {
  id: IntentGroupId;
  label: MessageDescriptor;
  processors: readonly ProcessorType[];
}

const INTENT_LABELS: readonly {
  id: IntentGroupId;
  label: MessageDescriptor;
}[] = [
  { id: 'convert', label: msg({ message: 'Convert', context: 'step intent' }) },
  { id: 'create', label: msg({ message: 'Create', context: 'step intent' }) },
  { id: 'chat', label: msg({ message: 'Chat', context: 'step intent' }) },
  { id: 'upload', label: msg({ message: 'Upload', context: 'step intent' }) },
  {
    id: 'organise',
    label: msg({ message: 'Organise', context: 'step intent' }),
  },
  {
    id: 'cleanup',
    label: msg({ message: 'Clean up', context: 'step intent' }),
  },
  { id: 'custom', label: msg({ message: 'Custom', context: 'step intent' }) },
];

/**
 * Exhaustive processor-to-intent mapping; key order also sets the display order
 * of actions inside each intent group.
 */
const PROCESSOR_TO_INTENT: Record<ProcessorType, IntentGroupId> = {
  remux: 'convert',
  merge: 'convert',
  thumbnail: 'create',
  audio_extract: 'create',
  metadata: 'create',
  danmaku_factory: 'chat',
  ass_burnin: 'chat',
  rclone: 'upload',
  rship: 'upload',
  baidupcs: 'upload',
  aliyunpan: 'upload',
  clouddrive2: 'upload',
  copy_move: 'organise',
  strm: 'organise',
  compression: 'organise',
  delete: 'cleanup',
  execute: 'custom',
};

const PROCESSORS_IN_ORDER = Object.keys(PROCESSOR_TO_INTENT) as ProcessorType[];

/**
 * User-intent grouping for the step library. Derived from `PROCESSOR_TO_INTENT`
 * so every built-in processor belongs to exactly one group.
 */
export const INTENT_GROUPS: readonly IntentGroup[] = INTENT_LABELS.map(
  (group) => ({
    ...group,
    processors: PROCESSORS_IN_ORDER.filter(
      (processor) => PROCESSOR_TO_INTENT[processor] === group.id,
    ),
  }),
);

const PROCESSOR_DEFAULT_CATEGORY: Record<ProcessorType, string> = {
  remux: 'remux',
  merge: 'remux',
  thumbnail: 'thumbnail',
  audio_extract: 'audio',
  compression: 'archive',
  copy_move: 'file_ops',
  strm: 'file_ops',
  delete: 'cleanup',
  metadata: 'metadata',
  rclone: 'upload',
  rship: 'upload',
  baidupcs: 'upload',
  aliyunpan: 'upload',
  clouddrive2: 'upload',
  execute: 'custom',
  danmaku_factory: 'danmu',
  ass_burnin: 'subtitle',
};

/** Intent group for a processor name or alias; unknown processors fall back to `custom`. */
export function getProcessorIntent(processor: string): IntentGroupId {
  const type = resolveProcessorType(processor);
  return type ? PROCESSOR_TO_INTENT[type] : 'custom';
}

/**
 * Human-readable localised display name for any DAG step (`inline`, `preset`, or `workflow`).
 * Uses loaded presets/workflows when provided and falls back to built-in i18n name lookups.
 */
export function getPipelineStepDisplayName(
  step: PipelineStep,
  i18n: I18n,
  presets?: readonly Pick<JobPreset, 'id' | 'name'>[],
  workflows?: readonly Pick<PipelinePreset, 'id' | 'name'>[],
): string {
  if (step.type === 'inline') {
    const resolved = resolveProcessorType(step.processor);
    return resolved ? i18n._(PROCESSOR_META[resolved].label) : step.processor;
  }
  if (step.type === 'preset') {
    const found = presets?.find(
      (preset) => preset.name === step.name || preset.id === step.name,
    );
    return getJobPresetName(found ?? { id: step.name, name: step.name }, i18n);
  }
  if (step.type === 'workflow') {
    const found = workflows?.find(
      (workflow) => workflow.name === step.name || workflow.id === step.name,
    );
    return getPipelinePresetName(
      found ?? { id: step.name, name: step.name },
      i18n,
    );
  }
  return '';
}

/** Valid backend preset category matching a processor name or alias. */
export function defaultCategoryForProcessor(
  processor: string,
): string | undefined {
  const type = resolveProcessorType(processor);
  return type ? PROCESSOR_DEFAULT_CATEGORY[type] : undefined;
}

export interface IoFlow {
  input: string;
  output: string;
}

function asString(value: unknown): string | undefined {
  if (typeof value !== 'string') return undefined;
  const trimmed = value.trim();
  return trimmed ? trimmed : undefined;
}

function asNumber(value: unknown): number | undefined {
  return typeof value === 'number' && Number.isFinite(value)
    ? value
    : undefined;
}

function asBool(value: unknown): boolean | undefined {
  return typeof value === 'boolean' ? value : undefined;
}

function formatExt(ext: string): string {
  return ext.replace(/^\./, '').toUpperCase();
}

/**
 * Compact input → output descriptor for a preset card or library item
 * (e.g. `video → MP4`, `chat → ASS`, `files → cloud`).
 */
export function getPresetIoFlow(
  i18n: I18n,
  processor: string,
  rawConfig?: Record<string, unknown> | null,
): IoFlow | null {
  const type = resolveProcessorType(processor);
  if (!type) return null;
  const config = rawConfig ?? {};

  const video = i18n._(msg({ message: 'video', context: 'io chip' }));
  const videos = i18n._(msg({ message: 'videos', context: 'io chip' }));
  const chat = i18n._(msg({ message: 'chat', context: 'io chip' }));
  const files = i18n._(msg({ message: 'files', context: 'io chip' }));

  switch (type) {
    case 'remux': {
      const fmt = asString(config.format);
      return {
        input: video,
        output: fmt ? formatExt(fmt) : video,
      };
    }
    case 'merge': {
      const fmt = asString(config.format);
      return {
        input: videos,
        output: fmt ? formatExt(fmt) : video,
      };
    }
    case 'thumbnail':
      return { input: video, output: 'JPG' };
    case 'audio_extract': {
      const fmt = asString(config.format);
      return {
        input: video,
        output: fmt
          ? formatExt(fmt)
          : i18n._(msg({ message: 'audio', context: 'io chip' })),
      };
    }
    case 'danmaku_factory':
      return { input: chat, output: 'ASS' };
    case 'ass_burnin': {
      const ext = asString(config.output_extension);
      return {
        input: i18n._(msg({ message: 'video + chat', context: 'io chip' })),
        output: ext ? formatExt(ext) : 'MP4',
      };
    }
    case 'compression': {
      const fmt = asString(config.format)?.toLowerCase();
      return {
        input: files,
        output: fmt === 'targz' ? 'TAR.GZ' : 'ZIP',
      };
    }
    case 'rclone':
    case 'rship':
    case 'baidupcs':
    case 'aliyunpan':
    case 'clouddrive2':
      return {
        input: files,
        output: i18n._(msg({ message: 'cloud', context: 'io chip' })),
      };
    case 'copy_move':
      return {
        input: files,
        output: i18n._(msg({ message: 'folder', context: 'io chip' })),
      };
    case 'strm':
      return {
        input: i18n._(msg({ message: 'media', context: 'io chip' })),
        output: i18n._(msg({ message: 'links', context: 'io chip' })),
      };
    case 'metadata':
      return {
        input: i18n._(msg({ message: 'media', context: 'io chip' })),
        output: i18n._(msg({ message: 'tagged', context: 'io chip' })),
      };
    case 'delete':
      return {
        input: files,
        output: i18n._(msg({ message: 'deleted', context: 'io chip' })),
      };
    case 'execute':
      return {
        input: i18n._(msg({ message: 'any', context: 'io chip' })),
        output: i18n._(msg({ message: 'custom', context: 'io chip' })),
      };
  }
}

function truncateText(text: string, maxLen: number): string {
  return text.length > maxLen ? `${text.slice(0, maxLen - 1)}…` : text;
}

/**
 * Plain-language one-line summary of a preset's configuration so cards and
 * library rows explain what the preset does without dumping raw JSON keys.
 */
export function summarizePresetConfig(
  i18n: I18n,
  processor: string,
  rawConfig?: Record<string, unknown> | null,
): string | null {
  const type = resolveProcessorType(processor);
  if (!type) return null;
  const config = rawConfig ?? {};
  const parts: string[] = [];

  switch (type) {
    case 'remux': {
      const fmt = asString(config.format);
      if (fmt) parts.push(formatExt(fmt));

      const codec = asString(config.video_codec)?.toLowerCase() ?? 'copy';
      if (codec === 'copy') {
        parts.push(i18n._(msg`no re-encode`));
      } else {
        const label = getVideoCodecSummaryLabel(codec);
        const crf = asNumber(config.crf);
        if (crf !== undefined) {
          const { shortTag } = getQualityControlSpec(codec);
          parts.push(`${label} (${shortTag} ${crf})`);
        } else {
          parts.push(label);
        }
      }

      parts.push(
        asBool(config.remove_input_on_success)
          ? i18n._(msg`deletes original`)
          : i18n._(msg`keeps original`),
      );
      return parts.join(' · ');
    }

    case 'merge': {
      const fmt = asString(config.format);
      parts.push(fmt ? formatExt(fmt) : i18n._(msg`same format`));
      parts.push(i18n._(msg`no re-encode`));
      parts.push(
        asBool(config.remove_input_on_success)
          ? i18n._(msg`deletes parts`)
          : i18n._(msg`keeps parts`),
      );
      return parts.join(' · ');
    }

    case 'thumbnail': {
      const ts = asNumber(config.timestamp_secs) ?? 10;
      parts.push(i18n._(msg`at ${ts}s`));
      if (asBool(config.preserve_resolution)) {
        parts.push(i18n._(msg`native resolution`));
      } else {
        const width = asNumber(config.width) ?? 320;
        parts.push(i18n._(msg`${width}px wide`));
      }
      return parts.join(' · ');
    }

    case 'audio_extract': {
      const fmt = asString(config.format);
      parts.push(fmt ? formatExt(fmt) : i18n._(msg`stream copy`));
      const bitrate = asString(config.bitrate);
      if (bitrate) parts.push(bitrate);
      return parts.join(' · ');
    }

    case 'compression': {
      const fmt = asString(config.format)?.toLowerCase();
      parts.push(fmt === 'targz' ? 'TAR.GZ' : 'ZIP');
      const level = asNumber(config.compression_level) ?? 6;
      parts.push(
        level === 0 ? i18n._(msg`no compression`) : i18n._(msg`level ${level}`),
      );
      return parts.join(' · ');
    }

    case 'rclone':
    case 'rship': {
      const op = asString(config.operation)?.toLowerCase() ?? 'copy';
      if (op === 'move') parts.push(i18n._(msg`move (deletes local)`));
      else if (op === 'sync') parts.push(i18n._(msg`sync`));
      else parts.push(i18n._(msg`copy (keeps local)`));

      const dest = asString(config.destination_root);
      parts.push(
        dest ? truncateText(dest, 36) : i18n._(msg`no destination set`),
      );
      return parts.join(' · ');
    }

    case 'baidupcs':
    case 'aliyunpan':
    case 'clouddrive2': {
      const dest = asString(config.destination_root);
      // CloudDrive2 has no default folder: a step without one fails.
      parts.push(
        dest
          ? truncateText(dest, 36)
          : type === 'clouddrive2'
            ? i18n._(msg`no destination set`)
            : i18n._(msg`default folder`),
      );
      parts.push(
        asBool(config.remove_source_after_upload)
          ? i18n._(msg`deletes local`)
          : i18n._(msg`keeps local`),
      );
      return parts.join(' · ');
    }

    case 'copy_move': {
      const op = asString(config.operation)?.toLowerCase() ?? 'copy';
      parts.push(
        op === 'move'
          ? i18n._(msg`move (removes original)`)
          : i18n._(msg`copy (keeps original)`),
      );
      const dest = asString(config.destination);
      if (dest) parts.push(truncateText(dest, 36));
      return parts.join(' · ');
    }

    case 'strm': {
      const dest = asString(config.destination);
      return dest ? truncateText(dest, 36) : null;
    }

    case 'danmaku_factory': {
      const resMode = asString(config.resolution_mode);
      const width = asNumber(config.width);
      const height = asNumber(config.height);
      if (resMode === 'match_video') {
        parts.push(i18n._(msg`video resolution`));
      } else if (
        resMode === 'fixed' ||
        (resMode === undefined && (width !== undefined || height !== undefined))
      ) {
        parts.push(
          `${Math.round(width ?? 1920)}×${Math.round(height ?? 1080)}`,
        );
      } else if (resMode === 'match_aspect') {
        parts.push(i18n._(msg`auto aspect`));
      }

      const fontName = asString(config.font_name);
      const fontSize = asNumber(config.font_size);
      if (fontName && fontSize !== undefined) {
        parts.push(`${truncateText(fontName, 20)} ${fontSize}px`);
      } else if (fontName) {
        parts.push(truncateText(fontName, 20));
      } else if (fontSize !== undefined) {
        parts.push(`${fontSize}px`);
      }

      const displayArea = asNumber(config.display_area);
      if (displayArea !== undefined && displayArea < 1) {
        const pct = Math.round(displayArea * 100);
        parts.push(i18n._(msg`${pct}% screen`));
      }

      const density = asNumber(config.density);
      if (density === -1) {
        parts.push(i18n._(msg`no overlap`));
      } else if (density !== undefined && density > 0) {
        parts.push(i18n._(msg`max ${density}`));
      }

      parts.push(
        asBool(config.delete_source_xml_on_success)
          ? i18n._(msg`deletes source XML`)
          : i18n._(msg`keeps source XML`),
      );
      if (asBool(config.passthrough_inputs) === false) {
        parts.push(i18n._(msg`outputs subtitles only`));
      }
      return parts.join(' · ');
    }

    case 'ass_burnin': {
      const codec = asString(config.video_codec)?.toLowerCase() ?? 'libx264';
      const label = getVideoCodecSummaryLabel(codec);
      const crf = asNumber(config.crf) ?? 23;
      const { shortTag } = getQualityControlSpec(codec);
      parts.push(`${label} (${shortTag} ${crf})`);
      parts.push(
        asBool(config.delete_source_videos_on_success)
          ? i18n._(msg`deletes source video`)
          : i18n._(msg`keeps original`),
      );
      return parts.join(' · ');
    }

    case 'metadata': {
      const tags = (
        ['title', 'artist', 'album', 'date', 'comment'] as const
      ).filter((key) => asString(config[key]));
      if (tags.length > 0) parts.push(tags.join(', '));
      parts.push(
        asBool(config.remove_input_on_success)
          ? i18n._(msg`deletes original`)
          : i18n._(msg`keeps original`),
      );
      return parts.join(' · ');
    }

    case 'delete':
      return i18n._(msg`deletes the previous step's output`);

    case 'execute': {
      const program = asString(config.program);
      const command = asString(config.command);
      if (program) parts.push(truncateText(program, 36));
      else if (command) parts.push(truncateText(command, 36));
      const scanDir = asString(config.scan_output_dir);
      if (scanDir) parts.push(i18n._(msg`scans ${truncateText(scanDir, 24)}`));
      return parts.length > 0 ? parts.join(' · ') : null;
    }
  }
}
