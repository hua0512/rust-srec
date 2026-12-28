import { useMemo } from 'react';
import { AnimatePresence, motion } from 'motion/react';
import {
  ArrowRightLeft,
  FastForward,
  GitBranchPlus,
  Info,
  TriangleAlert,
} from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import type {
  DagStepDefinition,
  JobPreset,
  PipelinePreset,
  Stage,
  ValidationIssue,
} from '@/api/schemas';
import { STAGE_TITLES } from '@/components/pipeline/stage-fit';
import { getPipelineStepDisplayName } from '@/components/pipeline/preset-summary';
import { Button } from '@/components/ui/button';
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/ui/tooltip';
import { usePrefersReducedMotion } from '@/hooks/use-prefers-reduced-motion';
import { cn } from '@/lib/utils';
import { computeDagFileFlow, handsOnVideo } from './flow-editor/file-flow';
import { issueText } from './issue-text';
import { useReferencedPresets, useReferencedWorkflows } from './preset-lookup';
import { useStageActions } from './stage-actions-context';

const STAGE_ISSUES_LABEL = msg`Post-processing warnings`;

function moveButton(onClick: () => void) {
  return (
    <Button
      type="button"
      size="sm"
      variant="outline"
      className="h-7 gap-1.5 text-xs"
      onClick={onClick}
    >
      <ArrowRightLeft className="h-3 w-3" />
      <Trans>Move there</Trans>
    </Button>
  );
}

/**
 * The validation issues of one stage's steps, above its step list. Warnings never block saving;
 * a step that fits another stage better offers **Move there**, an upload step that only
 * receives derivatives offers **Also send …** to wire the nearest video ancestor directly, and a
 * step whose video stays behind offers to send it to the next stage. An
 * embedded workflow is reported as a whole although only some of its steps may not fit, so it is
 * not offered the move.
 */
