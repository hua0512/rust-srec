import type { I18n } from '@lingui/core';
import { msg } from '@lingui/core/macro';
import type {
  DestinationSummary,
  FileBucket,
  PreviewStep,
  PreviewStepFailure,
  PreviewTracedFile,
} from '@/api/schemas';
import { resolveProcessorType } from '@/components/pipeline/constants';
import { getJobPresetName } from '@/components/pipeline/presets/default-presets-i18n';
import { getProcessorDefinition } from '@/components/pipeline/presets/processors/registry';
import { kindLabel } from '@/components/pipeline/stage-fit';

/** What a file is to the user, with its format when that is known in advance. */
export function fileLabel(
  i18n: I18n,
  file: Pick<FileBucket, 'kind' | 'format' | 'role'>,
): string {
  const format = file.format.toUpperCase();
  switch (file.kind) {
    case 'video':
      switch (file.role) {
        case 'converted':
          return format
            ? i18n._(msg`Video (${format})`)
            : i18n._(msg`Converted video`);
        case 'merged':
          return format
            ? i18n._(msg`Merged video (${format})`)
            : i18n._(msg`Merged video`);
        case 'burned':
          return format
            ? i18n._(msg`Video with chat (${format})`)
            : i18n._(msg`Video with chat`);
        default:
          return format
            ? i18n._(msg`Original video (${format})`)
            : i18n._(msg`Original video`);
      }
    case 'audio':
      return format ? i18n._(msg`Audio (${format})`) : i18n._(msg`Audio`);
    case 'image':
      return i18n._(msg`Thumbnail (${format})`);
    case 'chat':
      return i18n._(msg`Chat (.xml)`);
    case 'subtitle':
      return i18n._(msg`Subtitles (${format})`);
    case 'archive':
      return i18n._(msg`Archive (${format})`);
    default:
      return format
        ? i18n._(msg`Other file (${format})`)
        : i18n._(msg`Other file`);
  }
}

/** The name of a simulated file, with its kind when no extension tells it. */
export function fileName(i18n: I18n, file: PreviewTracedFile): string {
  return file.format
    ? file.name
    : `${file.name} (${kindLabel(i18n, file.kind)})`;
}

/** What a simulated step is called in the editors: its preset, or else its action. */
export function simulatedStepLabel(
  i18n: I18n,
  step: Pick<PreviewStep, 'preset_name' | 'processor'>,
): string {
  if (step.preset_name) {
    return getJobPresetName(
      { id: step.preset_name, name: step.preset_name },
      i18n,
    );
  }
  const definition = getProcessorDefinition(step.processor);
  return definition ? i18n._(definition.label) : step.processor;
}

/** Why a step fails by itself; nothing when that is only assumed or the reason is not known. */
export function failureText(
  i18n: I18n,
  { reason, file }: PreviewStepFailure,
): string | undefined {
  if (!file) return undefined;
  switch (reason) {
    case 'no_matching_subtitle':
      return i18n._(msg`It finds no subtitles for ${file}.`);
    case 'same_name':
      return i18n._(msg`Two of its files would be named ${file}.`);
    case 'replaces_input':
      return i18n._(
        msg`It would write over ${file}, the file it is working on.`,
      );
    case 'already_there':
      return i18n._(
        msg`${file} already exists, and this step may not replace files.`,
      );
    default:
      return undefined;
  }
}

export function bucketKey(bucket: FileBucket): string {
  return [bucket.kind, bucket.role, bucket.format, bucket.copied_to].join(':');
}

export function destinationKey(destination: DestinationSummary): string {
  return `${destination.kind}:${destination.processor}:${destination.destination ?? ''}`;
}

/** Where a step sends files, naming the service when the path alone does not tell. */
export function destinationLabel(
  i18n: I18n,
  { processor, destination }: DestinationSummary,
): string {
  switch (resolveProcessorType(processor)) {
    case 'baidupcs':
      return destination
        ? i18n._(msg`Baidu Netdisk: ${destination}`)
        : i18n._(msg`Baidu Netdisk`);
    case 'aliyunpan':
      return destination
        ? i18n._(msg`Aliyun Drive: ${destination}`)
        : i18n._(msg`Aliyun Drive`);
    case 'clouddrive2':
      return destination
        ? i18n._(msg`CloudDrive2: ${destination}`)
        : 'CloudDrive2';
    case 'rship':
      return destination ?? i18n._(msg`Cloud (Rship)`);
    case 'rclone':
      return destination ?? i18n._(msg`Cloud (Rclone)`);
    default:
      return destination ?? i18n._(msg`Destination folder`);
  }
}
