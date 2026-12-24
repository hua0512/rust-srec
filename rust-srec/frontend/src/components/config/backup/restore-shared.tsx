import { useId } from 'react';
import type { QueryClient } from '@tanstack/react-query';
import { msg } from '@lingui/core/macro';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { AlertTriangle, Info, RefreshCw } from 'lucide-react';

import { invalidateCredentialQueries } from '@/api/credential-profiles';
import { invalidateProxyQueries } from '@/api/proxies';
import { queryKeys } from '@/api/query-keys';
import type { ImportResult } from '@/api/schemas/cloud-backup';
import { invalidatePipelineChecks } from '@/components/pipeline/review/use-lint-report';
import { Badge } from '@/components/ui/badge';
import { Checkbox } from '@/components/ui/checkbox';
import { Label } from '@/components/ui/label';
import { cn } from '@/lib/utils';

type StatChange = 'create' | 'update' | 'delete';

const STAT_CHANGE_COLORS: Record<StatChange, string> = {
  create:
    'text-emerald-600 dark:text-emerald-400 bg-emerald-500/10 border-emerald-500/20',
  update: 'text-blue-600 dark:text-blue-400 bg-blue-500/10 border-blue-500/20',
  delete: 'text-red-600 dark:text-red-400 bg-red-500/10 border-red-500/20',
};

/**
 * Invalidate every query root that a configuration import or cloud restore can write.
 * Imports are not broadcast on the live event stream, so this is the only refresh these views get.
 */
export function invalidateAfterConfigImport(queryClient: QueryClient): void {
  for (const queryKey of [
    queryKeys.config.all,
    queryKeys.streamers.all,
    queryKeys.templates.all,
    queryKeys.engines.all,
    queryKeys.notifications.all,
    queryKeys.jobPresets.all,
    queryKeys.pipeline.workflows.all,
    queryKeys.pipeline.recipes.all,
  ]) {
    void queryClient.invalidateQueries({ queryKey });
  }
  void invalidateProxyQueries(queryClient);
  void invalidateCredentialQueries(queryClient);
  void invalidatePipelineChecks(queryClient);
}

/**
 * One row of the import summary.
 *
 * Lives at module scope so rows keep their identity while dialog state changes.
 */
function StatItem({
  label,
  count,
  type,
}: {
  label: string;
  count: number;
  type: StatChange;
}) {
  const { i18n } = useLingui();

  if (count <= 0) return null;

  const labels: Record<StatChange, string> = {
    create: i18n._(msg`Created`),
    update: i18n._(msg`Updated`),
    delete: i18n._(msg`Deleted`),
  };

  return (
    <div
      className={cn(
        'flex items-center justify-between py-1.5 px-3 rounded-md text-sm border',
        STAT_CHANGE_COLORS[type],
      )}
    >
      <span className="font-medium">{label}</span>
      <div className="flex items-center gap-2">
        <span className="text-[10px] uppercase font-bold tracking-wider opacity-80">
          {labels[type]}
        </span>
        <Badge
          variant="outline"
          className={cn(
            'border-none bg-background/50 font-mono text-xs',
            STAT_CHANGE_COLORS[type],
          )}
        >
          {count}
        </Badge>
      </div>
    </div>
  );
}

/**
 * Structured change breakdown, the backend's warnings, and a restart notice, shown after a local
 * or cloud restore succeeds.
 */
