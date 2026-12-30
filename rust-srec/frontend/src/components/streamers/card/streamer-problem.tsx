import type { ReactNode } from 'react';
import { Link } from '@tanstack/react-router';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Trans } from '@lingui/react/macro';
import { KeyRound, Loader2, Pencil, RotateCw, Settings } from 'lucide-react';
import { toast } from 'sonner';

import { queryKeys } from '@/api/query-keys';
import type { Streamer, UnrecordableInfo } from '@/api/schemas/streamer';
import { Button } from '@/components/ui/button';
import { useHydrated } from '@/hooks/use-hydrated';
import { errorMessage } from '@/lib/api-error';
import { clearStreamerError } from '@/server/functions/streamers';
import { unrecordableDetail } from '../unrecordable-reason';
import type { MonitoringState } from './recovery-state';
import { RelativeTime } from './relative-time';
import { blockDetail } from './use-streamer-status';

/** The step most likely to help with a problem. */
type Fix =
  | { kind: 'check' | 'link' | 'settings' }
  | { kind: 'accounts'; platformId: string };

export interface StreamerProblem {
  /** Why nothing records, in a sentence or two. */
  reason: ReactNode;
  /** Absent when there is nothing to do but wait. */
  fix?: Fix;
}

function PausedReason({ until }: { until: Date | null }) {
  // The time left depends on the browser's clock, which the server's render
  // cannot know.
  const hydrated = useHydrated();
  return hydrated && until ? (
    <Trans>
      The last checks failed. The next one runs <RelativeTime date={until} />.
    </Trans>
  ) : (
    <Trans>The last checks failed, so checking pauses for a while.</Trans>
  );
}

function UnrecordableDetail({ info }: { info: UnrecordableInfo }) {
  const { i18n } = useLingui();
  return i18n._(unrecordableDetail(info));
}

function unrecordableFix(
  { reason, account }: UnrecordableInfo,
  platformId: string,
): Fix | undefined {
  switch (reason) {
    case 'password_protected':
      return { kind: 'settings' };
    case 'forbidden':
    case 'permission_restricted':
      // What the account is used for can be changed for this streamer alone.
      if (reason === 'permission_restricted' && account === 'unused') {
        return { kind: 'settings' };
      }
      return { kind: 'accounts', platformId };
    default:
      return undefined;
  }
}

/**
 * What keeps an enabled streamer without a running recording from recording,
 * or null when nothing does. The order fits that of `useStreamerStatus`, whose
 * badge stands above the explanation.
 */
export function streamerProblem(
  streamer: Streamer,
  { disabledUntil, isTemporarilyPaused, stopState }: MonitoringState,
): StreamerProblem | null {
  if (!streamer.enabled) return null;
  // The state also stands for a folder that is missing or read-only. It comes
  // before the pause that goes with it, which does not say what to fix.
  if (stopState === 'OUT_OF_SPACE') {
    return {
      reason: (
        <Trans>
          The output folder is full or unavailable. Fix that, then check again.
        </Trans>
      ),
      fix: { kind: 'check' },
    };
  }
  if (isTemporarilyPaused) {
    return {
      reason: <PausedReason until={disabledUntil} />,
      fix: { kind: 'check' },
    };
  }
  if (streamer.state === 'NOT_FOUND') {
    return {
      reason: (
        <Trans>
          The channel may have been deleted or banned, or the link is wrong.
        </Trans>
      ),
      fix: { kind: 'link' },
    };
  }
  if (stopState) {
    return {
      reason: (
        <Trans>
          Checks stopped after an error and do not resume by themselves.
        </Trans>
      ),
      fix: { kind: 'check' },
    };
  }
  if (streamer.credential_blocked) {
    const { reason, platform_id } = streamer.credential_blocked;
    return {
      reason: (
        <>
          {blockDetail(reason)}{' '}
          <Trans>
            Recording resumes on its own once an account works again.
          </Trans>
        </>
      ),
      fix: { kind: 'accounts', platformId: platform_id },
    };
  }
  if (streamer.state === 'NOT_LIVE' && streamer.unrecordable) {
    return {
      reason: <UnrecordableDetail info={streamer.unrecordable} />,
      fix: unrecordableFix(streamer.unrecordable, streamer.platform_config_id),
    };
  }
  return null;
}

function CheckNowButton({ streamerId }: { streamerId: string }) {
  const { i18n } = useLingui();
  const queryClient = useQueryClient();
  const check = useMutation({
    mutationFn: () => clearStreamerError({ data: streamerId }),
    onSuccess: () => {
      toast.success(i18n._(msg`Checking again`));
      return queryClient.invalidateQueries({
        queryKey: queryKeys.streamers.all,
      });
    },
    onError: (error) =>
      toast.error(errorMessage(error, i18n._(msg`Failed to check again`))),
  });
  return (
    <Button
      type="button"
      variant="outline"
      size="sm"
      disabled={check.isPending}
      onClick={() => check.mutate()}
    >
      {check.isPending ? (
        <Loader2 className="animate-spin" />
      ) : (
        <RotateCw aria-hidden="true" />
      )}
      <Trans>Check now</Trans>
    </Button>
  );
}

/** The button for a problem's fix. */
export function StreamerFixButton({
  streamerId,
  fix,
}: {
  streamerId: string;
  fix: Fix;
}) {
  switch (fix.kind) {
    case 'check':
      return <CheckNowButton streamerId={streamerId} />;
    case 'accounts':
      return (
        <Button variant="outline" size="sm" asChild>
          <Link
            to="/config/platforms/$platformId"
            params={{ platformId: fix.platformId }}
          >
            <KeyRound aria-hidden="true" />
            <Trans>Manage accounts</Trans>
          </Link>
        </Button>
      );
    case 'link':
    case 'settings':
      return (
        <Button variant="outline" size="sm" asChild>
          <Link
            to="/streamers/$id"
            params={{ id: streamerId }}
            search={{ tab: 'settings' }}
          >
            {fix.kind === 'link' ? (
              <>
                <Pencil aria-hidden="true" />
                <Trans>Edit link</Trans>
              </>
            ) : (
              <>
                <Settings aria-hidden="true" />
                <Trans>Open settings</Trans>
              </>
            )}
          </Link>
        </Button>
      );
    default:
      return fix satisfies never;
  }
}
