import type { DragEvent, ReactNode } from 'react';
import { AnimatePresence } from 'motion/react';
import {
  AlertTriangle,
  ArrowDownToLine,
  ArrowUpRight,
  GitBranch,
  Plus,
  RotateCcw,
  Settings,
  Share2,
} from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import type { I18n } from '@lingui/core';
import type {
  JobPreset,
  PipelinePreset,
  ProcessorContract,
  Stage,
  ValidationIssue,
} from '@/api/schemas';
import { Button } from '@/components/ui/button';
import { Badge } from '@/components/ui/badge';
import { cardSurfaceVariants } from '@/components/ui/card';
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/ui/tooltip';
import { formatPlatformName } from '@/lib/platform';
import { cn } from '@/lib/utils';
import {
  isDestructiveStep,
  resolveStepDetails,
} from '@/components/pipeline/file-simulation';
import {
  STAGE_LABELS,
  STAGE_TITLES,
  type StageFit,
} from '@/components/pipeline/stage-fit';
import { STAGE_VISUALS } from '@/components/pipeline/stage-visuals';
import { findPresetByName } from '@/components/pipeline/workflows/preset-lookup';
import { StageIssueList } from '@/components/pipeline/workflows/stage-issue-list';
import { orderLinearChain } from '@/components/pipeline/workflows/step-operations';
import { StageStepCard } from './pipeline-stage-card';
import {
  navTargetFromSource,
  PipelineSourceLink,
} from './pipeline-scope-strip';
import type {
  EffectiveStagePipeline,
  EffectiveStageSource,
} from './use-effective-pipelines';

export interface DraggingStep {
  stage: Stage;
  stepId: string;
  /** Resolved processor name for live stage-fit feedback, or null for workflows/unknown. */
  processor: string | null;
  /** Compatible stages when dragging a workflow step. */
  workflowStages?: Stage[];
}

export interface DropTarget {
  stage: Stage;
  index: number;
}

export interface StageColumnDragProps {
  active: DraggingStep | null;
  fit: StageFit | null;
  dropTarget: DropTarget | null;
  onStartStep: (step: DraggingStep) => void;
  onOverSlot: (target: DropTarget) => void;
  onLeaveColumn: () => void;
  onDropSlot: (target: DropTarget) => void;
  onEndStep: () => void;
}

const DRAG_MIME = 'application/x-srec-step';

function slotIndexFromPointer(
  event: DragEvent<HTMLDivElement>,
  cardIndex: number,
): number {
  const rect = event.currentTarget.getBoundingClientRect();
  return event.clientY > rect.top + rect.height / 2 ? cardIndex + 1 : cardIndex;
}

function sourceBadgeLabel(i18n: I18n, source: EffectiveStageSource): string {
  switch (source.kind) {
    case 'template_override': {
      const platform = formatPlatformName(source.platformName);
      return source.name
        ? i18n._(msg`From ${source.name} (${platform})`)
        : i18n._(msg`From template (${platform})`);
    }
    case 'template':
      return source.name
        ? i18n._(msg`From template “${source.name}”`)
        : i18n._(msg`From template`);
    case 'platform': {
      const platform = source.name
        ? formatPlatformName(source.name)
        : i18n._(msg`platform`);
      return i18n._(msg`From ${platform}`);
    }
    case 'global':
      return i18n._(msg`From Global settings`);
    default:
      return '';
  }
}

export interface PipelineStageColumnProps {
  stage: Stage;
  effective: EffectiveStagePipeline;
  canEdit: boolean;
  canInherit: boolean;
  isFocused?: boolean;
  dimmed?: boolean;
  readinessBanner?: ReactNode;
  tooltipContent?: ReactNode;
  issues: ValidationIssue[];
  warnedDeleteStepIds: ReadonlySet<string>;
  presets: readonly JobPreset[];
  workflows: readonly PipelinePreset[];
  contracts: readonly ProcessorContract[] | undefined;
  editableStages: readonly Stage[];
  drag: StageColumnDragProps;
  onAddAction: () => void;
  onEditStep: (stepId: string) => void;
  onDetachStep?: (stepId: string) => void;
  onRemoveStep: (stepId: string) => void;
  onReorderStep: (fromIndex: number, toIndex: number) => void;
  onMoveStepToStage: (stepId: string, target: Stage) => void;
  onOverrideInherited: () => void;
  onResetToInherited: () => void;
  onOpenGraph: () => void;
  onAddDependency?: (targetId: string, sourceId: string) => void;
  onPassToNextStage?: (stepId: string) => void;
}

