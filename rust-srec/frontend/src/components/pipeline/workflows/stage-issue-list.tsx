import { AnimatePresence, motion } from 'motion/react';
import { ArrowRightLeft, Info, TriangleAlert } from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import type { DagStepDefinition, Stage, ValidationIssue } from '@/api/schemas';
import { STAGE_TITLES } from '@/components/pipeline/stage-fit';
import { Button } from '@/components/ui/button';
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/ui/tooltip';
import { usePrefersReducedMotion } from '@/hooks/use-prefers-reduced-motion';
import { cn } from '@/lib/utils';
import { issueText } from './issue-text';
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
 * a step that fits another stage better offers **Move there**, which only edits the form. An
 * embedded workflow is reported as a whole although only some of its steps may not fit, so it is
 * not offered the move.
 */
export function StageIssueList({
  issues,
  stage,
  steps,
}: {
  issues: ValidationIssue[];
  stage?: Stage;
  steps: DagStepDefinition[];
}) {
  const { i18n } = useLingui();
  const stageActions = useStageActions();
  const reducedMotion = usePrefersReducedMotion();
  // Missing tools concern the whole stage, so the stage's readiness banner lists them instead;
  // the step rows still mark each step that needs one.
  const listed = issues.filter((issue) => issue.code !== 'tool_not_found');
  if (listed.length === 0) return null;

  const ordered = [
    ...listed.filter((issue) => issue.severity === 'warning'),
    ...listed.filter((issue) => issue.severity !== 'warning'),
  ];

  return (
    <ul
      className="space-y-1.5 rounded-xl border border-amber-500/20 bg-amber-500/5 p-2.5"
      aria-label={i18n._(STAGE_ISSUES_LABEL)}
    >
      <AnimatePresence initial={false}>
        {ordered.map((issue) => {
          const warning = issue.severity === 'warning';
          const Icon = warning ? TriangleAlert : Info;
          const target = issue.params?.suggested_stage;
          const stepId = issue.step_id;
          const isWorkflow =
            steps.find((step) => step.id === stepId)?.step.type === 'workflow';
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
                  ? 'text-amber-700 dark:text-amber-400'
                  : 'text-muted-foreground',
              )}
            >
              <Icon className="h-3.5 w-3.5 shrink-0" />
              {issue.step_id && (
                <span className="font-mono text-[11px] opacity-80">
                  {issue.step_id}
                </span>
              )}
              <span className="min-w-0 flex-1">{issueText(i18n, issue)}</span>
              {move &&
                (replacesInherited ? (
                  <Tooltip>
                    <TooltipTrigger asChild>{moveButton(move)}</TooltipTrigger>
                    <TooltipContent className="max-w-xs">
                      <Trans>
                        “{targetTitle}” has no steps of its own here. Moving
                        this step there makes it use its own steps instead of
                        inheriting.
                      </Trans>
                    </TooltipContent>
                  </Tooltip>
                ) : (
                  moveButton(move)
                ))}
            </motion.li>
          );
        })}
      </AnimatePresence>
    </ul>
  );
}
