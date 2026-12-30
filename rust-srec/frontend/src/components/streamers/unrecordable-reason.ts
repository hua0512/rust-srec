import type { MessageDescriptor } from '@lingui/core';
import { msg } from '@lingui/core/macro';

import type {
  CheckAccount,
  UnrecordableInfo,
  UnrecordableReason,
} from '@/api/schemas/streamer';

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
    detail: msg`Only some viewers can watch this room, such as members or people the streamer chose. To record it, use an account with access for live checks.`,
  },
  unknown: {
    label: msg`Unrecordable`,
    detail: msg`This broadcast cannot currently be recorded due to a platform restriction.`,
  },
};

/** What to do about a room only some viewers can watch. */
const RESTRICTED_DETAILS: Record<
  NonNullable<CheckAccount>,
  MessageDescriptor
> = {
  none: msg`Only some viewers can watch this room, and no account is selected. To record it, add an account that can watch it.`,
  unused: msg`Only some viewers can watch this room, and your account is not used for live checks. If the account can watch it, set “Use the account for” to Everything.`,
  unavailable: msg`Only some viewers can watch this room, and none of the selected accounts can be used right now.`,
  used: msg`The account used for the check cannot watch this room, or its login has expired.`,
};

/** The explanation of a current restriction, as specific as the check allows. */
export function unrecordableDetail({
  reason,
  account,
}: UnrecordableInfo): MessageDescriptor {
  return reason === 'permission_restricted' && account
    ? RESTRICTED_DETAILS[account]
    : UNRECORDABLE_REASONS[reason].detail;
}

/** Parse an optional restriction end timestamp, returning `null` if absent, malformed, or epoch 0. */
export function parseUnrecordableUntil(
  until: string | null | undefined,
): Date | null {
  if (!until) return null;
  const date = new Date(until);
  return !isNaN(date.getTime()) && date.getFullYear() > 1970 ? date : null;
}