export function ImportResultSummary({ result }: { result: ImportResult }) {
  const { i18n } = useLingui();
  const stats = result.stats;
  const warnings = result.warnings ?? [];
  const allZero = Object.values(stats).every((val) => (val ?? 0) === 0);

  return (
    <div className="space-y-4 py-2">
      <div className="grid gap-2 max-h-[60vh] overflow-y-auto pr-1">
        <StatItem
          label={i18n._(msg`Templates`)}
          count={stats.templates_created}
          type="create"
        />
        <StatItem
          label={i18n._(msg`Templates`)}
          count={stats.templates_updated}
          type="update"
        />
        <StatItem
          label={i18n._(msg`Templates`)}
          count={stats.templates_deleted}
          type="delete"
        />

        <StatItem
          label={i18n._(msg`Streamers`)}
          count={stats.streamers_created}
          type="create"
        />
        <StatItem
          label={i18n._(msg`Streamers`)}
          count={stats.streamers_updated}
          type="update"
        />
        <StatItem
          label={i18n._(msg`Streamers`)}
          count={stats.streamers_deleted}
          type="delete"
        />

        <StatItem
          label={i18n._(msg`Engines`)}
          count={stats.engines_created}
          type="create"
        />
        <StatItem
          label={i18n._(msg`Engines`)}
          count={stats.engines_updated}
          type="update"
        />
        <StatItem
          label={i18n._(msg`Engines`)}
          count={stats.engines_deleted}
          type="delete"
        />

        <StatItem
          label={i18n._(msg`Platforms`)}
          count={stats.platforms_updated}
          type="update"
        />

        <StatItem
          label={i18n._(msg({ message: 'Channels', context: 'notifications' }))}
          count={stats.channels_created}
          type="create"
        />
        <StatItem
          label={i18n._(msg({ message: 'Channels', context: 'notifications' }))}
          count={stats.channels_updated}
          type="update"
        />
        <StatItem
          label={i18n._(msg({ message: 'Channels', context: 'notifications' }))}
          count={stats.channels_deleted}
          type="delete"
        />

        <StatItem
          label={i18n._(msg`Action presets`)}
          count={stats.job_presets_created ?? 0}
          type="create"
        />
        <StatItem
          label={i18n._(msg`Action presets`)}
          count={stats.job_presets_updated ?? 0}
          type="update"
        />
        <StatItem
          label={i18n._(msg`Action presets`)}
          count={stats.job_presets_deleted ?? 0}
          type="delete"
        />

        <StatItem
          label={i18n._(msg`Workflows`)}
          count={stats.pipeline_presets_created ?? 0}
          type="create"
        />
        <StatItem
          label={i18n._(msg`Workflows`)}
          count={stats.pipeline_presets_updated ?? 0}
          type="update"
        />
        <StatItem
          label={i18n._(msg`Workflows`)}
          count={stats.pipeline_presets_deleted ?? 0}
          type="delete"
        />

        <StatItem
          label={i18n._(msg`Recipes`)}
          count={stats.pipeline_recipes_created ?? 0}
          type="create"
        />
        <StatItem
          label={i18n._(msg`Recipes`)}
          count={stats.pipeline_recipes_updated ?? 0}
          type="update"
        />
        <StatItem
          label={i18n._(msg`Recipes`)}
          count={stats.pipeline_recipes_deleted ?? 0}
          type="delete"
        />

        <StatItem
          label={i18n._(msg`Users`)}
          count={stats.users_created ?? 0}
          type="create"
        />
        <StatItem
          label={i18n._(msg`Users`)}
          count={stats.users_updated ?? 0}
          type="update"
        />
        <StatItem
          label={i18n._(msg`Users`)}
          count={stats.users_deleted ?? 0}
          type="delete"
        />

        {allZero && (
          <div className="flex flex-col items-center justify-center py-8 text-muted-foreground bg-muted/30 rounded-lg border border-dashed">
            <RefreshCw className="h-8 w-8 mb-2 opacity-50" />
            <span className="text-sm font-medium">
              <Trans>No changes detected</Trans>
            </span>
            <span className="text-xs opacity-70">
              <Trans>The configuration matches existing data</Trans>
            </span>
          </div>
        )}
      </div>

      {warnings.length > 0 && (
        <div className="rounded-lg border border-amber-500/20 bg-amber-500/10 p-4 text-amber-700 dark:text-amber-300">
          <p className="text-sm font-semibold">
            <Trans>Some settings were not restored as saved</Trans>
          </p>
          <ul className="mt-1 max-h-40 list-disc space-y-1 overflow-y-auto pl-4 text-xs leading-relaxed">
            {warnings.map((warning) => (
              <li key={warning} className="wrap-anywhere">
                {warning}
              </li>
            ))}
          </ul>
        </div>
      )}

      <div className="rounded-lg bg-orange-500/10 border border-orange-500/20 p-4 mt-2">
        <div className="flex gap-3">
          <AlertTriangle className="h-5 w-5 text-orange-600 dark:text-orange-400 shrink-0" />
          <div className="space-y-1">
            <p className="text-sm font-semibold text-orange-600 dark:text-orange-400">
              <Trans>Restart Required</Trans>
            </p>
            <p className="text-xs text-orange-600/80 dark:text-orange-400/80 leading-relaxed">
              <Trans>
                Please restart the system to ensure all configuration changes
                are fully applied.
              </Trans>
            </p>
          </div>
        </div>
      </div>
    </div>
  );
}

