import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { Clock, MessageSquareOff } from 'lucide-react';

import { StatusInfoTooltip } from '@/components/shared/status-info-tooltip';
import { formatRelativeTime } from '@/lib/datetime';
import { StatusPill } from './stream-status-badge';

/** Beside the status of a streamer whose recording has lost its chat connection. */
export function DanmuOutageBadge({ downSince }: { downSince: string }) {
  const { i18n } = useLingui();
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
              {formatRelativeTime(new Date(downSince), i18n.locale)}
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