export function StageIssueList({
  issues,
  stage,
  steps,
  presets: providedPresets,
  workflows: providedWorkflows,
  onAddDependency,
  onPassToNextStage,
}: {
  issues: ValidationIssue[];
  stage?: Stage;
  steps: DagStepDefinition[];
  presets?: readonly JobPreset[];
  workflows?: readonly PipelinePreset[];
  onAddDependency?: (targetId: string, sourceId: string) => void;
  onPassToNextStage?: (stepId: string) => void;
}) {
  const { i18n } = useLingui();
  const stageActions = useStageActions();
  const reducedMotion = usePrefersReducedMotion();
  // Missing tools concern the whole stage, so the stage's readiness banner lists them instead;
  // the step rows still mark each step that needs one.
  const listed = issues.filter((issue) => issue.code !== 'tool_not_found');

  const needsVideoFixLookup = listed.some(
    ({ code }) =>
      (code === 'upload_receives_derivative_only' && onAddDependency) ||
      (code === 'video_not_handed_on' && onPassToNextStage),
  );
  const lookedUpWorkflows = useReferencedWorkflows(
    steps,
    needsVideoFixLookup && !providedWorkflows,
  );
  const resolvedWorkflows = providedWorkflows ?? lookedUpWorkflows;
  const lookupSteps = useMemo(
    () => [
      ...steps,
      ...resolvedWorkflows.flatMap((workflow) => workflow.dag.steps),
    ],
    [resolvedWorkflows, steps],
  );
  const lookedUpPresets = useReferencedPresets(
    lookupSteps,
    needsVideoFixLookup && !providedPresets,
  );
  const resolvedPresets = providedPresets ?? lookedUpPresets.presets;

  const fileFlow = useMemo(
    () =>
      needsVideoFixLookup
        ? computeDagFileFlow({
            steps,
            stage,
            presets: resolvedPresets,
            workflows: resolvedWorkflows,
          })
        : null,
    [needsVideoFixLookup, resolvedPresets, resolvedWorkflows, stage, steps],
  );

  const stepById = useMemo(
    () => new Map(steps.map((step) => [step.id, step])),
    [steps],
  );

  if (listed.length === 0) return null;

  const warnings = listed.filter((issue) => issue.severity === 'warning');
  const infos = listed.filter((issue) => issue.severity !== 'warning');

  const renderIssueRow = (issue: ValidationIssue) => {
    const warning = issue.severity === 'warning';
    const Icon = warning ? TriangleAlert : Info;
    const target = issue.params?.suggested_stage;
    const stepId = issue.step_id;
    const dagStep = stepId ? stepById.get(stepId) : undefined;
    const isWorkflow = dagStep?.step.type === 'workflow';
    const stepLabel = dagStep
      ? getPipelineStepDisplayName(
          dagStep.step,
          i18n,
          resolvedPresets,
          resolvedWorkflows,
        )
      : stepId;
    const move =
      stage &&
      issue.code === 'stage_mismatch' &&
      stepId &&
      !isWorkflow &&
      target &&
      target !== stage &&
      stageActions?.canEdit(target)
        ? () => stageActions.moveStep(stage, stepId, target)
        : null;
    const replacesInherited =
      move !== null && target ? stageActions?.inherits(target) : false;
    const targetTitle = target ? i18n._(STAGE_TITLES[target]) : '';
    const videoFixSource =
      issue.code === 'upload_receives_derivative_only' &&
      stepId &&
      onAddDependency
        ? fileFlow?.byStepId.get(stepId)?.videoFixSource
        : undefined;
    const passOn =
      issue.code === 'video_not_handed_on' &&
      stepId &&
      onPassToNextStage &&
      handsOnVideo(fileFlow?.byStepId.get(stepId))
        ? () => onPassToNextStage(stepId)
        : undefined;
    return (
      <motion.li
        key={`${issue.code}:${issue.step_id ?? ''}:${issue.message}`}
        initial={reducedMotion ? false : { opacity: 0, y: -4 }}
        animate={{ opacity: 1, y: 0 }}
        exit={reducedMotion ? { opacity: 0 } : { opacity: 0, y: -4 }}
        transition={{ duration: 0.18 }}
        className={cn(
          'flex flex-wrap items-center gap-x-2 gap-y-1 text-xs',
          warning
            ? 'text-amber-800 dark:text-amber-300'
            : 'text-muted-foreground',
        )}
      >
        <div className="flex items-start gap-2 min-w-[160px] flex-1">
          <Icon
            className={cn(
              'h-3.5 w-3.5 shrink-0 mt-0.5',
              warning ? 'text-amber-600 dark:text-amber-400' : 'opacity-70',
            )}
          />
          <span className="min-w-0 flex-1 leading-snug">
            {stepLabel && (
              <span
                className={cn(
                  'font-medium mr-1.5',
                  warning
                    ? 'text-amber-900 dark:text-amber-200'
                    : 'text-foreground/80',
                )}
                title={stepId ?? undefined}
              >
                {stepLabel}
              </span>
            )}
            {issueText(i18n, issue)}
          </span>
        </div>
        {videoFixSource && stepId && onAddDependency && (
          <Button
            type="button"
            size="sm"
            variant="outline"
            className="h-7 gap-1.5 text-xs bg-background/80 border-amber-500/40 hover:bg-background text-foreground"
            onClick={() => onAddDependency(stepId, videoFixSource.stepId)}
          >
            <GitBranchPlus className="h-3 w-3" />
            {videoFixSource.format ? (
              <Trans>Also send {videoFixSource.format}</Trans>
            ) : (
              <Trans>Also send video</Trans>
            )}
          </Button>
        )}
        {passOn && (
          <Button
            type="button"
            size="sm"
            variant="outline"
            className="h-7 gap-1.5 text-xs"
            onClick={passOn}
          >
            <FastForward className="h-3 w-3" />
            <Trans>Also send to next stage</Trans>
          </Button>
        )}
        {move &&
          (replacesInherited ? (
            <Tooltip>
              <TooltipTrigger asChild>{moveButton(move)}</TooltipTrigger>
              <TooltipContent className="max-w-xs">
                <Trans>
                  “{targetTitle}” has no steps of its own here. Moving this step
                  there makes it use its own steps instead of inheriting.
                </Trans>
              </TooltipContent>
            </Tooltip>
          ) : (
            moveButton(move)
          ))}
      </motion.li>
    );
  };

  return (
    <div className="space-y-1.5">
      {warnings.length > 0 && (
        <ul
          className="space-y-1.5 rounded-xl border border-amber-500/30 bg-amber-500/[0.07] p-2.5"
          aria-label={i18n._(STAGE_ISSUES_LABEL)}
        >
          <AnimatePresence initial={false}>
            {warnings.map(renderIssueRow)}
          </AnimatePresence>
        </ul>
      )}
      {infos.length > 0 && (
        <ul
          className="space-y-1 rounded-xl border border-border/50 bg-muted/30 px-2.5 py-2"
          aria-label={
            warnings.length === 0 ? i18n._(STAGE_ISSUES_LABEL) : undefined
          }
        >
          <AnimatePresence initial={false}>
            {infos.map(renderIssueRow)}
          </AnimatePresence>
        </ul>
      )}
    </div>
  );
}
