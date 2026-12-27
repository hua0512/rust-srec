import { Handle, Position, NodeProps, type Node } from '@xyflow/react';
import { cn } from '@/lib/utils';
import type { DagStepDefinition, Stage, ValidationIssue } from '@/api/schemas';
import {
  Settings2,
  Trash2,
  Database,
  Zap,
  Box,
  AlertTriangle,
  Replace,
  ArrowRightLeft,
  FastForward,
  GitBranchPlus,
} from 'lucide-react';
import { Button } from '@/components/ui/button';

import { GlassNode } from '../../graph-shared';
import { useLingui } from '@lingui/react';
import { getPipelineStepDisplayName } from '@/components/pipeline/preset-summary';
import { STAGE_LABELS } from '@/components/pipeline/stage-fit';
import { issueText } from '../issue-text';
import { StepFlowBadges } from '../step-flow-badges';
import type { VideoFixSource } from './file-flow';
import { msg } from '@lingui/core/macro';
import { Trans } from '@lingui/react/macro';

type StepNodeData = {
  dagStep: DagStepDefinition;
  id: string;
  displayName?: string;
  summary?: string | null;
  onEdit?: (id: string) => void;
  onRemove?: (id: string) => void;
  onReplace?: (id: string) => void;
  hasDeleteWarning?: boolean;
  isDestructive?: boolean;
  issues?: ValidationIssue[];
  stage?: Stage;
  videoFixSource?: VideoFixSource;
  onAddDependency?: (targetId: string, sourceId: string) => void;
  /** Set when sending the step's files on would send a video. */
  onPassToNextStage?: (stepId: string) => void;
  canMoveToStage?: (target: Stage) => boolean;
  onMoveToStage?: (stepId: string, target: Stage) => void;
};

export type StepNode = Node<StepNodeData, 'stepNode'>;

export function StepNode({ data }: NodeProps<StepNode>) {
  const { i18n } = useLingui();
  const {
    dagStep,
    id,
    displayName,
    summary,
    onEdit,
    onRemove,
    onReplace,
    hasDeleteWarning,
    isDestructive,
    issues,
    stage,
    videoFixSource,
    onAddDependency,
    onPassToNextStage,
    canMoveToStage,
    onMoveToStage,
  } = data;
  const { step } = dagStep;

  const isPreset = step.type === 'preset';
  const isWorkflow = step.type === 'workflow';

  const Icon = isPreset ? Database : isWorkflow ? Zap : Box;
  const colorClass = isPreset
    ? 'text-blue-500'
    : isWorkflow
      ? 'text-purple-500'
      : 'text-emerald-500';
  const bgClass = isPreset
    ? 'bg-blue-500/10'
    : isWorkflow
      ? 'bg-purple-500/10'
      : 'bg-emerald-500/10';

  const warnings = (issues ?? []).filter(
    (issue) => issue.severity === 'warning',
  );
  const title = displayName ?? getPipelineStepDisplayName(step, i18n);

  return (
    <GlassNode
      bg={bgClass}
      className={cn(
        'w-[228px]',
        isDestructive && 'border-destructive/45 hover:border-destructive/70',
      )}
    >
      {/* Input Handle */}
      <Handle
        type="target"
        position={Position.Left}
        className={cn(
          '!w-2.5 !h-2.5 !border-2 !border-background !-left-1.5 shadow-lg',
          isDestructive ? '!bg-destructive' : '!bg-primary',
        )}
      />

      <div className="flex items-start justify-between mb-3 relative z-10">
        <div className="flex items-center gap-2">
          <div
            className={cn(
              'p-2.5 rounded-xl transition-all duration-500 group-hover:scale-110 group-hover:rotate-3 shadow-inner ring-1 ring-white/5',
              bgClass,
            )}
          >
            <Icon className={cn('h-4 w-4', colorClass)} />
          </div>
          {isDestructive && (
            <span
              className="inline-flex items-center justify-center h-6 w-6 rounded-lg bg-destructive/15 text-destructive ring-1 ring-destructive/25"
              title={i18n._(msg`Removes or moves local files on success`)}
              aria-label={i18n._(msg`Removes or moves local files on success`)}
            >
              <Trash2 className="h-3.5 w-3.5" />
            </span>
          )}
          {hasDeleteWarning && (
            <span
              className="inline-flex"
              title={i18n._(
                msg`This Delete step deletes the converted result, not the original recording. Enable "Remove Input on Success" on the transcode step instead.`,
              )}
            >
              <AlertTriangle className="h-4 w-4 text-destructive" />
            </span>
          )}
        </div>
        <div className="flex gap-1 opacity-100 md:opacity-0 md:group-hover:opacity-100 md:group-focus-within:opacity-100 transition-opacity">
          {onReplace && (
            <Button
              type="button"
              variant="ghost"
              size="icon"
              className="nodrag nopan h-7 w-7 hover:bg-muted/50 text-foreground/70 hover:text-foreground"
              onClick={(e) => {
                e.stopPropagation();
                onReplace(id);
              }}
              title={i18n._(msg`Replace Step`)}
              aria-label={i18n._(msg`Replace Step`)}
            >
              <Replace className="h-3.5 w-3.5" />
            </Button>
          )}
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="nodrag nopan h-7 w-7 hover:bg-muted/50 text-foreground/70 hover:text-foreground"
            onClick={(e) => {
              e.stopPropagation();
              onEdit?.(id);
            }}
            title={i18n._(msg`Configure Step`)}
            aria-label={i18n._(msg`Configure Step`)}
          >
            <Settings2 className="h-3.5 w-3.5" />
          </Button>
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="nodrag nopan h-7 w-7 hover:bg-red-500/20 text-red-500/50 hover:text-red-500"
            onClick={(e) => {
              e.stopPropagation();
              onRemove?.(id);
            }}
            title={i18n._(msg`Remove Step`)}
            aria-label={i18n._(msg`Remove Step`)}
          >
            <Trash2 className="h-3.5 w-3.5" />
          </Button>
        </div>
      </div>

      <div className="space-y-1 relative z-10">
        <h4
          className="text-[13.5px] font-semibold text-foreground truncate tracking-tight leading-snug"
          title={title}
        >
          {title}
        </h4>
        {summary && (
          <p
            className="text-[11px] text-muted-foreground truncate leading-snug"
            title={summary}
          >
            {summary}
          </p>
        )}
        <div className="flex flex-wrap gap-1 empty:hidden">
          <StepFlowBadges step={dagStep} />
        </div>
        <div className="flex items-center justify-between pt-0.5">
          <span className="text-[9.5px] font-mono text-muted-foreground/55 group-hover:text-muted-foreground transition-colors">
            #{id.slice(0, 8)}
          </span>
          <span
            className={cn(
              'text-[9px] font-bold uppercase tracking-[0.12em]',
              colorClass,
            )}
          >
            {step.type === 'inline'
              ? i18n._(msg`inline`)
              : step.type === 'preset'
                ? i18n._(msg`preset`)
                : step.type === 'workflow'
                  ? i18n._(msg`workflow`)
                  : (step as { type: string }).type}
          </span>
        </div>
      </div>

      {warnings.length > 0 && (
        <StepNodeWarnings
          stepId={id}
          warnings={warnings}
          isWorkflow={isWorkflow}
          stage={stage}
          videoFixSource={videoFixSource}
          onAddDependency={onAddDependency}
          onPassToNextStage={onPassToNextStage}
          canMoveToStage={canMoveToStage}
          onMoveToStage={onMoveToStage}
        />
      )}

      {/* Output Handle */}
      <Handle
        type="source"
        position={Position.Right}
        className="!w-2.5 !h-2.5 !bg-primary !border-2 !border-background !-right-1.5 shadow-lg"
      />
    </GlassNode>
  );
}

