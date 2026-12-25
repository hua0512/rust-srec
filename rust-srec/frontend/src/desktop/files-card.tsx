import { useEffect, useState } from 'react';
import { Trans } from '@lingui/react/macro';
import { FolderOpen } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { UsageBar } from '@/components/config/desktop/usage-bar';
import { formatBytes } from '@/lib/format';
import { cn } from '@/lib/utils';

import { invokeDesktop } from './bridge';
import {
  getDiskUsage,
  openDesktopRecordingsFolder,
  type DiskUsage,
} from './desktop-settings';
import { displayPath } from './display-path';
import { ArtCard } from './full-window';

const RECORDINGS = 'bg-orange-500';
const OTHER = 'bg-zinc-500';
const APP_DATA = 'bg-sky-400';

/**
 * Where the recordings and the app's own files are, with what takes up the
 * disk when that is the problem. Shown while the backend does not run.
 */
export function FilesCard({ full }: { full: boolean }) {
  const [usage, setUsage] = useState<DiskUsage | null>(null);
  const [counting, setCounting] = useState(true);
  useEffect(() => {
    let ignored = false;
    getDiskUsage('app_data')
      .then((measured) => {
        if (!ignored) setUsage(measured);
      })
      .catch((error: unknown) =>
        console.warn('[desktop] could not measure the disk:', error),
      )
      .finally(() => {
        if (!ignored) setCounting(false);
      });
    return () => {
      ignored = true;
    };
  }, []);

  const recordings = usage?.recordings?.bytes ?? 0;
  const appData = usage?.appData?.bytes ?? 0;
  const other = usage
    ? Math.max(0, usage.totalBytes - usage.freeBytes - recordings - appData)
    : 0;
  const diskSize = formatBytes(usage?.totalBytes, { decimals: 0 });
  return (
    <ArtCard className="w-full max-w-[28rem] px-7 pt-6 pb-3">
      {full && usage ? (
        <>
          <p className="flex flex-wrap items-baseline gap-x-2.5">
            <span className="text-[3.2rem] leading-none font-bold tracking-tight tabular-nums">
              {formatBytes(usage.freeBytes, { decimals: 0 })}
            </span>
            <span className="text-lg text-muted-foreground">
              <Trans>free of {diskSize}</Trans>
            </span>
          </p>
          <UsageBar
            className="mt-5 mb-3 h-4"
            totalBytes={usage.totalBytes}
            parts={[
              { key: 'recordings', bytes: recordings, className: RECORDINGS },
              { key: 'other', bytes: other, className: OTHER },
              { key: 'app', bytes: appData, className: APP_DATA },
              {
                key: 'free',
                bytes: usage.freeBytes,
                className: 'bg-white/15',
              },
            ]}
          />
        </>
      ) : (
        <h2 className="mb-2 text-base font-semibold">
          <Trans>Your files</Trans>
        </h2>
      )}
      <ul className="divide-y divide-white/10 text-sm">
        <FileRow
          color={full ? RECORDINGS : undefined}
          name={<Trans>Recordings</Trans>}
          path={usage?.recordings?.path}
          bytes={usage?.recordings?.bytes}
          counting={counting}
          onOpen={openDesktopRecordingsFolder}
        />
        {full && usage && (
          <FileRow
            color={OTHER}
            name={<Trans>Everything else</Trans>}
            bytes={other}
            counting={false}
          />
        )}
        <FileRow
          color={full ? APP_DATA : undefined}
          name={<Trans>Database and logs</Trans>}
          path={usage?.appData?.path}
          bytes={usage?.appData?.bytes}
          counting={counting}
          onOpen={() =>
            invokeDesktop('open_desktop_recovery_location', {
              location: 'data',
            })
          }
        />
      </ul>
    </ArtCard>
  );
}

function FileRow({
  color,
  name,
  path,
  bytes,
  counting,
  onOpen,
}: {
  color?: string;
  name: React.ReactNode;
  path?: string;
  bytes?: number | null;
  counting: boolean;
  onOpen?: () => Promise<unknown>;
}) {
  const [failed, setFailed] = useState(false);
  return (
    <li className="flex min-h-13 items-center gap-2.5 py-2">
      {color && (
        <span
          className={cn('size-2.5 shrink-0 rounded-[3px]', color)}
          aria-hidden="true"
        />
      )}
      <div className="min-w-0 flex-1">
        <div>{name}</div>
        {failed ? (
          <div role="alert" className="text-xs text-red-400">
            <Trans>This folder cannot be opened.</Trans>
          </div>
        ) : (
          path && (
            <div
              title={path}
              className="truncate text-xs text-muted-foreground"
            >
              {displayPath(path)}
            </div>
          )
        )}
      </div>
      <span className="text-muted-foreground tabular-nums">
        {counting ? '…' : bytes != null && formatBytes(bytes, { decimals: 1 })}
      </span>
      {onOpen && (
        <Button
          variant="outline"
          size="sm"
          onClick={() => {
            setFailed(false);
            onOpen().catch(() => setFailed(true));
          }}
        >
          <FolderOpen aria-hidden="true" />
          <Trans>Open</Trans>
        </Button>
      )}
    </li>
  );
}
