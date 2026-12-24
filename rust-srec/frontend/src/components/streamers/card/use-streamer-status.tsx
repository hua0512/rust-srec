import type { ReactNode } from 'react';
import { Link } from '@tanstack/react-router';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import {
  Clock,
  Calendar,
  AlertCircle,
  AlertTriangle,
  Activity,
  XCircle,
  Loader2,
  UserX,
  Hourglass,
  KeyRound,
  ShieldAlert,
} from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { StreamerSchema } from '@/api/schemas';
import type { UnavailableReason } from '@/api/schemas/credential-profiles';
import type { CredentialBlock } from '@/api/schemas/streamer';
import { z } from 'zod';
import { useMemo } from 'react';
import { StatusInfoTooltip } from '@/components/shared/status-info-tooltip';
import type { QueuedEntry } from '@/store/downloads';
import { useHydrated } from '@/hooks/use-hydrated';
import type { MonitoringState, StopState } from './recovery-state';
import { RelativeTime } from './relative-time';
import { formatDate } from '@/lib/datetime';
import {
  UNRECORDABLE_REASONS,
  parseUnrecordableUntil,
} from '../unrecordable-reason';

/** Badge label for a streamer whose checks found no usable account. */
function blockLabel(reason: UnavailableReason): ReactNode {
  switch (reason) {
    case 'login_required':
      return <Trans>Account needs login</Trans>;
    case 'profiles_disabled':
      return <Trans>Accounts disabled</Trans>;
    case 'resting':
      return <Trans>Account cooling down</Trans>;
    case 'attempts_exhausted':
      return <Trans>Accounts failing</Trans>;
    case 'bound_profile_unavailable':
    case 'binding_policy_changed':
    case 'unknown':
      return <Trans>Account unavailable</Trans>;
    default:
      return reason satisfies never;
  }
}

export function blockDetail(reason: UnavailableReason): ReactNode {
  switch (reason) {
    case 'login_required':
      return <Trans>This streamer has no account with a valid login.</Trans>;
    case 'profiles_disabled':
      return <Trans>This streamer only uses disabled accounts.</Trans>;
    case 'resting':
      return (
        <Trans>
          Selected accounts are temporarily cooling down after the platform
          turned them away.
        </Trans>
      );
    case 'bound_profile_unavailable':
      return (
        <Trans>The account the recording uses can no longer be used.</Trans>
      );
    case 'binding_policy_changed':
      return (
        <Trans>
          The account selection changed while the recording was using an
          account.
        </Trans>
      );
    case 'attempts_exhausted':
      return (
        <Trans>No selected account worked within the attempt limit.</Trans>
      );
    case 'unknown':
      return <Trans>No selected account can be used right now.</Trans>;
    default:
      return reason satisfies never;
  }
}

function CredentialBlockTooltip({
  block,
  showSince,
}: {
  block: CredentialBlock;
  showSince: boolean;
}) {
  const since = new Date(block.since);
  return (
    <StatusInfoTooltip
      theme="amber"
      icon={<KeyRound className="h-3.5 w-3.5" />}
      title={blockLabel(block.reason)}
      subtitle={<Trans>Recording is paused</Trans>}
    >
      <div className="text-xs text-muted-foreground leading-relaxed">
        {blockDetail(block.reason)}{' '}
        <Trans>
          Checks continue, and recording resumes on its own once an account
          works again.
        </Trans>
      </div>
      {showSince && !isNaN(since.getTime()) && (
        <div className="flex items-center justify-between text-xs p-2 rounded-md bg-muted/30 border border-border/40">
          <div className="flex items-center gap-1.5 text-muted-foreground">
            <Clock className="h-3.5 w-3.5 text-[var(--tooltip-theme-color)]" />
            <span className="font-medium">
              <Trans>Paused since</Trans>
            </span>
          </div>
          <span className="font-mono text-[10px] font-bold text-amber-700 dark:text-amber-400">
            <RelativeTime date={since} />
          </span>
        </div>
      )}
      <Link
        to="/config/platforms/$platformId"
        params={{ platformId: block.platform_id }}
        className="inline-flex items-center gap-1.5 text-xs font-medium text-amber-700 hover:underline dark:text-amber-400"
      >
        <KeyRound className="h-3 w-3" />
        <Trans>Manage accounts</Trans>
      </Link>
    </StatusInfoTooltip>
  );
}

