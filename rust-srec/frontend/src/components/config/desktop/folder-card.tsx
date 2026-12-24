import { useQuery } from '@tanstack/react-query';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { FolderOpen, HardDrive, Loader2 } from 'lucide-react';
import { toast } from 'sonner';

import { Button } from '@/components/ui/button';
import { Skeleton } from '@/components/ui/skeleton';
import { recordingsDiskQueryOptions } from '@/desktop/desktop-queries';
import { openDesktopRecordingsFolder } from '@/desktop/desktop-settings';
import { displayPath } from '@/desktop/display-path';
import type { DesktopSettingsActions } from '@/hooks/use-desktop-settings';
import { errorMessage } from '@/lib/api-error';
import { formatBytes } from '@/lib/format';
import { pickDesktopPath } from '@/utils/desktop-files';

import { DesktopCard, DesktopCardHeading } from './desktop-card';
import { UsageBar } from './usage-bar';

/** Where recordings go and how much more fits there. */
export function FolderCard({
  outputDir,
  change,
}: {
  outputDir: string | null;
  change: DesktopSettingsActions['folder'];
}) {
  const { i18n } = useLingui();
  const { data: disk, isPending } = useQuery(recordingsDiskQueryOptions);
  const recorded = disk?.recordings?.bytes ?? null;
  const folder = outputDir ? displayPath(outputDir) : '…';
  const diskSize = disk && formatBytes(disk.totalBytes, { decimals: 0 });
  const recordedSize = formatBytes(recorded, { decimals: 0 });

  const choose = async () => {
    try {
      const path = await pickDesktopPath({
        mode: 'directory',
        defaultPath: outputDir ?? undefined,
      });
      if (path !== null) change.mutate(path);
    } catch (error) {
      toast.error(errorMessage(error, i18n._(msg`That did not work.`)));
    }
  };
  const open = () =>
    openDesktopRecordingsFolder().catch((error: unknown) =>
      toast.error(errorMessage(error, i18n._(msg`Failed to open folder`))),
    );

  return (
    <DesktopCard className="flex flex-col bg-linear-150 from-primary/10 to-card to-60% p-4.5">
      <DesktopCardHeading
        icon={HardDrive}
        tone="primary"
        title={<Trans>Recordings folder</Trans>}
      >
        {disk && (
          <span className="shrink-0 text-[0.8rem] text-muted-foreground tabular-nums">
            <Trans>{diskSize} disk</Trans>
          </span>
        )}
      </DesktopCardHeading>
      {disk ? (
        <>
          <p className="mt-4 text-[2rem] leading-none font-bold tracking-tight tabular-nums">
            {formatBytes(disk.freeBytes, { decimals: 0 })}{' '}
            <span className="text-[1.05rem] font-medium tracking-normal text-muted-foreground">
              <Trans context="space on a disk">free</Trans>
            </span>
          </p>
          <UsageBar
            className="mt-4"
            totalBytes={disk.totalBytes}
            parts={[
              {
                key: 'recordings',
                bytes: recorded ?? 0,
                className: 'bg-primary',
              },
              {
                key: 'other',
                bytes: Math.max(
                  0,
                  disk.totalBytes - disk.freeBytes - (recorded ?? 0),
                ),
                className: 'bg-muted-foreground/45',
              },
              { key: 'free', bytes: disk.freeBytes, className: 'bg-muted' },
            ]}
          />
        </>
      ) : (
        isPending && (
          <>
            <Skeleton className="mt-4 h-8 w-36" />
            <Skeleton className="mt-4 h-2.5 w-full rounded-full" />
          </>
        )
      )}
      <p
        title={outputDir ?? undefined}
        className="mt-2.5 text-[0.82rem] [overflow-wrap:anywhere] text-muted-foreground"
      >
        {recorded === null ? (
          <Trans>Recordings go to {folder}</Trans>
        ) : (
          <Trans>
            {recordedSize} recorded in {folder}
          </Trans>
        )}
      </p>
      <div className="mt-auto flex flex-wrap gap-2 pt-4">
        <Button variant="outline" size="sm" onClick={() => void open()}>
          <FolderOpen aria-hidden="true" />
          <Trans>Open</Trans>
        </Button>
        <Button
          variant="outline"
          size="sm"
          disabled={change.isPending}
          onClick={() => void choose()}
        >
          {change.isPending && (
            <Loader2 className="motion-safe:animate-spin" aria-hidden="true" />
          )}
          <Trans>Change folder</Trans>
        </Button>
      </div>
    </DesktopCard>
  );
}
