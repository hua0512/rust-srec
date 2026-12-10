import { memo, useState, useEffect } from 'react';
import { Link } from '@tanstack/react-router';
import { CardContent } from '@/components/ui/card';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  AlertDialogTrigger,
} from '@/components/ui/alert-dialog';
import { Badge } from '@/components/ui/badge';
import {
  XCircle,
  CheckCircle2,
  Check,
  Timer,
  ExternalLink,
  Layers,
  Trash2,
  CircleDashed,
} from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { t, plural } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { type DagSummary } from '@/api/schemas';

import { cn } from '@/lib/utils';
import {
  CardHeaderRow,
  CardIconTile,
  CardMenuButton,
  CardMetaFooter,
  DecoratedCard,
} from '@/components/shared/decorated-card';
import { formatRelativeTime } from '@/lib/datetime';
import {
  getStatusConfig,
  getStatusLabel,
  withOutcome,
} from '@/components/pipeline/status-config';

interface PipelineSummaryCardProps {
  pipeline: DagSummary;
  onCancelPipeline?: (pipelineId: string) => void;
  onDeletePipeline?: (pipelineId: string) => void;
  onViewDetails: (pipelineId: string) => void;
  selectionMode?: boolean;
  isSelected?: boolean;
  onSelectChange?: (pipelineId: string, selected: boolean) => void;
}

// Custom comparison function to prevent unnecessary re-renders.
// The selection props are compared too — omitting them would stop the checkbox
// and ring from re-rendering when the selection changes.
function arePropsEqual(
  prevProps: PipelineSummaryCardProps,
  nextProps: PipelineSummaryCardProps,
): boolean {
  const prevPipeline = prevProps.pipeline;
  const nextPipeline = nextProps.pipeline;

  return (
    prevPipeline.id === nextPipeline.id &&
    prevPipeline.status === nextPipeline.status &&
    prevPipeline.outcome === nextPipeline.outcome &&
    prevPipeline.steps_nothing_to_do === nextPipeline.steps_nothing_to_do &&
    prevPipeline.progress_percent === nextPipeline.progress_percent &&
    prevPipeline.completed_steps === nextPipeline.completed_steps &&
    prevPipeline.failed_steps === nextPipeline.failed_steps &&
    prevPipeline.total_steps === nextPipeline.total_steps &&
    prevPipeline.created_at === nextPipeline.created_at &&
    prevProps.selectionMode === nextProps.selectionMode &&
    prevProps.isSelected === nextProps.isSelected &&
    prevProps.onSelectChange === nextProps.onSelectChange &&
    prevProps.onCancelPipeline === nextProps.onCancelPipeline &&
    prevProps.onDeletePipeline === nextProps.onDeletePipeline &&
    prevProps.onViewDetails === nextProps.onViewDetails
  );
}

