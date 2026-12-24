import type { ReactNode } from 'react';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import {
  Check,
  Download,
  ExternalLink,
  Loader2,
  RefreshCw,
  Sparkles,
  TriangleAlert,
} from 'lucide-react';
import { toast } from 'sonner';

import { Button } from '@/components/ui/button';
import {
  openDesktopExternalUrl,
  type DesktopSettingsSnapshot,
} from '@/desktop/desktop-settings';
import type { DesktopSettingsActions } from '@/hooks/use-desktop-settings';
import { errorMessage } from '@/lib/api-error';
import { formatRelativeTime } from '@/lib/datetime';

import { DesktopCard, DesktopCardHeading, DesktopRow } from './desktop-card';
import { IconTile, StatePill } from './icon-tile';

interface VersionProps {
  snapshot: DesktopSettingsSnapshot;
  check: DesktopSettingsActions['updateCheck'];
}

function CheckState({ snapshot, check }: VersionProps) {
  const { i18n } = useLingui();
  if (check.isError) {
    return (
      <span role="alert" className="text-destructive">
        {errorMessage(check.error, i18n._(msg`Failed to check for updates.`))}
      </span>
    );
  }
  if (!snapshot.updateCheck) return <Trans>Not checked yet</Trans>;
  const when = formatRelativeTime(snapshot.updateCheck.checkedAt, i18n.locale);
  return <Trans>Checked {when}</Trans>;
}

function CheckButton({ check }: Pick<VersionProps, 'check'>) {
  return (
    <Button
      variant="outline"
      size="sm"
      disabled={check.isPending}
      onClick={() => check.mutate()}
    >
      {check.isPending ? (
        <Loader2 className="motion-safe:animate-spin" aria-hidden="true" />
      ) : (
        <RefreshCw aria-hidden="true" />
      )}
      <Trans>Check now</Trans>
    </Button>
  );
}

function VersionPill({ snapshot }: Pick<VersionProps, 'snapshot'>) {
  if (!snapshot.updateCheck) return null;
  return snapshot.updateCheck.info.updateAvailable ? (
    <StatePill tone="primary" icon={Sparkles}>
      <Trans>Update</Trans>
    </StatePill>
  ) : (
    <StatePill tone="green" icon={Check}>
      <Trans>Latest</Trans>
    </StatePill>
  );
}

export function VersionCard(props: VersionProps) {
  return (
    <DesktopCard className="flex flex-col p-4.5">
      <DesktopCardHeading
        icon={Download}
        tone="green"
        title={<Trans>Version</Trans>}
      >
        <VersionPill {...props} />
      </DesktopCardHeading>
      <p className="mt-4 text-[2rem] leading-none font-bold tracking-tight tabular-nums">
        {props.snapshot.appVersion}
      </p>
      <p className="mt-2.5 text-[0.82rem] text-muted-foreground">
        <CheckState {...props} />
      </p>
      <div className="mt-auto pt-4">
        <CheckButton {...props} />
      </div>
    </DesktopCard>
  );
}

/** The same as a row, for the page of an app that uses a server. */
export function VersionRow(props: VersionProps) {
  const version = props.snapshot.appVersion;
  return (
    <DesktopRow
      icon={Download}
      tone="green"
      title={<Trans>Version {version}</Trans>}
      description={<CheckState {...props} />}
    >
      <VersionPill {...props} />
      <CheckButton {...props} />
    </DesktopRow>
  );
}

/** What a newer version brings, and where it is. */
export function UpdateCard({
  snapshot,
  skipVersion,
}: {
  snapshot: DesktopSettingsSnapshot;
  skipVersion: DesktopSettingsActions['skipVersion'];
}) {
  const { i18n } = useLingui();
  const info = snapshot.updateCheck?.info;
  if (!info?.updateAvailable) return null;
  const version = info.latestVersion;
  const uncovered = info.coveredByLicense === false;
  const skipped = snapshot.skippedUpdateVersion === version;
  const open = () =>
    openDesktopExternalUrl(info.releaseUrl).catch((error: unknown) =>
      toast.error(
        errorMessage(error, i18n._(msg`Failed to open the release page.`)),
      ),
    );
  let state: ReactNode = null;
  if (uncovered) {
    state = (
      <p className="mt-1 flex gap-2 text-sm text-amber-600 dark:text-amber-400">
        <TriangleAlert className="mt-0.5 size-4 shrink-0" aria-hidden="true" />
        <Trans>
          This release was published after your included update period. Renew
          before installing this update.
        </Trans>
      </p>
    );
  } else if (skipped) {
    state = (
      <p className="mt-1 text-sm text-muted-foreground">
        <Trans>You skipped it, so Rust-Srec does not remind you.</Trans>
      </p>
    );
  }
  return (
    <DesktopCard className="flex flex-col gap-4 bg-linear-120 from-primary/10 to-card to-70% p-5 @2xl:flex-row @2xl:items-start">
      <IconTile icon={Sparkles} tone="primary" className="max-@2xl:hidden" />
      <div className="min-w-0 flex-1">
        <h2 className="font-semibold">
          <Trans>Rust-Srec {version} is available</Trans>
        </h2>
        {state}
        {info.notesExcerpt && (
          <p className="mt-2 max-h-40 overflow-y-auto text-sm leading-relaxed [overflow-wrap:anywhere] whitespace-pre-line text-muted-foreground">
            {info.notesExcerpt}
          </p>
        )}
      </div>
      <div className="flex shrink-0 flex-wrap gap-2">
        <Button
          variant="ghost"
          size="sm"
          disabled={skipVersion.isPending}
          onClick={() => skipVersion.mutate(skipped ? null : version)}
        >
          {skipped ? (
            <Trans>Remind me again</Trans>
          ) : (
            <Trans>Skip this version</Trans>
          )}
        </Button>
        <Button
          variant={uncovered ? 'outline' : 'default'}
          size="sm"
          onClick={() => void open()}
        >
          <ExternalLink aria-hidden="true" />
          {uncovered ? <Trans>View release</Trans> : <Trans>Download</Trans>}
        </Button>
      </div>
    </DesktopCard>
  );
}
