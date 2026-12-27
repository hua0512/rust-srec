import { motion, Reorder, AnimatePresence } from 'motion/react';
import { memo, useMemo } from 'react';
import {
  X,
  Workflow,
  GitBranch,
  GripVertical,
  Settings,
  ArrowRight,
  AlertTriangle,
  Replace,
} from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Badge } from '@/components/ui/badge';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { getStepColor, getStepIcon } from '@/components/pipeline/constants';
import type { DagStepDefinition, ValidationIssue } from '@/api/schemas';
import {
  getCategoryName,
  getJobPresetName,
} from '@/components/pipeline/presets/default-presets-i18n';
import {
  findPresetByName,
  useDeleteAfterTransformWarnings,
} from './preset-lookup';
import { getStepName, orderLinearChain } from './step-operations';
import { PresetLookupStatus } from './preset-lookup-status';
import { issueText } from './issue-text';
import { StepFlowBadges } from './step-flow-badges';

interface StepsListProps {
  steps: DagStepDefinition[];
  /** Called with the step ids in their new order. */
  onReorder: (ids: string[]) => void;
  onRemove?: (id: string) => void;
  onEdit?: (id: string) => void;
  onReplace?: (id: string) => void;
  onOpenGraph?: () => void;
  /** Validation issues, shown on the row of the step each one names. */
  issues?: ValidationIssue[];
}

