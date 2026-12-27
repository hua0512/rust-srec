import type { ReactNode } from 'react';
import {
  Cloud,
  FileOutput,
  FolderOutput,
  HelpCircle,
  Link2,
  Loader2,
  Trash2,
  TriangleAlert,
} from 'lucide-react';
import type { UseQueryResult } from '@tanstack/react-query';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import type { PipelineOutcome, PipelinePreviewResponse } from '@/api/schemas';
import { Badge } from '@/components/ui/badge';
import { cardSurfaceVariants } from '@/components/ui/card';
import { cn } from '@/lib/utils';
import {
  bucketKey,
  destinationKey,
  destinationLabel,
  fileLabel,
} from './simulation/labels';

const DESTINATION_ICONS = {
  remote: Cloud,
  folder: FolderOutput,
  links: Link2,
} as const;

function OutcomeNote({
  icon,
  children,
}: {
  icon: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="rounded-xl border border-border/50 bg-muted/20 px-4 py-3 flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
      {icon}
      <span>{children}</span>
    </div>
  );
}

/**
 * What unsaved steps leave behind, from their `simulation`. `isEmpty` says that no stage has steps,
 * so there is nothing to simulate.
 */
export function SimulatedOutcomeBar({
  simulation,
  isEmpty,
  hasUnknownInherited = false,
}: {
  simulation: UseQueryResult<PipelinePreviewResponse>;
  isEmpty: boolean;
  hasUnknownInherited?: boolean;
}) {
  const { data, isError } = simulation;
  if (isEmpty) {
    return (
      <OutcomeNote
        icon={<FileOutput className="h-4 w-4 shrink-0 text-primary/70" />}
      >
        {hasUnknownInherited ? (
          <Trans>
            No steps defined here — recordings follow the platform or global
            post-processing settings.
          </Trans>
        ) : (
          <Trans>
            No post-processing configured yet — original recordings stay in your
            output folder untouched.
          </Trans>
        )}
      </OutcomeNote>
    );
  }
  if (data?.stages.some((stage) => stage.errors.length > 0)) {
    return (
      <OutcomeNote
        icon={
          <TriangleAlert className="h-4 w-4 shrink-0 text-amber-600 dark:text-amber-400" />
        }
      >
        <Trans>
          A stage cannot run as it is set up, so what you end up with is not
          known.
        </Trans>
      </OutcomeNote>
    );
  }
  if (data) return <PipelineOutcomeBar outcome={data} />;
  return isError ? (
    <OutcomeNote icon={<HelpCircle className="h-4 w-4 shrink-0" />}>
      <Trans>Could not work out what you end up with.</Trans>
    </OutcomeNote>
  ) : (
    <OutcomeNote icon={<Loader2 className="h-4 w-4 shrink-0 animate-spin" />}>
      <Trans>Working out what you end up with…</Trans>
    </OutcomeNote>
  );
}

/**
 * Which files remain locally, where copies go, and what is removed locally. Counts are left out,
 * because they are those of a sample stream.
 */
export function PipelineOutcomeBar({ outcome }: { outcome: PipelineOutcome }) {
  const { i18n } = useLingui();
  const { kept_local, uploaded, removed_local, has_uncertain_steps } = outcome;

  return (
    <div className={cn(cardSurfaceVariants(), 'px-4 py-3.5 space-y-2.5')}>
      <div className="flex flex-wrap items-center gap-2 text-xs">
        <span className="inline-flex items-center gap-1.5 font-medium text-foreground shrink-0">
          <FileOutput className="h-3.5 w-3.5 text-primary" />
          <Trans>You end up with</Trans>
        </span>
        {kept_local.length > 0 ? (
          kept_local.map((bucket) => (
            <Badge
              key={bucketKey(bucket)}
              variant="secondary"
              className="text-[11px] font-normal"
            >
              {fileLabel(i18n, bucket)}
            </Badge>
          ))
        ) : uploaded.length > 0 ? (
          <span className="text-muted-foreground">
            <Trans>No local copies left</Trans>
          </span>
        ) : (
          <span className="text-destructive">
            <Trans>Nothing: every file is deleted</Trans>
          </span>
        )}

        {uploaded.map((destination) => {
          const Icon = DESTINATION_ICONS[destination.kind];
          return (
            <Badge
              key={destinationKey(destination)}
              variant="outline"
              className="text-[11px] font-normal gap-1 border-sky-500/30 bg-sky-500/5 text-sky-700 dark:text-sky-300"
            >
              <Icon className="h-3 w-3 shrink-0" />
              <span>→ {destinationLabel(i18n, destination)}</span>
            </Badge>
          );
        })}

        {has_uncertain_steps && (
          <Badge
            variant="outline"
            className="text-[11px] font-normal gap-1 border-dashed text-muted-foreground"
          >
            <HelpCircle className="h-3 w-3 shrink-0" />
            <Trans>Plus custom command output</Trans>
          </Badge>
        )}
      </div>

      {removed_local.length > 0 && (
        <div className="flex flex-wrap items-center gap-2 text-xs pt-2 border-t border-border/40">
          <span className="inline-flex items-center gap-1.5 font-medium text-destructive shrink-0">
            <Trash2 className="h-3.5 w-3.5" />
            <Trans>Removed locally</Trans>
          </span>
          {removed_local.map((bucket) => (
            <RemovedBadge key={bucketKey(bucket)} bucket={bucket}>
              {fileLabel(i18n, bucket)}
            </RemovedBadge>
          ))}
        </div>
      )}
    </div>
  );
}

/** A removed file, in red only when no copy of it is left. */
export function RemovedBadge({
  bucket,
  children,
}: {
  bucket: Pick<PipelineOutcome['removed_local'][number], 'copied_to'>;
  children: ReactNode;
}) {
  return (
    <Badge
      variant="outline"
      className={cn(
        'text-[11px] font-normal gap-1',
        bucket.copied_to
          ? 'text-muted-foreground'
          : 'border-destructive/30 bg-destructive/5 text-destructive',
      )}
    >
      <span>{children}</span>
      {bucket.copied_to === 'remote' ? (
        <span>
          · <Trans>uploaded first</Trans>
        </span>
      ) : bucket.copied_to === 'folder' ? (
        <span>
          · <Trans>copied elsewhere first</Trans>
        </span>
      ) : null}
    </Badge>
  );
}
