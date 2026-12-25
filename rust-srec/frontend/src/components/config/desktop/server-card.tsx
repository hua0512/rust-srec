import { useQuery } from '@tanstack/react-query';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Laptop, Server, type LucideIcon } from 'lucide-react';
import { useState } from 'react';
import { toast } from 'sonner';

import { Button } from '@/components/ui/button';
import aurora from '@/desktop/art/aurora.svg';
import type { DesktopSettingsSnapshot } from '@/desktop/desktop-settings';
import type { DesktopSettingsActions } from '@/hooks/use-desktop-settings';
import { errorMessage } from '@/lib/api-error';
import { cn } from '@/lib/utils';
import { getSystemHealth } from '@/server/functions/system';

import { DesktopCard } from './desktop-card';
import { ServerForm } from './server-form';

const CHECK_INTERVAL_MS = 10_000;

/** The server that records in place of this computer, or could. */
export function ServerCard({
  snapshot,
  chooseBackend,
  onCancel,
}: {
  snapshot: DesktopSettingsSnapshot;
  chooseBackend: DesktopSettingsActions['chooseBackend'];
  /** While this computer records, goes back without a change. */
  onCancel: () => void;
}) {
  const { i18n } = useLingui();
  const [leaving, setLeaving] = useState(false);
  const connected = snapshot.activeBackendMode === 'remote';

  const recordHere = async () => {
    setLeaving(true);
    try {
      await chooseBackend('local', snapshot.remoteUrl);
    } catch (error) {
      toast.error(
        errorMessage(
          error,
          i18n._(msg`Failed to save backend settings and restart`),
        ),
      );
    } finally {
      setLeaving(false);
    }
  };

  return (
    <DesktopCard className="flex flex-col overflow-hidden @3xl:flex-row">
      <div
        className="dark flex min-h-44 shrink-0 flex-col justify-between bg-cover bg-[30%_100%] p-5 text-white @3xl:min-h-72 @3xl:w-[21.5rem]"
        style={{ backgroundImage: `url(${aurora})` }}
      >
        {connected ? (
          <Connection url={snapshot.remoteUrl} />
        ) : (
          <>
            <Route />
            <p className="text-lg font-bold tracking-tight">
              <Trans>Your server</Trans>
            </p>
          </>
        )}
      </div>
      <div className="min-w-0 flex-1 p-6">
        <h2 className="text-lg font-semibold tracking-tight">
          <Trans>Record on a server</Trans>
        </h2>
        <p className="mt-1 mb-4.5 text-sm text-muted-foreground">
          <Trans>
            This app then shows and controls the server. Nothing records on this
            computer.
          </Trans>
        </p>
        <ServerForm
          // The shell may report the address in another form after a save.
          key={snapshot.remoteUrl}
          remoteUrl={snapshot.remoteUrl}
          autoFocus={!connected}
          onSave={(url) => chooseBackend('remote', url)}
        >
          {connected ? (
            <Button
              type="button"
              variant="ghost"
              disabled={leaving}
              onClick={() => void recordHere()}
            >
              <Trans>Record on this computer</Trans>
            </Button>
          ) : (
            <Button type="button" variant="ghost" onClick={onCancel}>
              <Trans>Cancel</Trans>
            </Button>
          )}
        </ServerForm>
      </div>
    </DesktopCard>
  );
}

function hostOf(url: string | null): string {
  if (url === null) return '';
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
}

function Connection({ url }: { url: string | null }) {
  const { data, isPending, isError } = useQuery({
    queryKey: ['desktop', 'server-connection'],
    queryFn: async () => {
      const start = performance.now();
      const { version } = await getSystemHealth();
      return { version, latency: Math.round(performance.now() - start) };
    },
    refetchInterval: CHECK_INTERVAL_MS,
    staleTime: 0,
    retry: false,
  });
  const host = hostOf(url);
  return (
    <>
      <Route>
        <span
          className={cn(
            'inline-flex h-6 items-center gap-1.5 rounded-full border border-white/20 bg-[rgb(5_15_22/80%)] px-2.5 text-xs font-medium tabular-nums',
            isError ? 'text-red-300' : 'text-emerald-300',
          )}
        >
          <span
            className="size-1.5 rounded-full bg-current"
            aria-hidden="true"
          />
          {isPending ? (
            '…'
          ) : isError ? (
            <Trans>No answer</Trans>
          ) : (
            `${data.latency} ms`
          )}
        </span>
      </Route>
      <div className="[text-shadow:0_1px_3px_rgb(0_0_0/60%)]">
        <p className="text-lg leading-snug font-bold tracking-tight [overflow-wrap:anywhere]">
          {isError ? (
            <Trans>{host} does not answer</Trans>
          ) : isPending ? (
            <Trans>Connecting to {host}</Trans>
          ) : (
            <Trans>Connected to {host}</Trans>
          )}
        </p>
        {data && (
          <p className="text-[0.82rem] opacity-85">rust-srec {data.version}</p>
        )}
      </div>
    </>
  );
}

/** This computer, the way, and the server. */
function Route({ children }: { children?: React.ReactNode }) {
  const line = (
    <span className="h-0 flex-1 border-t-2 border-dashed border-white/60" />
  );
  return (
    <div className="flex items-center gap-2.5">
      <End icon={Laptop} />
      {line}
      {children}
      {children && line}
      <End icon={Server} />
    </div>
  );
}

function End({ icon: Icon }: { icon: LucideIcon }) {
  return (
    <span className="grid size-9 shrink-0 place-items-center rounded-lg border border-white/20 bg-[rgb(5_15_22/80%)]">
      <Icon className="size-[1.1rem]" aria-hidden="true" />
    </span>
  );
}