export const StepsList = memo(
  ({
    steps,
    onReorder,
    onRemove,
    onEdit,
    onReplace,
    onOpenGraph,
    issues,
  }: StepsListProps) => {
    const { i18n } = useLingui();
    const { lookup, warnedStepIds } = useDeleteAfterTransformWarnings(steps);
    const { presets } = lookup;
    // The list reads as an order of execution, which only a linear chain has. Branching steps
    // are listed as stored and cannot be dragged.
    const chain = useMemo(() => orderLinearChain(steps), [steps]);
    const listed = chain ?? steps;
    const ids = useMemo(() => listed.map((step) => step.id), [listed]);

    return (
      <div className="rounded-2xl border border-dashed border-border/60 bg-muted/5 min-h-[120px] p-4 sm:p-6 h-full flex flex-col relative">
        <PresetLookupStatus {...lookup} />
        {!chain && (
          <div className="mb-3 flex items-center justify-between gap-2 rounded-lg border border-border/50 bg-muted/30 px-2.5 py-1.5 text-[11px] text-muted-foreground">
            <span className="inline-flex items-center gap-1.5">
              <GitBranch className="h-3.5 w-3.5 shrink-0 text-primary/70" />
              <Trans>Branching flow</Trans>
            </span>
            {onOpenGraph && (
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
        {steps.length > 0 ? (
          <Reorder.Group
            axis="y"
            values={ids}
            onReorder={onReorder}
            className="space-y-3"
          >
            <AnimatePresence mode="popLayout">
              {listed.map((dagStep, index) => {
                const { step, id } = dagStep;
                const stepName = getStepName(step);
                const presetInfo =
                  step.type === 'preset'
                    ? findPresetByName(presets, step.name)
                    : null;
                const Icon = getStepIcon(presetInfo?.processor ?? stepName);
                const isInline = step.type === 'inline';
                const stepWarnings =
                  issues?.filter(
                    (issue) =>
                      issue.step_id === id && issue.severity === 'warning',
                  ) ?? [];
                // Use different color style for inline detached steps to distinguish them
                let stepColorClass = presetInfo
                  ? getStepColor(
                      presetInfo.processor,
                      presetInfo.category || undefined,
                    )
                  : 'from-muted/20 to-muted/10 text-muted-foreground border-border';

                if (isInline && !presetInfo) {
                  // Fallback color for purely custom inline steps
                  stepColorClass =
                    'from-primary/10 to-primary/5 text-primary border-primary/20';
                }

                return (
                  <Reorder.Item
                    key={id || `step-${index}`}
                    value={id}
                    drag={chain ? 'y' : false}
                    className="relative group/step"
                  >
                    <motion.div
                      layout
                      initial={{ opacity: 0, y: 10, scale: 0.98 }}
                      animate={{ opacity: 1, y: 0, scale: 1 }}
                      exit={{
                        opacity: 0,
                        scale: 0.9,
                        transition: { duration: 0.2 },
                      }}
                      whileHover={{ scale: 1.005 }}
                      whileTap={{ scale: 0.995 }}
                      className={`
                      flex items-center gap-2 sm:gap-4 p-3 sm:p-4 rounded-xl border bg-gradient-to-r ${stepColorClass}
                      shadow-sm hover:shadow-md transition-all ${chain ? 'cursor-grab active:cursor-grabbing' : ''}
                    `}
                    >
                      <div className="flex items-center justify-center h-8 w-8 rounded-lg bg-background/40 backdrop-blur text-inherit shrink-0 border border-current border-opacity-20 shadow-sm font-mono text-sm font-bold opacity-80">
                        {index + 1}
                      </div>

                      <div className="h-9 w-9 sm:h-10 sm:w-10 rounded-xl bg-background/40 backdrop-blur flex items-center justify-center shrink-0 border border-current border-opacity-20 shadow-sm relative">
                        <Icon className="h-4 w-4 sm:h-5 sm:w-5 opacity-90" />
                        {isInline && (
                          <div
                            className="absolute -top-1 -right-1 h-3.5 w-3.5 sm:h-4 sm:w-4 rounded-full bg-background border border-current flex items-center justify-center"
                            title={i18n._(msg`Custom Config`)}
                          >
                            <Settings className="h-2 w-2 sm:h-2.5 sm:w-2.5" />
                          </div>
                        )}
                      </div>

                      <div className="flex-1 min-w-0 flex flex-col justify-center">
                        <div className="flex items-center gap-1.5 min-w-0 flex-wrap">
                          {id && (
                            <Badge
                              variant="outline"
                              className="text-[9px] sm:text-[10px] h-3.5 sm:h-4 px-1.5 font-mono opacity-60 bg-background/20 truncate max-w-[80px] sm:max-w-none"
                            >
                              {id}
                            </Badge>
                          )}
                          <span className="font-semibold tracking-tight truncate text-foreground/90 min-w-0 text-xs sm:text-sm">
                            {presetInfo
                              ? getJobPresetName(
                                  { id: presetInfo.id, name: presetInfo.name },
                                  i18n,
                                )
                              : isInline
                                ? i18n._(msg`Inline: ${stepName}`)
                                : stepName}
                          </span>
                          <StepFlowBadges step={dagStep} />
                          {warnedStepIds.has(id) && (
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
                        <div className="flex items-center gap-2 flex-wrap mt-0.5">
                          {presetInfo?.category && (
                            <Badge
                              variant="outline"
                              className="text-[8px] sm:text-[9px] uppercase h-3 sm:h-3.5 px-1 bg-background/30 backdrop-blur border-current border-opacity-20 text-inherit truncate max-w-[60px] sm:max-w-none"
                            >
                              {getCategoryName(presetInfo.category, i18n)}
                            </Badge>
                          )}
                          {dagStep.depends_on &&
                            dagStep.depends_on.length > 0 && (
                              <div className="flex min-w-0 items-center gap-1 opacity-60">
                                <ArrowRight className="h-2 w-2 sm:h-2.5 sm:w-2.5" />
                                <span className="text-[8px] sm:text-[9px] font-mono leading-none truncate max-w-[100px] sm:max-w-none">
                                  {i18n._(
                                    msg`AFTER: ${dagStep.depends_on.join(', ')}`,
                                  )}
                                </span>
                              </div>
                            )}
                        </div>
                      </div>

                      <div className="flex items-center opacity-100 md:opacity-0 md:group-hover/step:opacity-100 md:group-focus-within/step:opacity-100 transition-opacity">
                        {onReplace && (
                          <Button
                            type="button"
                            variant="ghost"
                            size="icon"
                            className="h-7 w-7 sm:h-8 sm:w-8 text-muted-foreground hover:text-foreground hover:bg-background/40 rounded-lg mr-0.5"
                            onClick={(e) => {
                              e.stopPropagation();
                              onReplace(id);
                            }}
                            title={i18n._(msg`Replace Step`)}
                            aria-label={i18n._(msg`Replace Step`)}
                          >
                            <Replace className="h-3.5 w-3.5 sm:h-4 sm:w-4" />
                          </Button>
                        )}
                        {onEdit && (
                          <Button
                            type="button"
                            variant="ghost"
                            size="icon"
                            className="h-7 w-7 sm:h-8 sm:w-8 text-muted-foreground hover:text-foreground hover:bg-background/40 rounded-lg mr-0.5 sm:mr-1"
                            onClick={(e) => {
                              e.stopPropagation();
                              onEdit(id);
                            }}
                            title={i18n._(msg`Configure Step`)}
                            aria-label={i18n._(msg`Configure Step`)}
                          >
                            <Settings className="h-3.5 w-3.5 sm:h-4 sm:w-4" />
                          </Button>
                        )}
                        {onRemove && (
                          <Button
                            type="button"
                            variant="ghost"
                            size="icon"
                            className="h-7 w-7 sm:h-8 sm:w-8 hover:bg-destructive/10 hover:text-destructive rounded-lg"
                            onClick={(e) => {
                              e.stopPropagation();
                              onRemove(id);
                            }}
                            title={i18n._(msg`Remove Step`)}
                            aria-label={i18n._(msg`Remove Step`)}
                          >
                            <X className="h-3.5 w-3.5 sm:h-4 sm:w-4" />
                          </Button>
                        )}
                        {chain && (
                          <GripVertical className="hidden sm:block h-4 w-4 opacity-20 group-hover/step:opacity-50 transition-opacity ml-1 cursor-grab" />
                        )}
                      </div>
                    </motion.div>
                  </Reorder.Item>
                );
              })}
            </AnimatePresence>
          </Reorder.Group>
        ) : (
          <div className="flex-1 min-h-[150px] flex flex-col items-center justify-center text-center space-y-4">
            <div className="p-4 rounded-full bg-muted/30 border border-dashed border-border mb-2">
              <Workflow className="h-8 w-8 text-muted-foreground/40" />
            </div>
            <div className="space-y-1 max-w-sm">
              <h3 className="font-medium text-foreground">
                <Trans>No Steps Added</Trans>
              </h3>
              <p className="text-sm text-muted-foreground">
                <Trans>Add an action to run it here.</Trans>
              </p>
            </div>
          </div>
        )}
      </div>
    );
  },
);

StepsList.displayName = 'StepsList';