function stopReason(state: Exclude<StopState, 'DISABLED'>): ReactNode {
  switch (state) {
    case 'OUT_OF_SPACE':
      return <Trans>Out of Space</Trans>;
    case 'FATAL_ERROR':
      return <Trans>Fatal Error</Trans>;
    case 'ERROR':
      return <Trans>Error</Trans>;
    default:
      return state satisfies never;
  }
}

function LastActivityTooltip({
  title,
  date,
}: {
  title: ReactNode;
  date: Date;
}) {
  const { i18n } = useLingui();
  return (
    <StatusInfoTooltip
      theme="slate"
      icon={<Activity className="h-3.5 w-3.5" />}
      title={title}
    >
      <div className="flex justify-between items-center gap-4 whitespace-nowrap text-xs p-2 rounded-md bg-muted/40 border border-border/40">
        <span className="text-muted-foreground font-medium flex items-center gap-1.5">
          <Activity className="h-3 w-3 text-[var(--tooltip-theme-color)]" />
          <Trans>Last Activity</Trans>
        </span>
        <span className="font-mono font-medium text-foreground">
          {formatDate(i18n.locale, date, {
            dateStyle: 'medium',
            timeStyle: 'short',
          })}
        </span>
      </div>
    </StatusInfoTooltip>
  );
}

/** When a streamer was last live, or null for one that never was. */
function lastActivityTooltip(
  title: ReactNode,
  { last_live_time }: z.infer<typeof StreamerSchema>,
): ReactNode {
  const date = last_live_time ? new Date(last_live_time) : null;
  return date && !isNaN(date.getTime()) && date.getFullYear() > 1970 ? (
    <LastActivityTooltip title={title} date={date} />
  ) : null;
}

