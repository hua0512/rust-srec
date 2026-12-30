import { Trans } from '@lingui/react/macro';
import { Link } from '@tanstack/react-router';
import { Clock, KeyRound, MessageSquareOff, UserX } from 'lucide-react';

import type { Streamer } from '@/api/schemas/streamer';
import { StatusInfoTooltip } from '@/components/shared/status-info-tooltip';
import { RelativeTime } from './relative-time';
import { StatusPill } from './stream-status-badge';

/**
 * What is wrong with the chat of a running recording, if anything. A lost
 * connection comes first: until it is back there is no chat at all.
 */
export function DanmuLinkBadge({ streamer }: { streamer: Streamer }) {
  if (streamer.danmu_down_since)
    return <DanmuOutageBadge downSince={streamer.danmu_down_since} />;
  return streamer.danmu_signed_out ? (
    <DanmuSignedOutBadge platformId={streamer.platform_config_id} />
  ) : null;
}

function DanmuSignedOutBadge({ platformId }: { platformId: string }) {
  return (
    <StatusPill
      className="gap-1 bg-amber-500/10 text-amber-600 border-amber-500/20 dark:text-amber-400 dark:border-amber-400/30"
      tooltip={
        <StatusInfoTooltip
          theme="amber"
          icon={<UserX className="h-3.5 w-3.5" />}
          title={<Trans>Chat is recorded signed out</Trans>}
          subtitle={<Trans>The video keeps recording</Trans>}
        >
          <div className="text-xs text-muted-foreground leading-relaxed">
            <Trans>
              No selected account could be used. Messages that need a login,
              such as gifts on some platforms, may be missing. Once you fix the
              account, chat uses it from the next recording or reconnection.
            </Trans>
          </div>
          <Link
            to="/config/platforms/$platformId"
            params={{ platformId }}
            className="inline-flex items-center gap-1.5 text-xs font-medium text-amber-700 hover:underline dark:text-amber-400"
          >
            <KeyRound className="h-3 w-3" />
            <Trans>Manage accounts</Trans>
          </Link>
        </StatusInfoTooltip>
      }
    >
      <UserX className="h-3 w-3" aria-hidden="true" />
      <Trans>Chat signed out</Trans>
    </StatusPill>
  );
}

/** Beside the status of a streamer whose recording has lost its chat connection. */
function DanmuOutageBadge({ downSince }: { downSince: string }) {
  return (
    <StatusPill
      className="gap-1 bg-amber-500/10 text-amber-600 border-amber-500/20 dark:text-amber-400 dark:border-amber-400/30"
      tooltip={
        <StatusInfoTooltip
          theme="amber"
          icon={<MessageSquareOff className="h-3.5 w-3.5" />}
          title={<Trans>Chat connection lost</Trans>}
          subtitle={<Trans>The video keeps recording</Trans>}
        >
          <div className="text-xs text-muted-foreground leading-relaxed">
            <Trans>
              rust-srec keeps trying to reconnect. Chat sent while it is
              disconnected is missing from the recording.
            </Trans>
          </div>
          <div className="flex items-center justify-between text-xs p-2 rounded-md bg-muted/30 border border-border/40">
            <div className="flex items-center gap-1.5 text-muted-foreground">
              <Clock className="h-3.5 w-3.5 text-[var(--tooltip-theme-color)]" />
              <span className="font-medium">
                <Trans>Disconnected</Trans>
              </span>
            </div>
            <span className="font-mono text-[10px] font-bold text-amber-700 dark:text-amber-400">
              <RelativeTime date={downSince} />
            </span>
          </div>
        </StatusInfoTooltip>
      }
    >
      <MessageSquareOff className="h-3 w-3" aria-hidden="true" />
      <Trans>Chat reconnecting</Trans>
    </StatusPill>
  );
}
