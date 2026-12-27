import type { DragEvent, KeyboardEvent } from 'react';
import { motion } from 'motion/react';
import {
  AlertTriangle,
  ArrowDown,
  ArrowRightLeft,
  ArrowUp,
  GripVertical,
  MoreHorizontal,
  Settings,
  Trash2,
  Unlink,
  Workflow,
  X,
} from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { msg, plural, t } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import type {
  DagStepDefinition,
  PipelinePreset,
  ProcessorContract,
  Stage,
  ValidationIssue,
} from '@/api/schemas';
import { Button } from '@/components/ui/button';
import { Badge } from '@/components/ui/badge';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { usePrefersReducedMotion } from '@/hooks/use-prefers-reduced-motion';
import { cn } from '@/lib/utils';
import {
  getStepBadgeColor,
  getStepIcon,
  PROCESSOR_META,
} from '@/components/pipeline/constants';
import {
  getPresetIoFlow,
  summarizePresetConfig,
} from '@/components/pipeline/preset-summary';
import { IoFlowChip } from '@/components/pipeline/step-usage';
import type { ResolvedStepDetails } from '@/components/pipeline/file-simulation';
import {
  getJobPresetName,
  getPipelinePresetName,
} from '@/components/pipeline/presets/default-presets-i18n';
import {
  findContract,
  STAGE_LABELS,
  stageFit,
} from '@/components/pipeline/stage-fit';
import { issueText } from '@/components/pipeline/workflows/issue-text';
import { StepFlowBadges } from '@/components/pipeline/workflows/step-flow-badges';
import { getStepName } from '@/components/pipeline/workflows/step-operations';

const STAGE_ORDER: readonly Stage[] = ['segment', 'paired', 'session'];

export interface StageStepCardProps {
  stage: Stage;
  dagStep: DagStepDefinition;
  details: ResolvedStepDetails;
  workflowInfo: PipelinePreset | null;
  destructive: boolean;
  index: number;
  total: number;
  readOnly: boolean;
  draggable: boolean;
  isDragging: boolean;
  contracts: readonly ProcessorContract[] | undefined;
  editableStages: readonly Stage[];
  stepWarnings: ValidationIssue[];
  deleteAfterTransform: boolean;
  showBeforeLine: boolean;
  showAfterLine: boolean;
  onEdit: () => void;
  onDetach?: () => void;
  onRemove: () => void;
  onMoveUp?: () => void;
  onMoveDown?: () => void;
  onMoveToStage: (target: Stage) => void;
  onDragStart: (event: DragEvent<HTMLDivElement>) => void;
  onDragOver: (event: DragEvent<HTMLDivElement>) => void;
  onDrop: (event: DragEvent<HTMLDivElement>) => void;
  onDragEnd: () => void;
}

/**
 * Single action card inside a lifecycle stage column, supporting click-to-edit,
 * HTML5 drag-and-drop, keyboard reordering (`Up`/`Down` within stage,
 * `Alt+Left`/`Alt+Right` across stages), and an overflow action menu.
 */