/** Shared cross-device safety toggles and session revocation warning for local and cloud restores. */
export function RestoreSafetyOptions({
  preserveOutputFolder,
  onPreserveOutputFolderChange,
  includeUsers,
  onIncludeUsersChange,
}: {
  preserveOutputFolder: boolean;
  onPreserveOutputFolderChange: (checked: boolean) => void;
  includeUsers: boolean;
  onIncludeUsersChange: (checked: boolean) => void;
}) {
  const preserveOutputFolderId = useId();
  const includeUsersId = useId();

  return (
    <div className="space-y-3">
      <Label className="text-sm font-semibold">
        <Trans>Restore Options</Trans>
      </Label>

      <div className="flex items-start gap-3 rounded-lg border bg-muted/20 p-3.5">
        <Checkbox
          id={preserveOutputFolderId}
          checked={preserveOutputFolder}
          onCheckedChange={(checked) =>
            onPreserveOutputFolderChange(checked === true)
          }
          className="mt-0.5"
        />
        <div className="space-y-1">
          <Label
            htmlFor={preserveOutputFolderId}
            className="text-sm font-medium cursor-pointer flex items-center gap-2"
          >
            <Trans>Keep current output folder</Trans>
            <Badge
              variant="secondary"
              className="text-[10px] h-5 bg-blue-500/10 text-blue-600 border-blue-200 dark:border-blue-800"
            >
              <Trans>Recommended</Trans>
            </Badge>
          </Label>
          <p className="text-xs text-muted-foreground leading-relaxed">
            <Trans>
              Keep this installation&apos;s global output folder instead of
              overwriting it with the path from the backup. Recommended when
              restoring across operating systems or Docker.
            </Trans>
          </p>
        </div>
      </div>

      <div
        className={cn(
          'rounded-lg border p-3.5 space-y-2.5 transition-colors',
          includeUsers ? 'border-orange-500/40 bg-orange-500/5' : 'bg-muted/20',
        )}
      >
        <div className="flex items-start gap-3">
          <Checkbox
            id={includeUsersId}
            checked={includeUsers}
            onCheckedChange={(checked) =>
              onIncludeUsersChange(checked === true)
            }
            className="mt-0.5"
          />
          <div className="space-y-1">
            <Label
              htmlFor={includeUsersId}
              className="text-sm font-medium cursor-pointer"
            >
              <Trans>Restore user accounts</Trans>
            </Label>
            <p className="text-xs text-muted-foreground leading-relaxed">
              <Trans>
                Import user accounts and password hashes from the backup. Leave
                off when restoring across devices to keep existing accounts and
                passwords.
              </Trans>
            </p>
          </div>
        </div>

        {includeUsers && (
          <div className="flex gap-2 rounded-md bg-orange-500/10 border border-orange-500/20 px-3 py-2 text-xs text-orange-700 dark:text-orange-300 leading-relaxed">
            <AlertTriangle className="h-4 w-4 mt-0.5 shrink-0" />
            <span>
              <Trans>
                Restoring user accounts replaces matching passwords (and removes
                omitted accounts in Replace All mode). Servers reject backups
                containing accounts whose default password has not been changed.
              </Trans>
            </span>
          </div>
        )}
      </div>

      <div className="flex gap-2.5 rounded-lg border border-dashed bg-muted/40 px-3.5 py-2.5 text-xs text-muted-foreground leading-relaxed">
        <Info className="h-4 w-4 mt-0.5 shrink-0 text-primary" />
        <span>
          <Trans>
            A successful import signs out all active sessions and requires
            signing in again, even when Restore user accounts is off.
          </Trans>
        </span>
      </div>
    </div>
  );
}
