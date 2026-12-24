import { Plural, Trans } from '@lingui/react/macro';
import { Laptop, Server } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { formatSpeed } from '@/lib/format';
import { sumActiveDownloadSpeed, useDownloadStore } from '@/store/downloads';

import { DesktopCard, DesktopCardHeading } from './desktop-card';
import { StatePill } from './icon-tile';

/** What records: this computer, unless a server is chosen. */
export function RecorderCard({ onUseServer }: { onUseServer?: () => void }) {
  return (
    <DesktopCard className="flex flex-col p-4.5">
      <DesktopCardHeading
        icon={Laptop}
        tone="blue"
        title={<Trans>Recorder</Trans>}
      >
        <StatePill tone="green">
          <Trans>Running</Trans>
        </StatePill>
      </DesktopCardHeading>
      <p className="mt-4 text-2xl leading-8 font-bold tracking-tight">
        <Trans>This computer</Trans>
      </p>
      <p className="mt-2.5 text-[0.82rem] text-muted-foreground tabular-nums">
        <CurrentRecordings />
      </p>
      {onUseServer && (
        <div className="mt-auto pt-4">
          <Button variant="outline" size="sm" onClick={onUseServer}>
            <Server aria-hidden="true" />
            <Trans>Use a server</Trans>
          </Button>
        </div>
      )}
    </DesktopCard>
  );
}

function CurrentRecordings() {
  const downloads = useDownloadStore((state) => state.viewsById);
  // One streamer can have more than one download for a moment.
  const count = new Set(
    Array.from(downloads.values(), (download) => download.streamerId),
  ).size;
  const speed = formatSpeed(sumActiveDownloadSpeed(downloads));
  if (count === 0) return <Trans>Waiting for your streamers</Trans>;
  return (
    <Plural
      value={count}
      one={`# recording at ${speed}`}
      other={`# recordings at ${speed}`}
    />
  );
}