export function PipelineStageColumn({
  stage,
  effective,
  canEdit,
  canInherit,
  isFocused,
  dimmed,
  readinessBanner,
  tooltipContent,
  issues,
  warnedDeleteStepIds,
  presets,
  workflows,
  contracts,
  editableStages,
  drag,
  onAddAction,
  onEditStep,
  onDetachStep,
  onRemoveStep,
  onReorderStep,
  onMoveStepToStage,
  onOverrideInherited,
  onResetToInherited,
  onOpenGraph,
  onAddDependency,
  onPassToNextStage,
}: PipelineStageColumnProps) {
  const { i18n } = useLingui();
  const visual = STAGE_VISUALS[stage];
  const StageIcon = visual.icon;

  const isInheritedView = effective.inherits;
  const displayedRawSteps = isInheritedView
    ? effective.steps
    : effective.ownSteps;
  const linearSteps = orderLinearChain(displayedRawSteps);
  const isLinear = linearSteps !== null;
  const orderedSteps = linearSteps ?? displayedRawSteps;
  const canShowInsertionLines = !isInheritedView && isLinear;

  const isCrossStageDrag = drag.active !== null && drag.active.stage !== stage;
  const isDropColumnActive = drag.dropTarget?.stage === stage;
  const mismatchFit =
    isCrossStageDrag && drag.fit && !drag.fit.fits ? drag.fit : null;
  const crossStageMismatch = mismatchFit !== null;
  const crossStageFits = isCrossStageDrag && !crossStageMismatch;

  const handleColumnDragOver = (event: DragEvent<HTMLDivElement>) => {
    if (!canEdit || !drag.active) return;
    event.preventDefault();
    if (event.dataTransfer) {
      event.dataTransfer.dropEffect = 'move';
    }
    if (
      drag.dropTarget?.stage !== stage ||
      drag.dropTarget.index !== orderedSteps.length
    ) {
      drag.onOverSlot({ stage, index: orderedSteps.length });
    }
  };

  const handleColumnDragLeave = (event: DragEvent<HTMLDivElement>) => {
    if (!event.currentTarget.contains(event.relatedTarget as Node | null)) {
      drag.onLeaveColumn();
    }
  };

  const handleColumnDrop = (event: DragEvent<HTMLDivElement>) => {
    if (!canEdit) return;
    event.preventDefault();
    const index =
      canShowInsertionLines && drag.dropTarget?.stage === stage
        ? drag.dropTarget.index
        : orderedSteps.length;
    drag.onDropSlot({ stage, index });
  };

  const inheritedFrom =
    isInheritedView && effective.steps.length > 0
      ? sourceBadgeLabel(i18n, effective.source)
      : '';
  const inheritedTarget =
    isInheritedView && effective.steps.length > 0
      ? navTargetFromSource(effective.source, stage)
      : null;

  return (
    <section
      aria-label={i18n._(STAGE_TITLES[stage])}
      onDragOver={handleColumnDragOver}
      onDragLeave={handleColumnDragLeave}
      onDrop={handleColumnDrop}
      className={cn(
        cardSurfaceVariants(),
        'flex flex-col min-w-0',
        isFocused && 'border-primary/50 ring-2 ring-primary/15',
        dimmed && 'opacity-75',
        isCrossStageDrag &&
          canEdit &&
          crossStageFits &&
          'border-dashed border-emerald-500/70 bg-emerald-500/[0.04]',
        isCrossStageDrag &&
          canEdit &&
          crossStageMismatch &&
          'border-dashed border-amber-500/70 bg-amber-500/[0.05]',
        isDropColumnActive &&
          isCrossStageDrag &&
          canEdit &&
          (crossStageMismatch
            ? 'ring-2 ring-amber-500/30'
            : 'ring-2 ring-emerald-500/30'),
      )}
    >
      {/* Column Header */}
      <div className="p-4 border-b border-border/40 space-y-2">
        <div className="flex items-start justify-between gap-2">
          <div className="flex items-center gap-2 min-w-0">
            <span
              className={cn(
                'inline-flex h-6 w-6 items-center justify-center rounded-lg border text-xs font-bold shrink-0',
                visual.badgeClass,
              )}
            >
              {visual.number}
            </span>
            <div className="min-w-0">
              <div className="flex items-center gap-1.5">
                {tooltipContent ? (
                  <Tooltip>
                    <TooltipTrigger asChild>
                      <h4 className="text-sm font-semibold tracking-tight text-foreground truncate cursor-help">
                        {i18n._(STAGE_LABELS[stage])}
                      </h4>
                    </TooltipTrigger>
                    <TooltipContent className="p-0 border-border/50 shadow-xl bg-background/95 backdrop-blur-md overflow-hidden">
                      {tooltipContent}
                    </TooltipContent>
                  </Tooltip>
                ) : (
                  <h4 className="text-sm font-semibold tracking-tight text-foreground truncate">
                    {i18n._(STAGE_LABELS[stage])}
                  </h4>
                )}
                {dimmed && (
                  <AlertTriangle className="h-3.5 w-3.5 text-amber-500 shrink-0" />
                )}
              </div>
              <p className="text-[11px] text-muted-foreground flex items-center gap-1">
                <StageIcon className="h-3 w-3 opacity-60 shrink-0" />
                <span className="truncate">{i18n._(visual.arrivesLabel)}</span>
              </p>
            </div>
          </div>

          {canEdit && (
            <Button
              type="button"
              variant="ghost"
              size="sm"
              onClick={onOpenGraph}
              className="h-7 px-2 text-[11px] text-muted-foreground hover:text-foreground gap-1 shrink-0"
              title={i18n._(msg`Open step and graph editor for this stage`)}
            >
              <Share2 className="h-3 w-3" />
              <Trans>Graph</Trans>
            </Button>
          )}
        </div>

        {/* Inheritance source strip */}
        {canInherit && canEdit && (
          <div className="flex flex-wrap items-center justify-between gap-1.5 text-[11px]">
            {isInheritedView ? (
              effective.loading ? (
                <span className="text-muted-foreground/70">
                  <Trans>Checking inherited steps…</Trans>
                </span>
              ) : inheritedFrom ? (
                <>
                  {inheritedTarget ? (
                    <PipelineSourceLink
                      target={inheritedTarget}
                      title={i18n._(msg`${inheritedFrom} — open to edit`)}
                      className="group/src inline-flex items-center gap-1 rounded-md border border-transparent bg-secondary text-secondary-foreground hover:bg-secondary/80 hover:border-border/60 h-5 px-2 text-[10px] font-normal max-w-full transition-colors"
                    >
                      <span className="truncate">{inheritedFrom}</span>
                      <ArrowUpRight className="h-2.5 w-2.5 shrink-0 opacity-60 group-hover/src:opacity-100" />
                    </PipelineSourceLink>
                  ) : (
                    <Badge
                      variant="secondary"
                      className="h-5 px-2 text-[10px] font-normal max-w-full justify-start"
                      title={inheritedFrom}
                    >
                      <span className="truncate">{inheritedFrom}</span>
                    </Badge>
                  )}
                  <Button
                    type="button"
                    variant="link"
                    size="sm"
                    onClick={onOverrideInherited}
                    className="h-auto p-0 text-[11px] font-medium"
                  >
                    <Trans>Override here</Trans>
                  </Button>
                </>
              ) : effective.unknownParent ? (
                <span className="text-muted-foreground/70">
                  <Trans>Inherits from platform or global</Trans>
                </span>
              ) : (
                <span className="text-muted-foreground/70">
                  <Trans>Inherits (none configured)</Trans>
                </span>
              )
            ) : (
              <>
                <Badge
                  variant="outline"
                  className={cn(
                    'h-5 px-2 text-[10px] font-medium',
                    effective.ownSteps.length > 0
                      ? 'border-primary/30 text-primary bg-primary/5'
                      : 'border-amber-500/30 text-amber-700 dark:text-amber-300 bg-amber-500/5',
                  )}
                >
                  {effective.ownSteps.length > 0 ? (
                    <Trans>Custom here</Trans>
                  ) : (
                    <Trans>Disabled here</Trans>
                  )}
                </Badge>
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  onClick={onResetToInherited}
                  className="h-5 px-1.5 text-[11px] text-muted-foreground hover:text-foreground gap-1"
                >
                  <RotateCcw className="h-2.5 w-2.5" />
                  <Trans>Inherit</Trans>
                </Button>
              </>
            )}
          </div>
        )}
      </div>

      {/* Column Body */}
      <div className="flex-1 p-3.5 space-y-3 flex flex-col">
        {readinessBanner}

        {isCrossStageDrag && canEdit && (
          <div
            className={cn(
              'rounded-lg border px-2.5 py-1.5 text-[11px] flex items-center gap-1.5',
              crossStageMismatch
                ? 'border-amber-500/30 bg-amber-500/10 text-amber-700 dark:text-amber-300'
                : 'border-emerald-500/30 bg-emerald-500/10 text-emerald-700 dark:text-emerald-300',
            )}
          >
            {mismatchFit ? (
              <>
                <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                <span>
                  {mismatchFit.suggested ? (
                    <Trans>
                      Fits {i18n._(STAGE_LABELS[mismatchFit.suggested])} better
                      — drop to move anyway
                    </Trans>
                  ) : (
                    <Trans>Does not fit this stage — drop to move anyway</Trans>
                  )}
                </span>
              </>
            ) : (
              <>
                <ArrowDownToLine className="h-3.5 w-3.5 shrink-0" />
                <span>
                  {isInheritedView && effective.steps.length > 0 ? (
                    <Trans>
                      Drop here to replace inherited steps with this action
                    </Trans>
                  ) : !isLinear && orderedSteps.length > 0 ? (
                    <Trans>Drop here to add as a new root step</Trans>
                  ) : (
                    <Trans>Drop here to move to this stage</Trans>
                  )}
                </span>
              </>
            )}
          </div>
        )}

        {issues.length > 0 && (
          <StageIssueList
            issues={issues}
            stage={isInheritedView ? undefined : stage}
            steps={effective.steps}
            presets={presets}
            workflows={workflows}
            onAddDependency={isInheritedView ? undefined : onAddDependency}
            onPassToNextStage={isInheritedView ? undefined : onPassToNextStage}
          />
        )}

        {!isLinear && orderedSteps.length > 0 && (
          <div className="flex items-center justify-between gap-2 rounded-lg border border-border/50 bg-muted/30 px-2.5 py-1.5 text-[11px] text-muted-foreground">
            <span className="inline-flex items-center gap-1.5">
              <GitBranch className="h-3.5 w-3.5 shrink-0 text-primary/70" />
              <Trans>Branching flow</Trans>
            </span>
            {canEdit && (
              <Button
                type="button"
                variant="link"
                size="sm"
                onClick={onOpenGraph}
                className="h-auto p-0 text-[11px]"
              >
                <Trans>Edit in Graph</Trans>
              </Button>
            )}
          </div>
        )}

        {!canEdit ? (
          <div className="flex-1 flex items-center justify-center rounded-xl border border-dashed border-border/50 p-4 text-center text-xs text-muted-foreground">
            <Trans>Not available for this configuration.</Trans>
          </div>
        ) : orderedSteps.length > 0 ? (
          <div className="space-y-1 flex-1">
            <AnimatePresence initial={false}>
              {orderedSteps.map((dagStep, index) => {
                const stepWarnings = issues.filter(
                  (issue) =>
                    issue.step_id === dagStep.id &&
                    issue.severity === 'warning',
                );
                const details = resolveStepDetails(dagStep.step, presets);
                const workflowInfo =
                  dagStep.step.type === 'workflow'
                    ? (findPresetByName(workflows, dagStep.step.name) ?? null)
                    : null;
                const destructive = isDestructiveStep(
                  dagStep.step,
                  presets,
                  workflows,
                );

                const isSameColumnDrag = drag.active?.stage === stage;
                const draggingIndex = isSameColumnDrag
                  ? orderedSteps.findIndex((s) => s.id === drag.active!.stepId)
                  : -1;
                const showBefore =
                  canShowInsertionLines &&
                  isDropColumnActive &&
                  drag.dropTarget?.index === index &&
                  (!isSameColumnDrag ||
                    (draggingIndex !== index && draggingIndex !== index - 1));
                const showAfter =
                  canShowInsertionLines &&
                  isDropColumnActive &&
                  index === orderedSteps.length - 1 &&
                  drag.dropTarget?.index === orderedSteps.length &&
                  (!isSameColumnDrag || draggingIndex !== index);

                return (
                  <StageStepCard
                    key={dagStep.id}
                    stage={stage}
                    dagStep={dagStep}
                    details={details}
                    workflowInfo={workflowInfo}
                    destructive={destructive}
                    index={index}
                    total={orderedSteps.length}
                    readOnly={isInheritedView}
                    draggable={canShowInsertionLines}
                    isDragging={
                      drag.active?.stage === stage &&
                      drag.active.stepId === dagStep.id
                    }
                    contracts={contracts}
                    editableStages={editableStages}
                    stepWarnings={stepWarnings}
                    deleteAfterTransform={warnedDeleteStepIds.has(dagStep.id)}
                    showBeforeLine={showBefore}
                    showAfterLine={showAfter}
                    onEdit={() => onEditStep(dagStep.id)}
                    onDetach={
                      !isInheritedView &&
                      dagStep.step.type === 'workflow' &&
                      onDetachStep
                        ? () => onDetachStep(dagStep.id)
                        : undefined
                    }
                    onRemove={() => onRemoveStep(dagStep.id)}
                    onMoveUp={
                      canShowInsertionLines && index > 0
                        ? () => onReorderStep(index, index - 1)
                        : undefined
                    }
                    onMoveDown={
                      canShowInsertionLines && index < orderedSteps.length - 1
                        ? () => onReorderStep(index, index + 1)
                        : undefined
                    }
                    onMoveToStage={(target) =>
                      onMoveStepToStage(dagStep.id, target)
                    }
                    onDragStart={(event) => {
                      if (!canShowInsertionLines) return;
                      try {
                        event.dataTransfer?.setData(
                          DRAG_MIME,
                          JSON.stringify({ stage, stepId: dagStep.id }),
                        );
                        if (event.dataTransfer) {
                          event.dataTransfer.effectAllowed = 'move';
                        }
                      } catch {
                        // Some test environments expose a stub DataTransfer.
                      }
                      drag.onStartStep({
                        stage,
                        stepId: dagStep.id,
                        processor: details.rawProcessor,
                        workflowStages: workflowInfo?.compatible_stages,
                      });
                    }}
                    onDragOver={(event) => {
                      if (!canEdit || !drag.active || !canShowInsertionLines)
                        return;
                      event.preventDefault();
                      event.stopPropagation();
                      if (event.dataTransfer) {
                        event.dataTransfer.dropEffect = 'move';
                      }
                      const targetIndex = slotIndexFromPointer(event, index);
                      if (
                        drag.dropTarget?.stage !== stage ||
                        drag.dropTarget.index !== targetIndex
                      ) {
                        drag.onOverSlot({ stage, index: targetIndex });
                      }
                    }}
                    onDrop={(event) => {
                      if (!canEdit || !drag.active || !canShowInsertionLines)
                        return;
                      event.preventDefault();
                      event.stopPropagation();
                      drag.onDropSlot({
                        stage,
                        index: slotIndexFromPointer(event, index),
                      });
                    }}
                    onDragEnd={drag.onEndStep}
                  />
                );
              })}
            </AnimatePresence>
          </div>
        ) : (
          <div className="flex-1 min-h-[104px] flex flex-col items-center justify-center rounded-xl border border-dashed border-border/50 bg-muted/10 p-4 text-center">
            <p className="text-xs text-muted-foreground/80">
              <Trans>No actions in this stage</Trans>
            </p>
          </div>
        )}
      </div>

      {/* Column Footer */}
      {canEdit && (
        <div className="p-3 pt-0">
          {isInheritedView && effective.steps.length > 0 ? (
            <Button
              type="button"
              variant="outline"
              size="sm"
              onClick={onOverrideInherited}
              className="w-full gap-1.5 text-xs border-dashed"
            >
              <Settings className="h-3.5 w-3.5" />
              <Trans>Override to customise</Trans>
            </Button>
          ) : (
            <Button
              type="button"
              variant="outline"
              size="sm"
              onClick={onAddAction}
              className="w-full gap-1.5 text-xs border-dashed hover:border-primary/40 hover:bg-primary/5"
            >
              <Plus className="h-3.5 w-3.5" />
              <Trans>Add action</Trans>
            </Button>
          )}
        </div>
      )}
    </section>
  );
}
