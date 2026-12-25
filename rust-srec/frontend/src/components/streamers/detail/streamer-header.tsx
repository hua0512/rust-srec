import { useState } from 'react';
import { Link } from '@tanstack/react-router';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Pause, Play, Power, Trash2 } from 'lucide-react';

import type { Streamer } from '@/api/schemas/streamer';
import { ConfirmDialog } from '@/components/shared/confirm-dialog';
import { BackLink } from '@/components/shared/detail-page';
import {
  PAGE_TAB,
  PageTabLabel,
  PageTabs,
} from '@/components/shared/page-tabs';
import { StreamerAvatar } from '@/components/shared/streamer-avatar';
import { ChannelLink } from '@/components/streamers/card/channel-link';
import { DanmuOutageBadge } from '@/components/streamers/card/danmu-outage-badge';
import { MonitoringMethodBadge } from '@/components/streamers/card/monitoring-method-badge';
import { PlatformBadge } from '@/components/streamers/card/platform-badge';
import { StatusBadge } from '@/components/streamers/card/stream-status-badge';
import type { StreamerLiveState } from '@/components/streamers/card/use-live-state';
import { Button } from '@/components/ui/button';
import { useGoBack } from '@/hooks/use-go-back';

/** The tabs of the streamer page; the overview is the one without a name. */
const TABS = [
  { tab: undefined, label: msg`Overview` },
  { tab: 'recordings', label: msg`Recordings` },
  { tab: 'settings', label: msg`Settings` },
] as const;

export type StreamerTabName = (typeof TABS)[number]['tab'];

interface StreamerHeaderProps {
  streamer: Streamer;
  live: StreamerLiveState;
  /** The open tab. */
  tab: StreamerTabName;
  onToggle: (enabled: boolean) => void;
  /** Called once the person has confirmed the delete. */
  onDelete: () => void;
}

/** Who the streamer is and what they are doing, with the page's tabs. */
export function StreamerHeader({
  streamer,
  live: { isRecording, status },
  tab: openTab,
  onToggle,
  onDelete,
}: StreamerHeaderProps) {
  const { i18n } = useLingui();
  const goBack = useGoBack('/streamers');
  const [confirmDelete, setConfirmDelete] = useState(false);

  return (
    <header className="space-y-4">
      <BackLink
        to="/streamers"
        label={<Trans>Back</Trans>}
        onBack={() => goBack()}
      />

      <div className="flex flex-wrap items-center gap-x-4 gap-y-3">
        <div className="flex min-w-0 flex-1 basis-72 items-center gap-4">
          <StreamerAvatar
            src={streamer.avatar_url}
            name={streamer.name}
            className="size-14 shrink-0 border border-border/60 shadow-sm"
            fallbackClassName="text-base"
          />
          <div className="min-w-0 space-y-1.5">
            <h1 className="text-xl leading-7 font-semibold tracking-tight wrap-anywhere sm:text-2xl sm:leading-8">
              {streamer.name}
            </h1>
            <div className="flex flex-wrap items-center gap-x-2 gap-y-1.5">
              <StatusBadge status={status} />
              <MonitoringMethodBadge streamer={streamer} />
              {isRecording && streamer.danmu_down_since && (
                <DanmuOutageBadge downSince={streamer.danmu_down_since} />
              )}
              <span className="flex items-center gap-1">
                <PlatformBadge streamer={streamer} className="h-6" />
                <ChannelLink url={streamer.url} />
              </span>
            </div>
          </div>
        </div>

        <div className="flex items-center gap-2">
          {(isRecording || streamer.state === 'LIVE') && (
            <Button asChild>
              <Link to="/player" search={{ url: streamer.url }}>
                <Play aria-hidden="true" />
                <Trans>Watch</Trans>
              </Link>
            </Button>
          )}
          <Button
            type="button"
            variant="outline"
            onClick={() => onToggle(!streamer.enabled)}
          >
            {streamer.enabled ? (
              <>
                <Pause aria-hidden="true" />
                <Trans>Disable</Trans>
              </>
            ) : (
              <>
                <Power aria-hidden="true" />
                <Trans>Enable</Trans>
              </>
            )}
          </Button>
          <Button
            type="button"
            variant="outline"
            size="icon"
            aria-label={i18n._(msg`Delete streamer`)}
            title={i18n._(msg`Delete streamer`)}
            onClick={() => setConfirmDelete(true)}
            className="hover:border-destructive/40 hover:bg-destructive/10 hover:text-destructive"
          >
            <Trash2 aria-hidden="true" />
          </Button>
        </div>
      </div>

      <PageTabs
        aria-label={streamer.name}
        className="border-b border-border/60"
      >
        {TABS.map(({ tab, label }) => (
          <Link
            key={label.id}
            to="/streamers/$id"
            params={{ id: streamer.id }}
            search={{ tab }}
            // The back link leaves the page, whichever tabs were open.
            replace
            // The overview has no search of its own, which would otherwise
            // match every tab's.
            activeOptions={{ exact: tab === undefined }}
            aria-current={tab === openTab ? 'page' : undefined}
            className={PAGE_TAB}
          >
            <PageTabLabel>{i18n._(label)}</PageTabLabel>
          </Link>
        ))}
      </PageTabs>

      <ConfirmDialog
        open={confirmDelete}
        onOpenChange={setConfirmDelete}
        title={<Trans>Delete streamer</Trans>}
        description={
          <Trans>Are you sure you want to delete this streamer?</Trans>
        }
        onConfirm={onDelete}
      />
    </header>
  );
}