export function useStreamerStatus(
  streamer: z.infer<typeof StreamerSchema>,
  {
    disabledUntil,
    isTemporarilyPaused,
    stopState,
    isRecovering,
  }: MonitoringState,
  hasActiveDownload: boolean,
  queuedEntry?: QueuedEntry,
) {
  const { i18n } = useLingui();
  // Times relative to now wait for hydration, so they never differ from the
  // server's render.
  const hydrated = useHydrated();

  return useMemo(() => {
    // The user's own choice, not a problem, whatever happened before it.
    if (stopState === 'DISABLED') {
      return {
        label: <Trans>Disabled</Trans>,
        color:
          'bg-muted/50 text-muted-foreground border-border/50 hover:bg-muted/80',
        iconColor: 'bg-muted-foreground/40',
        pulsing: false,
        tooltip: lastActivityTooltip(<Trans>Disabled</Trans>, streamer),
      };
    }

    if (isRecovering) {
      return {
        label: <Trans>Recovering</Trans>,
        color:
          'bg-emerald-500/10 text-emerald-600 border-emerald-500/20 hover:bg-emerald-500/20 dark:text-emerald-400 dark:border-emerald-400/30',
        iconColor: 'bg-emerald-500',
        pulsing: true,
        tooltip: (
          <StatusInfoTooltip
            theme="blue"
            icon={<Activity className="h-3.5 w-3.5" />}
            title={<Trans>Recovering</Trans>}
            subtitle={<Trans>Download activity looks healthy</Trans>}
          >
            <div className="text-xs text-muted-foreground leading-relaxed">
              <Trans>
                Transient monitoring errors are being preserved until sustained
                download progress confirms the stream is healthy.
              </Trans>
            </div>
            {streamer.consecutive_error_count > 0 && (
              <div className="flex items-center justify-between text-xs p-2 rounded-md bg-muted/30 border border-border/40">
                <span className="text-muted-foreground font-medium">
                  <Trans>Pending Error Clears</Trans>
                </span>
                <Badge
                  variant="secondary"
                  className="font-mono font-bold text-[10px] bg-emerald-500/10 text-emerald-700 border-emerald-500/20 dark:text-emerald-400"
                >
                  {streamer.consecutive_error_count}
                </Badge>
              </div>
            )}
          </StatusInfoTooltip>
        ),
      };
    }

    if (isTemporarilyPaused && disabledUntil) {
      return {
        label: <Trans>Temporarily Paused</Trans>,
        color:
          'bg-amber-500/10 text-amber-600 border-amber-500/20 hover:bg-amber-500/20 dark:text-amber-400 dark:border-amber-400/30',
        iconColor: 'bg-amber-500',
        pulsing: false,
        tooltip: (
          <StatusInfoTooltip
            theme="amber"
            icon={<Clock className="h-3.5 w-3.5" />}
            title={<Trans>Temporarily Paused</Trans>}
            subtitle={<Trans>Streamer is on cooldown</Trans>}
          >
            <div className="flex items-center justify-between text-xs p-2 rounded-md bg-muted/30 border border-border/40">
              <div className="flex items-center gap-1.5 text-muted-foreground">
                <Clock className="h-3.5 w-3.5 text-[var(--tooltip-theme-color)]" />
                <span className="font-medium">
                  <Trans>Resuming in</Trans>
                </span>
              </div>
              <Badge
                variant="secondary"
                className="font-mono font-bold text-[10px] bg-amber-500/10 text-amber-700 border-amber-500/20 dark:text-amber-400"
              >
                <RelativeTime date={disabledUntil} />
              </Badge>
            </div>

            <div className="flex items-center justify-between text-xs px-1">
              <span className="text-muted-foreground">
                <Trans>Until</Trans>
              </span>
              <span className="font-mono text-xs font-medium text-foreground/80">
                {formatDate(i18n.locale, disabledUntil, {
                  timeStyle: 'medium',
                })}
              </span>
            </div>

            {streamer.last_error && (
              <div className="space-y-2 pt-1">
                <p className="text-[10px] font-medium text-muted-foreground uppercase tracking-wider flex items-center gap-1.5 ml-0.5">
                  <AlertCircle className="h-3 w-3 opacity-70" />
                  <Trans>Last Error</Trans>
                </p>
                <div className="text-xs bg-muted/40 text-muted-foreground/90 p-2.5 rounded-md font-mono break-all border border-border/40 shadow-sm leading-relaxed max-h-[120px] overflow-y-auto">
                  {streamer.last_error}
                </div>
              </div>
            )}
          </StatusInfoTooltip>
        ),
      };
    }

    if (streamer.state === 'NOT_FOUND') {
      return {
        label: <Trans>Streamer not found</Trans>,
        color:
          'bg-orange-500/10 text-orange-600 border-orange-500/20 hover:bg-orange-500/20 dark:text-orange-400 dark:border-orange-400/30',
        iconColor: 'bg-orange-500',
        pulsing: false,
        tooltip: (
          <StatusInfoTooltip
            theme="orange"
            icon={<UserX className="h-3.5 w-3.5" />}
            title={<Trans>Streamer not found</Trans>}
            subtitle={<Trans>Streamer no longer exists on the platform</Trans>}
          >
            <div className="text-xs text-muted-foreground leading-relaxed">
              <Trans>
                The platform reported this streamer as missing. The channel may
                have been deleted or banned, or the URL or ID is incorrect.
                Consider removing or updating this streamer.
              </Trans>
            </div>
            {streamer.last_error && (
              <div className="mt-1 pt-2 border-t border-border/10">
                <p className="text-[10px] text-muted-foreground mb-1.5 flex items-center gap-1">
                  <AlertTriangle className="h-3 w-3 text-[var(--tooltip-theme-color)]" />
                  <Trans>Error Details</Trans>
                </p>
                <div className="text-xs bg-muted/50 p-2 rounded-md font-mono text-muted-foreground break-all border border-border/50 leading-relaxed">
                  {streamer.last_error}
                </div>
              </div>
            )}
          </StatusInfoTooltip>
        ),
      };
    }

    if (stopState) {
      return {
        label: <Trans>Monitoring Stopped</Trans>,
        color:
          'bg-red-500/10 text-red-600 border-red-500/20 hover:bg-red-500/20 dark:text-red-400 dark:border-red-400/30',
        iconColor: 'bg-red-500',
        pulsing: false,
        tooltip: (
          <StatusInfoTooltip
            theme="red"
            icon={<XCircle className="h-3.5 w-3.5" />}
            title={<Trans>Monitoring Stopped</Trans>}
          >
            <div className="flex items-center justify-between text-xs">
              <span className="text-muted-foreground">
                <Trans>Reason</Trans>
              </span>
              <Badge
                variant="outline"
                className="h-5 text-[10px] font-medium border-destructive/20 bg-destructive/5 text-destructive"
              >
                {stopReason(stopState)}
              </Badge>
            </div>
            {streamer.last_error && (
              <div className="mt-1 pt-2 border-t border-border/10">
                <p className="text-[10px] text-muted-foreground mb-1.5 flex items-center gap-1">
                  <AlertTriangle className="h-3 w-3 text-[var(--tooltip-theme-color)]" />
                  <Trans>Error Details</Trans>
                </p>
                <div className="text-xs bg-muted/50 p-2 rounded-md font-mono text-muted-foreground break-all border border-border/50 leading-relaxed">
                  {streamer.last_error}
                </div>
              </div>
            )}
          </StatusInfoTooltip>
        ),
      };
    }

    // No usable account. The states above win: recovery means a download is
    // making progress, and a user who disabled the streamer, a pause, a
    // missing streamer or stopped monitoring says why no check runs at all; the
    // backend also drops the block once monitoring stops. The block outranks
    // everything below because none of it records while no account works:
    // queued, live without a download (a start waiting for an account keeps
    // the streamer live), inspecting, scheduled and offline. A running
    // download keeps "Recording": a later poll's block does not stop a recording
    // that already has its account.
    const credentialBlock =
      streamer.enabled && !hasActiveDownload
        ? streamer.credential_blocked
        : null;
    if (credentialBlock) {
      return {
        label: blockLabel(credentialBlock.reason),
        color:
          'bg-amber-500/10 text-amber-600 border-amber-500/20 hover:bg-amber-500/20 dark:text-amber-400 dark:border-amber-400/30',
        iconColor: 'bg-amber-500',
        pulsing: false,
        tooltip: (
          <CredentialBlockTooltip
            block={credentialBlock}
            showSince={hydrated}
          />
        ),
      };
    }

    // Queued: live but parked on the concurrency queue, waiting for a
    // download slot to free up. Renders BEFORE the standard LIVE
    // branch so the user sees "why nothing is recording" rather than
    // a bare red Live dot with no progress indicator.
    if (streamer.state === 'LIVE' && queuedEntry && !hasActiveDownload) {
      const queuedDate = new Date(Number(queuedEntry.queuedAtMs));
      const queuedDateValid =
        !isNaN(queuedDate.getTime()) && queuedDate.getFullYear() > 1970;
      const isHigh = queuedEntry.isHighPriority;
      return {
        label: <Trans>Queued</Trans>,
        color: isHigh
          ? 'bg-rose-500/10 text-rose-600 border-rose-500/20 hover:bg-rose-500/20 dark:text-rose-400 dark:border-rose-400/30'
          : 'bg-amber-500/10 text-amber-600 border-amber-500/20 hover:bg-amber-500/20 dark:text-amber-400 dark:border-amber-400/30',
        iconColor: isHigh ? 'bg-rose-500' : 'bg-amber-500',
        pulsing: true,
        tooltip: (
          <StatusInfoTooltip
            theme={isHigh ? 'red' : 'amber'}
            icon={<Hourglass className="h-3.5 w-3.5" />}
            title={<Trans>Queued for download</Trans>}
            subtitle={
              isHigh ? (
                <Trans>
                  High-priority slot waiting (concurrency limit reached)
                </Trans>
              ) : (
                <Trans>Concurrency limit reached</Trans>
              )
            }
          >
            <div className="text-xs text-muted-foreground leading-relaxed">
              <Trans>
                This stream is live but the global download limit is fully in
                use. Recording and chat collection will start automatically when
                a slot frees.
              </Trans>
            </div>
            {queuedDateValid && hydrated && (
              <div className="flex items-center justify-between text-xs p-2 rounded-md bg-muted/30 border border-border/40">
                <div className="flex items-center gap-1.5 text-muted-foreground">
                  <Clock className="h-3.5 w-3.5 text-[var(--tooltip-theme-color)]" />
                  <span className="font-medium">
                    <Trans>Waiting since</Trans>
                  </span>
                </div>
                <Badge
                  variant="secondary"
                  className={`font-mono font-bold text-[10px] ${
                    isHigh
                      ? 'bg-rose-500/10 text-rose-700 border-rose-500/20 dark:text-rose-400'
                      : 'bg-amber-500/10 text-amber-700 border-amber-500/20 dark:text-amber-400'
                  }`}
                >
                  <RelativeTime date={queuedDate} />
                </Badge>
              </div>
            )}
          </StatusInfoTooltip>
        ),
      };
    }

    // Standard states
    if (streamer.state === 'LIVE') {
      return {
        label: hasActiveDownload ? (
          <Trans context="streamer status">Recording</Trans>
        ) : (
          <Trans>Live</Trans>
        ),
        color:
          'bg-red-500/10 text-red-500 hover:bg-red-500/20 border-red-500/20 animate-pulse',
        iconColor: 'bg-red-500',
        pingColor: 'bg-red-400',
        pulsing: true,
        variant: 'live',
        tooltip: null,
      };
    }

    if (streamer.state === 'INSPECTING_LIVE') {
      return {
        label: <Trans>Inspecting</Trans>,
        color:
          'bg-blue-500/10 text-blue-600 border-blue-500/20 hover:bg-blue-500/20 dark:text-blue-400 dark:border-blue-400/30',
        iconColor: 'bg-blue-500',
        pulsing: true,
        tooltip: (
          <StatusInfoTooltip
            theme="blue"
            icon={<Loader2 className="h-3.5 w-3.5 animate-spin" />}
            title={<Trans>Inspecting</Trans>}
          >
            <div className="p-2 text-xs font-medium">
              <Trans>Checking stream status...</Trans>
            </div>
          </StatusInfoTooltip>
        ),
      };
    }

    if (streamer.state === 'OUT_OF_SCHEDULE') {
      return {
        label: <Trans>Scheduled</Trans>,
        color:
          'bg-violet-500/10 text-violet-600 border-violet-500/20 hover:bg-violet-500/20 dark:text-violet-400 dark:border-violet-400/30',
        iconColor: 'bg-violet-500',
        pulsing: false,
        tooltip: (
          <StatusInfoTooltip
            theme="violet"
            icon={<Calendar className="h-3.5 w-3.5" />}
            title={<Trans>Held back by your recording filters</Trans>}
          >
            <div className="text-xs text-muted-foreground leading-relaxed">
              <Trans>
                This streamer is live, but the time, title or category does not
                match your recording filters.
              </Trans>
            </div>
            <div className="flex items-center gap-1.5 text-xs text-violet-600 dark:text-violet-400 font-medium">
              <Calendar className="h-3.5 w-3.5 text-[var(--tooltip-theme-color)]" />
              <Trans>Recording starts once the stream matches them</Trans>
            </div>
          </StatusInfoTooltip>
        ),
      };
    }

    if (streamer.state === 'NOT_LIVE') {
      const unrecordable =
        streamer.enabled && !hasActiveDownload ? streamer.unrecordable : null;
      if (unrecordable) {
        const copy = UNRECORDABLE_REASONS[unrecordable.reason];
        const label = i18n._(copy.label);
        const untilDate = parseUnrecordableUntil(unrecordable.until);

        return {
          label,
          color:
            'bg-amber-500/10 text-amber-600 border-amber-500/20 hover:bg-amber-500/20 dark:text-amber-400 dark:border-amber-400/30',
          iconColor: 'bg-amber-500',
          pulsing: false,
          tooltip: (
            <StatusInfoTooltip
              theme="amber"
              icon={<ShieldAlert className="h-3.5 w-3.5" />}
              title={label}
              subtitle={<Trans>Monitoring continues automatically</Trans>}
            >
              <div className="text-xs text-muted-foreground leading-relaxed">
                {i18n._(copy.detail)}{' '}
                <Trans>
                  Checks continue, and recording resumes automatically once the
                  restriction lifts.
                </Trans>
              </div>
              {untilDate && (
                <div className="flex items-center justify-between text-xs p-2 rounded-md bg-muted/30 border border-border/40">
                  <div className="flex items-center gap-1.5 text-muted-foreground">
                    <Clock className="h-3.5 w-3.5 text-[var(--tooltip-theme-color)]" />
                    <span className="font-medium">
                      <Trans>Until</Trans>
                    </span>
                  </div>
                  <span className="font-mono text-[10px] font-bold text-amber-700 dark:text-amber-400">
                    {formatDate(i18n.locale, untilDate, {
                      dateStyle: 'medium',
                      timeStyle: 'short',
                    })}
                  </span>
                </div>
              )}
            </StatusInfoTooltip>
          ),
        };
      }

      return {
        label: <Trans>Offline</Trans>,
        color:
          'bg-muted/50 text-muted-foreground border-border/50 hover:bg-muted/80',
        iconColor: 'bg-muted-foreground/40',
        pulsing: false,
        tooltip: lastActivityTooltip(<Trans>Offline</Trans>, streamer),
      };
    }

    // Only a pause with no end time is left.
    return {
      label: <Trans>Temporarily Paused</Trans>,
      color: 'bg-muted text-muted-foreground border-transparent',
      iconColor: 'bg-muted-foreground',
      pulsing: false,
      tooltip: null,
    };
  }, [
    streamer,
    disabledUntil,
    isTemporarilyPaused,
    stopState,
    isRecovering,
    hasActiveDownload,
    queuedEntry,
    i18n,
    hydrated,
  ]);
}
