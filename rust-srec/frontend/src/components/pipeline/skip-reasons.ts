import type { I18n, MessageDescriptor } from '@lingui/core';
import { msg } from '@lingui/core/macro';
import { kindLabel } from './stage-fit';

/** Why a processor passed over an input, as a sentence for the job and workflow pages. */
const SKIP_REASONS: Record<string, MessageDescriptor> = {
  wrong_kind: msg`This action does not work on this kind of file.`,
  unsupported_format: msg`This action does not support this file format.`,
  already_image: msg`It is already an image.`,
  no_video_frames: msg`It has no video frames to take a picture from.`,
  no_audio_stream: msg`It has no audio to extract.`,
  no_matching_subtitle: msg`No subtitle file matches this video.`,
  subtitle_missing: msg`Its subtitle file is missing.`,
  subtitle_already_used: msg`Its subtitle was already burnt into another video.`,
  no_output_produced: msg`Nobody chatted during this part, so there was nothing to turn into subtitles.`,
  excluded_by_filter: msg`The step's file filter leaves it out.`,
  unchanged_on_remote: msg`It is already on the remote, unchanged.`,
  file_not_found: msg`The file was already gone.`,
  no_inputs: msg`Received no files from earlier steps.`,
  single_input: msg`Only one video part was recorded, so there was nothing to merge.`,
  kept_paired_output: msg`Kept, because it was made under Part + chat ready.`,
  kept_failed_segment: msg`Kept, because a workflow of this part failed.`,
  tracks_differ: msg`The video parts have different tracks or settings, so they were kept instead of being merged.`,
  same_name_video: msg`A video with the same name was used instead.`,
};

/** A skip reason as a localised sentence, falling back to the raw code for unknown reasons. */
export function skipReasonText(
  i18n: I18n,
  reason: string,
  detail?: string | null,
): string {
  if (reason === 'wrong_kind' && detail) {
    const kind = kindLabel(i18n, detail);
    return i18n._(msg`This action does not work on ${kind} files.`);
  }
  if (reason === 'unsupported_format' && detail) {
    const format = `.${detail}`;
    return i18n._(msg`This action does not support ${format} files.`);
  }
  if (Object.hasOwn(SKIP_REASONS, reason)) return i18n._(SKIP_REASONS[reason]);
  return detail ? `${reason}: ${detail}` : reason;
}
