import type { MessageDescriptor } from '@lingui/core';
import { msg } from '@lingui/core/macro';

import type { UnrecordableReason } from '@/api/schemas/streamer';

export interface UnrecordableReasonCopy {
  /** Short badge / tooltip header label. */
  label: MessageDescriptor;
  /** Concise read-only explanation shown in status and check-history tooltips. */
  detail: MessageDescriptor;
}

export const UNRECORDABLE_REASONS: Record<
  UnrecordableReason,
  UnrecordableReasonCopy
> = {
  banned: {
    label: msg`Room locked`,
    detail: msg`The platform has locked or suspended this room.`,
  },
  hidden: {
    label: msg`Room hidden`,
    detail: msg`This room is currently hidden by the platform or broadcaster.`,
  },
  password_protected: {
    label: msg`Password required`,
    detail: msg`This broadcast requires a room password that has not been verified.`,
  },
  drm_protected: {
    label: msg`DRM protected`,
    detail: msg`This broadcast uses DRM protection and cannot be recorded.`,
  },
  forbidden: {
    label: msg`Account blocked`,
    detail: msg`The configured account is blocked from accessing this room.`,
  },
  permission_restricted: {
    label: msg`Access restricted`,
    detail: msg`The room is live, but no playable stream is accessible (such as a membership-only broadcast).`,
  },
  unknown: {
    label: msg`Unrecordable`,
    detail: msg`This broadcast cannot currently be recorded due to a platform restriction.`,
  },
};

/** Parse an optional restriction end timestamp, returning `null` if absent, malformed, or epoch 0. */
export function parseUnrecordableUntil(
  until: string | null | undefined,
): Date | null {
  if (!until) return null;
  const date = new Date(until);
  return !isNaN(date.getTime()) && date.getFullYear() > 1970 ? date : null;
}
