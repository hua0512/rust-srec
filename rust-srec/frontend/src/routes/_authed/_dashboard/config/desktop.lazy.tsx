import { useState } from 'react';
import { createLazyFileRoute } from '@tanstack/react-router';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Loader2, Monitor, RotateCw, TriangleAlert } from 'lucide-react';
import { toast } from 'sonner';

import {
  DesktopCard,
  DesktopList,
  DesktopRow,
} from '@/components/config/desktop/desktop-card';
import { FolderCard } from '@/components/config/desktop/folder-card';
import {
  BehaviorList,
  FilesList,
} from '@/components/config/desktop/preference-lists';
import { RecorderCard } from '@/components/config/desktop/recorder-card';
import { ServerCard } from '@/components/config/desktop/server-card';
import { UpdateCard, VersionCard } from '@/components/config/desktop/version';
import { WindowCard } from '@/components/config/desktop/window-card';
import { Button } from '@/components/ui/button';
import { Skeleton } from '@/components/ui/skeleton';
import { isDesktopRuntime } from '@/desktop/bridge';
import type { DesktopSettingsSnapshot } from '@/desktop/desktop-settings';
import {
  useDesktopSettings,
  type DesktopSettingsActions,
} from '@/hooks/use-desktop-settings';
import { errorMessage } from '@/lib/api-error';

export const Route = createLazyFileRoute('/_authed/_dashboard/config/desktop')({
  component: DesktopSettingsPage,
});

function DesktopSettingsPage() {
  return isDesktopRuntime() ? <DesktopSettings /> : <NotInTheApp />;
}

/** Someone opened the page's address in a browser. */
function NotInTheApp() {
  return (
    <DesktopList>
      <DesktopRow
        icon={Monitor}
        tone="primary"
        title={<Trans>Only in the desktop app</Trans>}
        description={
          <Trans>
            Open Rust-Srec on your computer to change how it starts, closes and
            records.
          </Trans>
        }
      />
    </DesktopList>
  );
}

function DesktopSettings() {
  const { i18n } = useLingui();
  const { query, ...actions } = useDesktopSettings();
  const { data: snapshot } = query;
  if (snapshot) return <Settings snapshot={snapshot} actions={actions} />;
  if (query.isPending) {
    return (
      <div className="grid gap-4 @3xl:grid-cols-3">
        {['folder', 'recorder', 'version'].map((card) => (
          <Skeleton key={card} className="h-56 rounded-2xl" />
        ))}
        <Skeleton className="h-44 rounded-2xl @3xl:col-span-3" />
      </div>
    );
  }
  return (
    <DesktopList>
      <DesktopRow
        icon={TriangleAlert}
        tone="red"
        title={<Trans>Failed to load desktop settings</Trans>}
        description={errorMessage(
          query.error,
          i18n._(msg`Unable to communicate with the desktop shell.`),
        )}
      >
        <Button
          variant="outline"
          size="sm"
          onClick={() => void query.refetch()}
        >
          <Trans>Retry</Trans>
        </Button>
      </DesktopRow>
    </DesktopList>
  );
}

function Settings({
  snapshot,
  actions,
}: {
  snapshot: DesktopSettingsSnapshot;
  actions: DesktopSettingsActions;
}) {
  const [choosingServer, setChoosingServer] = useState(false);
  const local = snapshot.activeBackendMode === 'local';
  return (
    <div className="space-y-4">
      {snapshot.backendMode !== snapshot.activeBackendMode && (
        <RestartCard mode={snapshot.backendMode} onRestart={actions.restart} />
      )}
      {local && (
        <div className="grid gap-4 @xl:grid-cols-2 @xl:*:first:col-span-2 @4xl:grid-cols-[1.35fr_1fr_1fr] @4xl:*:first:col-span-1">
          <FolderCard outputDir={snapshot.outputDir} change={actions.folder} />
          <RecorderCard
            onUseServer={
              choosingServer ? undefined : () => setChoosingServer(true)
            }
          />
          <VersionCard snapshot={snapshot} check={actions.updateCheck} />
        </div>
      )}
      {(!local || choosingServer) && (
        <ServerCard
          snapshot={snapshot}
          chooseBackend={actions.chooseBackend}
          onCancel={() => setChoosingServer(false)}
        />
      )}
      <UpdateCard snapshot={snapshot} skipVersion={actions.skipVersion} />
      <WindowCard snapshot={snapshot} actions={actions} />
      <div className="grid items-start gap-4 @3xl:grid-cols-2">
        <BehaviorList snapshot={snapshot} actions={actions} />
        <FilesList local={local} />
      </div>
    </div>
  );
}

/**
 * The other backend is saved but not in use, because the user kept a recording
 * running instead of restarting.
 */
function RestartCard({
  mode,
  onRestart,
}: {
  mode: DesktopSettingsSnapshot['backendMode'];
  onRestart: () => Promise<void>;
}) {
  const { i18n } = useLingui();
  const [restarting, setRestarting] = useState(false);
  const restart = async () => {
    setRestarting(true);
    try {
      await onRestart();
    } catch (error) {
      toast.error(
        errorMessage(error, i18n._(msg`Failed to restart Rust-Srec`)),
      );
    } finally {
      setRestarting(false);
    }
  };
  return (
    <DesktopCard className="border-primary/30 px-4.5 py-1.5">
      <DesktopRow
        icon={RotateCw}
        tone="primary"
        title={<Trans>Restart to finish the change</Trans>}
        description={
          mode === 'local' ? (
            <Trans>From then on, this computer records.</Trans>
          ) : (
            <Trans>From then on, your server records.</Trans>
          )
        }
      >
        <Button size="sm" disabled={restarting} onClick={() => void restart()}>
          {restarting && (
            <Loader2 className="motion-safe:animate-spin" aria-hidden="true" />
          )}
          <Trans>Restart now</Trans>
        </Button>
      </DesktopRow>
    </DesktopCard>
  );
}