export function StageStepCard({
  stage,
  dagStep,
  details,
  workflowInfo,
  destructive,
  index,
  total,
  readOnly,
  draggable,
  isDragging,
  contracts,
  editableStages,
  stepWarnings,
  deleteAfterTransform,
  showBeforeLine,
  showAfterLine,
  onEdit,
  onDetach,
  onRemove,
  onMoveUp,
  onMoveDown,
  onMoveToStage,
  onDragStart,
  onDragOver,
  onDrop,
  onDragEnd,
}: StageStepCardProps) {
  const { i18n } = useLingui();
  const reducedMotion = usePrefersReducedMotion();
  const { step } = dagStep;
  const isWorkflow = step.type === 'workflow';

  const Icon = isWorkflow
    ? Workflow
    : getStepIcon(details.rawProcessor ?? getStepName(step));
  const iconColor = isWorkflow
    ? 'bg-primary/10 text-primary border-primary/20'
    : getStepBadgeColor(
        details.rawProcessor ?? getStepName(step),
        details.preset?.category ?? undefined,
      );

  const displayName = isWorkflow
    ? workflowInfo
      ? getPipelinePresetName(workflowInfo, i18n)
      : step.name
    : details.preset
      ? getJobPresetName(details.preset, i18n)
      : details.processor
        ? i18n._(PROCESSOR_META[details.processor].label)
        : getStepName(step);

  const summary =
    !isWorkflow && details.rawProcessor
      ? summarizePresetConfig(i18n, details.rawProcessor, details.config)
      : null;
  const ioFlow =
    !isWorkflow && details.rawProcessor
      ? getPresetIoFlow(i18n, details.rawProcessor, details.config)
      : null;

  const otherStages = editableStages.filter((candidate) => candidate !== stage);

  const handleGripKeyDown = (event: KeyboardEvent<HTMLButtonElement>) => {
    if (readOnly) return;
    if (event.key === 'ArrowUp' && !event.altKey && onMoveUp) {
      event.preventDefault();
      onMoveUp();
      return;
    }
    if (event.key === 'ArrowDown' && !event.altKey && onMoveDown) {
      event.preventDefault();
      onMoveDown();
      return;
    }
    if (
      event.altKey &&
      (event.key === 'ArrowLeft' || event.key === 'ArrowRight')
    ) {
      const currentIdx = STAGE_ORDER.indexOf(stage);
      const stepDir = event.key === 'ArrowLeft' ? -1 : 1;
      for (
        let next = currentIdx + stepDir;
        next >= 0 && next < STAGE_ORDER.length;
        next += stepDir
      ) {
        const candidate = STAGE_ORDER[next];
        if (editableStages.includes(candidate)) {
          event.preventDefault();
          onMoveToStage(candidate);
          return;
        }
      }
    }
  };

  return (
    <div className="relative" onDragOver={onDragOver} onDrop={onDrop}>
      {showBeforeLine && (
        <div
          aria-hidden="true"
          className="h-0.5 rounded-full bg-primary mb-1.5 shadow-sm"
        />
      )}
      <motion.div
        layout={!reducedMotion}
        initial={reducedMotion ? false : { opacity: 0, y: 6 }}
        animate={{ opacity: isDragging ? 0.4 : 1, y: 0 }}
        exit={reducedMotion ? { opacity: 0 } : { opacity: 0, scale: 0.96 }}
        transition={{ duration: 0.18 }}
      >
        <div
          draggable={draggable && !readOnly}
          onDragStart={onDragStart}
          onDragEnd={onDragEnd}
          className={cn(
            'group/card rounded-xl border p-3 transition-colors',
            readOnly
              ? 'border-dashed border-border/60 bg-muted/20 opacity-85'
              : destructive
                ? 'border-destructive/30 bg-destructive/[0.03] hover:border-destructive/50 shadow-sm'
                : 'border-border/60 bg-card hover:border-primary/35 shadow-sm',
            draggable && !readOnly && 'cursor-grab active:cursor-grabbing',
          )}
        >
          <div className="flex items-start gap-2.5">
            {!readOnly && draggable && (
              <button
                type="button"
                onKeyDown={handleGripKeyDown}
                aria-label={i18n._(
                  msg`Reorder ${displayName}. Use Up and Down arrows to move within this stage, or Alt+Left and Alt+Right to move between stages.`,
                )}
                className="mt-0.5 p-0.5 -ml-1 rounded text-muted-foreground/50 hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring cursor-grab active:cursor-grabbing shrink-0"
              >
                <GripVertical className="h-4 w-4" />
              </button>
            )}

            <div
              className={cn(
                'h-8 w-8 rounded-lg border flex items-center justify-center shrink-0 mt-0.5',
                iconColor,
              )}
            >
              <Icon className="h-4 w-4" />
            </div>

            <div className="min-w-0 flex-1 space-y-1">
              <div className="flex flex-wrap items-center gap-1.5">
                {readOnly ? (
                  <span className="text-xs font-semibold text-foreground/85 truncate">
                    {displayName}
                  </span>
                ) : (
                  <button
                    type="button"
                    onClick={onEdit}
                    className="text-xs font-semibold text-foreground hover:text-primary text-left truncate transition-colors focus-visible:outline-none focus-visible:underline"
                  >
                    {displayName}
                  </button>
                )}

                {destructive && (
                  <span
                    className="inline-flex items-center gap-0.5 rounded bg-destructive/10 px-1 py-0.5 text-[10px] font-medium text-destructive shrink-0"
                    title={i18n._(msg`Removes local files`)}
                  >
                    <Trash2 className="h-2.5 w-2.5" />
                  </span>
                )}

                {isWorkflow && workflowInfo && (
                  <Badge
                    variant="outline"
                    className="h-4 px-1.5 text-[9px] font-normal"
                  >
                    {t(i18n)`${plural(workflowInfo.dag.steps.length, {
                      one: '# step',
                      other: '# steps',
                    })}`}
                  </Badge>
                )}

                {deleteAfterTransform && (
                  <span
                    className="inline-flex shrink-0"
                    title={i18n._(
                      msg`This Delete step deletes the converted result, not the original recording. Enable "Remove Input on Success" on the transcode step instead.`,
                    )}
                  >
                    <AlertTriangle className="h-3.5 w-3.5 text-destructive" />
                  </span>
                )}

                {stepWarnings.length > 0 && (
                  <span
                    className="inline-flex shrink-0"
                    role="img"
                    aria-label={stepWarnings
                      .map((issue) => issueText(i18n, issue))
                      .join(' ')}
                    title={stepWarnings
                      .map((issue) => issueText(i18n, issue))
                      .join('\n')}
                  >
                    <AlertTriangle className="h-3.5 w-3.5 text-amber-500" />
                  </span>
                )}
              </div>

              {summary && (
                <p
                  className="text-[11px] text-muted-foreground leading-snug line-clamp-1"
                  title={summary}
                >
                  {summary}
                </p>
              )}

              <div className="flex flex-wrap items-center gap-1.5">
                <IoFlowChip flow={ioFlow} />
                <StepFlowBadges step={dagStep} />
                {!draggable &&
                  dagStep.depends_on &&
                  dagStep.depends_on.length > 0 && (
                    <span className="text-[10px] font-mono text-muted-foreground/70 truncate">
                      {i18n._(msg`AFTER: ${dagStep.depends_on.join(', ')}`)}
                    </span>
                  )}
              </div>
            </div>

            {!readOnly && (
              <div className="flex items-center gap-0.5 shrink-0 opacity-100 lg:opacity-0 lg:group-hover/card:opacity-100 lg:group-focus-within/card:opacity-100 transition-opacity">
                <Button
                  type="button"
                  variant="ghost"
                  size="icon"
                  className="h-6 w-6 text-muted-foreground hover:text-foreground"
                  onClick={onEdit}
                  title={i18n._(msg`Configure Step`)}
                  aria-label={i18n._(msg`Configure ${displayName}`)}
                >
                  <Settings className="h-3.5 w-3.5" />
                </Button>
                <DropdownMenu>
                  <DropdownMenuTrigger asChild>
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon"
                      className="h-6 w-6 text-muted-foreground hover:text-foreground"
                      aria-label={i18n._(msg`More actions for ${displayName}`)}
                    >
                      <MoreHorizontal className="h-3.5 w-3.5" />
                    </Button>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="end" className="w-52">
                    {onMoveUp && (
                      <DropdownMenuItem onClick={onMoveUp}>
                        <ArrowUp className="mr-2 h-3.5 w-3.5" />
                        <Trans>Move up</Trans>
                      </DropdownMenuItem>
                    )}
                    {onMoveDown && (
                      <DropdownMenuItem onClick={onMoveDown}>
                        <ArrowDown className="mr-2 h-3.5 w-3.5" />
                        <Trans>Move down</Trans>
                      </DropdownMenuItem>
                    )}
                    {(onMoveUp || onMoveDown) && otherStages.length > 0 && (
                      <DropdownMenuSeparator />
                    )}
                    {otherStages.map((targetStage) => {
                      const fit =
                        details.rawProcessor !== null
                          ? stageFit(
                              findContract(contracts, details.rawProcessor),
                              targetStage,
                            )
                          : null;
                      const mismatch = fit !== null && !fit.fits;
                      return (
                        <DropdownMenuItem
                          key={targetStage}
                          onClick={() => onMoveToStage(targetStage)}
                        >
                          <ArrowRightLeft className="mr-2 h-3.5 w-3.5" />
                          <span className="flex-1 truncate">
                            <Trans>
                              Move to {i18n._(STAGE_LABELS[targetStage])}
                            </Trans>
                          </span>
                          {mismatch && (
                            <AlertTriangle className="ml-1.5 h-3 w-3 text-amber-500 shrink-0" />
                          )}
                        </DropdownMenuItem>
                      );
                    })}
                    {onDetach && (
                      <>
                        <DropdownMenuSeparator />
                        <DropdownMenuItem onClick={onDetach}>
                          <Unlink className="mr-2 h-3.5 w-3.5" />
                          <Trans>Detach (make local copy)</Trans>
                        </DropdownMenuItem>
                      </>
                    )}
                    <DropdownMenuSeparator />
                    <DropdownMenuItem
                      className="text-destructive focus:text-destructive"
                      onClick={onRemove}
                    >
                      <X className="mr-2 h-3.5 w-3.5" />
                      <Trans>Remove Step</Trans>
                    </DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>
              </div>
            )}
          </div>
        </div>
      </motion.div>
      {showAfterLine && (
        <div
          aria-hidden="true"
          className="h-0.5 rounded-full bg-primary mt-1.5 shadow-sm"
        />
      )}
      {index < total - 1 && draggable && (
        <div
          aria-hidden="true"
          className="flex justify-center py-0.5 text-muted-foreground/35"
        >
          <ArrowDown className="h-3 w-3" />
        </div>
      )}
    </div>
  );
}