function StepNodeWarnings({
  stepId,
  warnings,
  isWorkflow,
  stage,
  videoFixSource,
  onAddDependency,
  onPassToNextStage,
  canMoveToStage,
  onMoveToStage,
}: {
  stepId: string;
  warnings: readonly ValidationIssue[];
  isWorkflow: boolean;
  stage?: Stage;
  videoFixSource?: VideoFixSource;
  onAddDependency?: (targetId: string, sourceId: string) => void;
  onPassToNextStage?: (stepId: string) => void;
  canMoveToStage?: (target: Stage) => boolean;
  onMoveToStage?: (stepId: string, target: Stage) => void;
}) {
  const { i18n } = useLingui();
  return (
    <div className="mt-3 pt-2.5 border-t border-amber-500/20 space-y-2 relative z-10">
      {warnings.map((issue) => {
        const suggestedStage = issue.params?.suggested_stage;
        const canMove =
          issue.code === 'stage_mismatch' &&
          !isWorkflow &&
          stage &&
          suggestedStage &&
          suggestedStage !== stage &&
          onMoveToStage &&
          (!canMoveToStage || canMoveToStage(suggestedStage));
        const canFixVideo =
          issue.code === 'upload_receives_derivative_only' &&
          videoFixSource &&
          onAddDependency;

        return (
          <div
            key={`${issue.code}:${issue.message}`}
            className="rounded-lg bg-amber-500/10 border border-amber-500/25 px-2.5 py-1.5 space-y-1.5 text-[11px] text-amber-700 dark:text-amber-300"
          >
            <div className="flex items-start gap-1.5 leading-snug">
              <AlertTriangle className="h-3.5 w-3.5 shrink-0 mt-0.5" />
              <span className="min-w-0 break-words">
                {issueText(i18n, issue)}
              </span>
            </div>
            {canFixVideo && (
              <Button
                type="button"
                size="sm"
                variant="outline"
                className="nodrag nopan h-6 px-2 text-[11px] gap-1 bg-background/80 border-amber-500/40 hover:bg-background text-foreground"
                onClick={(e) => {
                  e.stopPropagation();
                  onAddDependency(stepId, videoFixSource.stepId);
                }}
              >
                <GitBranchPlus className="h-3 w-3" />
                {videoFixSource.format ? (
                  <Trans>Also send {videoFixSource.format}</Trans>
                ) : (
                  <Trans>Also send video</Trans>
                )}
              </Button>
            )}
            {issue.code === 'video_not_handed_on' && onPassToNextStage && (
              <Button
                type="button"
                size="sm"
                variant="outline"
                className="nodrag nopan h-6 px-2 text-[11px] gap-1 bg-background/80 border-amber-500/40 hover:bg-background text-foreground"
                onClick={(e) => {
                  e.stopPropagation();
                  onPassToNextStage(stepId);
                }}
              >
                <FastForward className="h-3 w-3" />
                <Trans>Also send to next stage</Trans>
              </Button>
            )}
            {canMove && suggestedStage && (
              <Button
                type="button"
                size="sm"
                variant="outline"
                className="nodrag nopan h-6 px-2 text-[11px] gap-1 bg-background/80 border-amber-500/40 hover:bg-background text-foreground"
                onClick={(e) => {
                  e.stopPropagation();
                  onMoveToStage(stepId, suggestedStage);
                }}
              >
                <ArrowRightLeft className="h-3 w-3" />
                <Trans>Move to {i18n._(STAGE_LABELS[suggestedStage])}</Trans>
              </Button>
            )}
          </div>
        );
      })}
    </div>
  );
}
