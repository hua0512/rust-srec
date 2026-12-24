import type { I18n } from '@lingui/core';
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
        msg`It deletes its input files once it succeeds while ${upstream} still read them. Make those steps run first, or turn the option off.`,
      );
    case 'link_date_mismatch':
      return i18n._(
        msg`Its link can have a different date than the upload folder. Set the date placeholder anchor to stream start time on both steps.`,
      );
  }
  return issue.message;
}