export const PipelineSummaryCard = memo(function PipelineSummaryCard({
  pipeline,
  onCancelPipeline,
  onDeletePipeline,
  onViewDetails,
  selectionMode = false,
  isSelected = false,
  onSelectChange,
}: PipelineSummaryCardProps) {
  const { i18n } = useLingui();

  const [mounted, setMounted] = useState(false);
  useEffect(() => {
    setMounted(true);
  }, []);
  const statusKey = pipeline.status;
  const displayStatus = withOutcome(statusKey, pipeline.outcome);
  const statusConfig = getStatusConfig(displayStatus);
  const nothingToDo = pipeline.steps_nothing_to_do ?? 0;

  const isCompleted = statusKey === 'COMPLETED';
  const isFailed = statusKey === 'FAILED';
  const isCancelled = statusKey === 'CANCELLED';
  const isPending = statusKey === 'PENDING';
  const isProcessing = statusKey === 'PROCESSING';
  const canCancel = isPending || isProcessing;
  const statusLabel = getStatusLabel(i18n, displayStatus);

  // In selection mode the card toggles its own selection instead of navigating,
  // and `[&_a]:pointer-events-none` stops the title Link from swallowing the click.
  const handleCardClick = () => {
    if (selectionMode) {
      onSelectChange?.(pipeline.id, !isSelected);
      return;
    }
    onViewDetails(pipeline.id);
  };

  return (
    <DecoratedCard
      hover="interactive"
      onClick={handleCardClick}
      role={selectionMode ? 'checkbox' : undefined}
      aria-checked={selectionMode ? isSelected : undefined}
      tabIndex={selectionMode ? 0 : undefined}
      onKeyDown={(event) => {
        if (selectionMode && (event.key === 'Enter' || event.key === ' ')) {
          event.preventDefault();
          onSelectChange?.(pipeline.id, !isSelected);
        }
      }}
      className={cn(
        selectionMode && 'select-none [&_a]:pointer-events-none',
        isSelected && 'border-primary/50 outline-2 outline-primary',
      )}
    >
      {selectionMode && (
        <div
          className={cn(
            'absolute right-3 top-3 z-20 flex h-6 w-6 items-center justify-center rounded-full border-2 shadow-sm transition-colors',
            isSelected
              ? 'border-primary bg-primary text-primary-foreground'
              : 'border-border bg-background/90 text-transparent',
          )}
        >
          <Check className="h-3.5 w-3.5" />
        </div>
      )}
      <CardHeaderRow
        className="gap-3 sm:gap-4 p-3 sm:pb-2"
        icon={
          <CardIconTile
            icon={statusConfig.icon}
            className={cn(
              'p-2.5 sm:p-3 rounded-xl sm:rounded-2xl',
              statusConfig.bgColor,
            )}
            iconClassName="h-4 w-4 sm:h-5 sm:w-5"
          />
        }
        title={
          <Link
            to="/pipeline/executions/$pipelineId"
            params={{ pipelineId: pipeline.id }}
            className="hover:underline underline-offset-4 decoration-primary/50"
            onClick={(e: React.MouseEvent) => e.stopPropagation()}
          >
            PIPE-{pipeline.id.substring(0, 8)}
          </Link>
        }
        subtitle={
          pipeline.streamer_name ?? pipeline.name ?? pipeline.streamer_id
        }
        actions={
          <>
            <Badge
              variant={statusConfig.badgeVariant}
              className="py-0 h-6 text-[10px] sm:text-xs"
            >
              {statusLabel}
            </Badge>
            <DropdownMenu>
              <DropdownMenuTrigger
                asChild
                onClick={(e) => e.stopPropagation()}
                // Hidden while selecting so the row has a single click target.
                className={cn(selectionMode && 'hidden')}
              >
                <CardMenuButton />
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end" className="w-48">
                <DropdownMenuItem
                  onClick={(e) => {
                    e.stopPropagation();
                    onViewDetails(pipeline.id);
                  }}
                >
                  <ExternalLink className="mr-2 h-4 w-4" />{' '}
                  <Trans>View Details</Trans>
                </DropdownMenuItem>
                {canCancel && onCancelPipeline && (
                  <>
                    <DropdownMenuSeparator />
                    <AlertDialog>
                      <AlertDialogTrigger asChild>
                        <DropdownMenuItem
                          className="text-destructive focus:text-destructive"
                          onSelect={(e) => e.preventDefault()}
                          onClick={(e) => e.stopPropagation()}
                        >
                          <XCircle className="mr-2 h-4 w-4" />{' '}
                          <Trans>Cancel</Trans>
                        </DropdownMenuItem>
                      </AlertDialogTrigger>
                      <AlertDialogContent onClick={(e) => e.stopPropagation()}>
                        <AlertDialogHeader>
                          <AlertDialogTitle>
                            <Trans>Cancel Pipeline?</Trans>
                          </AlertDialogTitle>
                          <AlertDialogDescription>
                            <Trans>
                              This will cancel all pending and processing jobs
                              in this pipeline.
                            </Trans>
                          </AlertDialogDescription>
                        </AlertDialogHeader>
                        <AlertDialogFooter>
                          <AlertDialogCancel>
                            <Trans>Keep Running</Trans>
                          </AlertDialogCancel>
                          <AlertDialogAction
                            onClick={() => onCancelPipeline(pipeline.id)}
                            className="bg-destructive text-destructive-foreground hover:bg-destructive/90"
                          >
                            <Trans>Cancel</Trans>
                          </AlertDialogAction>
                        </AlertDialogFooter>
                      </AlertDialogContent>
                    </AlertDialog>
                  </>
                )}

                {/* Delete option for terminal states */}
                {(isCompleted || isFailed || isCancelled) &&
                  onDeletePipeline && (
                    <>
                      <DropdownMenuSeparator />
                      <AlertDialog>
                        <AlertDialogTrigger asChild>
                          <DropdownMenuItem
                            className="text-destructive focus:text-destructive"
                            onSelect={(e) => e.preventDefault()}
                            onClick={(e) => e.stopPropagation()}
                          >
                            <Trash2 className="mr-2 h-4 w-4" />{' '}
                            <Trans>Delete</Trans>
                          </DropdownMenuItem>
                        </AlertDialogTrigger>
                        <AlertDialogContent
                          onClick={(e) => e.stopPropagation()}
                        >
                          <AlertDialogHeader>
                            <AlertDialogTitle>
                              <Trans>Delete Pipeline?</Trans>
                            </AlertDialogTitle>
                            <AlertDialogDescription>
                              <Trans>
                                This will permanently delete the pipeline and
                                all its associated jobs and logs. This action
                                cannot be undone.
                              </Trans>
                            </AlertDialogDescription>
                          </AlertDialogHeader>
                          <AlertDialogFooter>
                            <AlertDialogCancel>
                              <Trans>Cancel</Trans>
                            </AlertDialogCancel>
                            <AlertDialogAction
                              onClick={() => onDeletePipeline(pipeline.id)}
                              className="bg-destructive text-white hover:bg-destructive/90"
                            >
                              <Trans>Delete</Trans>
                            </AlertDialogAction>
                          </AlertDialogFooter>
                        </AlertDialogContent>
                      </AlertDialog>
                    </>
                  )}
              </DropdownMenuContent>
            </DropdownMenu>
          </>
        }
      />

      <CardContent className="relative pb-4 flex-1 z-10">
        <p className="text-[10px] sm:text-xs text-muted-foreground/80 mb-3 sm:mb-4 leading-relaxed font-light truncate">
          <Trans>Created</Trans>{' '}
          {mounted
            ? formatRelativeTime(new Date(pipeline.created_at), i18n.locale)
            : '-'}
          {pipeline.session_id && (
            <Trans> - Session: {pipeline.session_id.substring(0, 8)}</Trans>
          )}
        </p>

        {/* Job Counts */}
        <div className="flex items-center gap-3 flex-wrap">
          <div className="flex items-center gap-1.5 px-2 py-1 rounded-md bg-muted/50 border">
            <Layers className="h-3 w-3 text-muted-foreground" />
            <span className="text-[10px] font-medium">
              {t(
                i18n,
              )`${plural(pipeline.total_steps, { one: '# step', other: '# steps' })}`}
            </span>
          </div>
          {pipeline.completed_steps > 0 && (
            <div className="flex items-center gap-1.5 px-2 py-1 rounded-md bg-green-500/10 border border-green-500/20">
              <CheckCircle2 className="h-3 w-3 text-green-500" />
              <span className="text-[10px] font-medium text-green-600 dark:text-green-400">
                {t(
                  i18n,
                )`${plural(pipeline.completed_steps, { one: '# done', other: '# done' })}`}
              </span>
            </div>
          )}
          {nothingToDo > 0 && (
            <div className="flex items-center gap-1.5 px-2 py-1 rounded-md bg-muted border border-border">
              <CircleDashed className="h-3 w-3 text-muted-foreground" />
              <span className="text-[10px] font-medium text-muted-foreground">
                {t(
                  i18n,
                )`${plural(nothingToDo, { one: '# had nothing to do', other: '# had nothing to do' })}`}
              </span>
            </div>
          )}
          {pipeline.failed_steps > 0 && (
            <div className="flex items-center gap-1.5 px-2 py-1 rounded-md bg-red-500/10 border border-red-500/20">
              <XCircle className="h-3 w-3 text-red-500" />
              <span className="text-[10px] font-medium text-red-600 dark:text-red-400">
                {t(
                  i18n,
                )`${plural(pipeline.failed_steps, { one: '# failed', other: '# failed' })}`}
              </span>
            </div>
          )}
        </div>

        <div className="flex items-center gap-2 mt-3 text-xs text-muted-foreground">
          <Timer className="h-3 w-3" />
          <span>
            <Trans>Progress:</Trans>{' '}
            {(pipeline.progress_percent || 0).toFixed(1)}%
          </span>
        </div>

        {/* Failed indicator */}
        {isFailed && (
          <div className="mt-3 p-2 rounded-md bg-red-500/10 border border-red-500/20">
            <p className="text-[10px] text-red-500 line-clamp-2">
              <Trans>Pipeline has failed jobs. Click to view details.</Trans>
            </p>
          </div>
        )}
      </CardContent>

      <CardMetaFooter>
        <span className="font-mono opacity-50">
          {t(
            i18n,
          )`${plural(pipeline.total_steps, { one: '# step', other: '# steps' })}`}
        </span>
        <span className="font-mono opacity-50">
          {(pipeline.progress_percent || 0).toFixed(1)}%
        </span>
      </CardMetaFooter>
    </DecoratedCard>
  );
}, arePropsEqual);
