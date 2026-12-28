import type { I18n, MessageDescriptor } from '@lingui/core';
import { msg } from '@lingui/core/macro';
import type { ValidationIssue } from '@/api/schemas';
import { formatKinds, STAGE_TITLES } from '@/components/pipeline/stage-fit';

const TOOL_NAMES: Record<string, string> = {
  ffmpeg: 'FFmpeg',
  rclone: 'rclone',
  rship: 'Rship',
  baidupcs: 'BaiduPCS-Go',
  aliyunpan: 'aliyunpan',
  danmaku_factory: 'DanmakuFactory',
};

/** The settings a step cannot run without, as its form names them. */
const SETTING_NAMES: Record<string, MessageDescriptor> = {
  destination_root: msg`Destination`,
  destination: msg`Destination`,
  content: msg`Link Template`,
};

/** A tool's display name; an unknown one is shown as the backend sent it. */
export function toolName(tool: string): string {
  return TOOL_NAMES[tool] ?? tool;
}

/**
 * A validation issue as a localised sentence. Codes this build does not know, or known codes
 * missing the parameters their sentence needs, fall back to the backend's English `message`.
 */
export function issueText(i18n: I18n, issue: ValidationIssue): string {
  const params = issue.params ?? {};
  const kinds = params.kinds?.length ? formatKinds(i18n, params.kinds) : null;
  const upstream = params.upstream?.length ? params.upstream.join(', ') : null;

  switch (issue.code) {
    case 'stage_mismatch': {
      if (!params.suggested_stage) break;
      const stage = i18n._(STAGE_TITLES[params.suggested_stage]);
      return i18n._(
        msg`This stage cannot give it what it needs. It fits “${stage}” better.`,
      );
    }
    case 'input_kind_unavailable':
      if (!kinds) break;
      return upstream
        ? i18n._(
            msg`No ${kinds} file reaches it after ${upstream}, so it will have nothing to do.`,
          )
        : i18n._(
            msg`No ${kinds} file reaches it, so it will have nothing to do.`,
          );
    case 'upload_receives_derivative_only':
      return kinds
        ? i18n._(msg`It only receives ${kinds} files, not the video.`)
        : i18n._(msg`It does not receive the video.`);
    case 'receives_nothing':
      return upstream
        ? i18n._(
            msg`${upstream} passes no files on, so it receives nothing to work on.`,
          )
        : i18n._(
            msg`Earlier steps pass no files on, so it receives nothing to work on.`,
          );
    case 'skips_other_kind':
      if (!kinds) break;
      return i18n._(msg`Skips ${kinds} files at this stage.`);
    case 'tool_not_found': {
      if (!params.tool) break;
      const tool = toolName(params.tool);
      return i18n._(
        msg`${tool} was not found on the server, so this step will fail.`,
      );
    }
    case 'deletes_while_read':
      if (!upstream) break;
      return i18n._(
        msg`It removes files that ${upstream} may still need. Let it run after ${upstream}, or keep the files.`,
      );
    case 'needed_file_not_awaited':
      if (!kinds || !upstream) break;
      return i18n._(
        msg`It needs the ${kinds} files that ${upstream} makes, but does not wait for them. Let it run after ${upstream}.`,
      );
    case 'link_date_mismatch':
      return i18n._(
        msg`Its link can have a different date than the upload folder. Set the date placeholder anchor to stream start time on both steps.`,
      );
    case 'settings_invalid':
      return params.detail
        ? i18n._(
            msg`Its settings cannot be read, so it will fail: ${params.detail}`,
          )
        : i18n._(msg`Its settings cannot be read, so it will fail.`);
    case 'settings_ignored':
      return params.detail
        ? i18n._(
            msg`Its settings cannot be read, so it runs with the defaults: ${params.detail}`,
          )
        : i18n._(
            msg`Its settings cannot be read, so it runs with the defaults.`,
          );
    case 'setting_missing': {
      const setting = params.setting;
      if (!setting) break;
      const label = SETTING_NAMES[setting];
      const name = label ? i18n._(label) : setting;
      return i18n._(msg`It will fail until “${name}” is filled in.`);
    }
    case 'video_not_handed_on':
      return kinds
        ? i18n._(
            msg`Its video does not reach the next stage, which only gets ${kinds} files.`,
          )
        : i18n._(msg`Its video does not reach the next stage.`);
    case 'recording_not_handed_on':
      return kinds
        ? i18n._(
            msg`The next stage only gets the ${kinds} files made here, not the recording.`,
          )
        : i18n._(msg`The next stage does not get the recording.`);
    case 'handed_on_file_removed':
      if (!upstream) break;
      return i18n._(
        msg`Its files are sent to the next stage, but ${upstream} removes them first.`,
      );
    case 'removes_after_failed_copy':
      if (!upstream) break;
      return i18n._(
        msg`It removes the files even if ${upstream} failed to save them. Let it run after ${upstream} only, or make that step required.`,
      );
    case 'output_name_clash':
      if (!upstream) break;
      return i18n._(
        msg`It gives its files the same names as ${upstream}, so one replaces the other. Change the file name suffix or the format of one of them.`,
      );
  }
  return issue.message;
}
