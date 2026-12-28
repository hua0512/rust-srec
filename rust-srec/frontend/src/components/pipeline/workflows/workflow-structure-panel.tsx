import { useCallback, useMemo, useState } from 'react';
import { Layout, List, Share2 } from 'lucide-react';
import { Trans } from '@lingui/react/macro';

import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { StepLibrary } from './step-library';
import { StepsList } from './steps-list';
import { StepConfigDialog } from './step-config-dialog';
import { WorkflowFlowEditor } from './flow-editor/workflow-flow-editor';
import type { Stage, ValidationIssue } from '@/api/schemas';
import { StageIssueList } from './stage-issue-list';
import { addStepDependency, passToNextStage } from './step-operations';
import type { WorkflowStepsController } from './use-workflow-steps';

interface WorkflowStepLibraryProps {
  controller: WorkflowStepsController;
  trigger?: React.ReactNode;
  stage?: Stage;
}

/** Step library bound to the editing state, used both inline and from an "Add Step" trigger. */
export function WorkflowStepLibrary({
  controller,
  trigger,
  stage,
}: WorkflowStepLibraryProps) {
  return (
    <StepLibrary
      onAddStep={controller.selectStep}
      currentSteps={controller.usedStepNames}
      open={controller.libraryOpen}
      onOpenChange={controller.setLibraryOpen}
      selectionMode={controller.selectionMode}
      trigger={trigger}
      stage={stage}
    />
  );
}

interface WorkflowStructurePanelProps {
  controller: WorkflowStepsController;
  /**
   * `standalone` is the full-page workflow editor; `embedded` is the denser panel shown inside a
   * configuration form, which also carries its own "Add Step" trigger.
   */
  variant: 'standalone' | 'embedded';
  className?: string;
  /** Rendered next to the view tabs, in the `embedded` variant only. */
  libraryTrigger?: React.ReactNode;
  /** Stage the steps run at; only config forms have one. */
  stage?: Stage;
  /** Validation issues of the steps at `stage`. */
  issues?: ValidationIssue[];
  /** Initial editor view (`list` or `graph`). */
  defaultViewMode?: 'list' | 'graph';
}

/** Steps of a workflow as a list or a graph, with the step library and configuration dialog. */
export function WorkflowStructurePanel({
  controller,
  variant,
  className,
  libraryTrigger,
  stage,
  issues,
  defaultViewMode = 'list',
}: WorkflowStructurePanelProps) {
  const [viewMode, setViewMode] = useState<'list' | 'graph'>(defaultViewMode);
  const embedded = variant === 'embedded';
  const { closeEditor, steps, updateSteps } = controller;
  const handleEditorOpenChange = useCallback(
    (open: boolean) => {
      if (!open) closeEditor();
    },
    [closeEditor],
  );
  const handleAddDependency = useCallback(
    (targetId: string, sourceId: string) => {
      const next = addStepDependency(steps, targetId, sourceId);
      if (next !== steps) updateSteps(next);
    },
    [steps, updateSteps],
  );

  const handlePassToNextStage = useCallback(
    (stepId: string) => updateSteps(passToNextStage(steps, stepId)),
    [steps, updateSteps],
  );

  // Step nodes in Graph view render their own inline warnings with one-click fixes;
  // avoid repeating those exact warnings in a second banner above the canvas.
  const bannerIssues = useMemo(() => {
    if (!issues || issues.length === 0) return [];
    if (viewMode !== 'graph') return issues;
    const stepIds = new Set(steps.map((s) => s.id));
    return issues.filter(
      (issue) =>
        !(
          issue.severity === 'warning' &&
          issue.step_id &&
          stepIds.has(issue.step_id)
        ),
    );
  }, [issues, steps, viewMode]);

  const stepsList = (
    <StepsList
      steps={controller.steps}
      onReorder={controller.reorder}
      onRemove={controller.removeStepById}
      onEdit={controller.editStepById}
      onReplace={controller.replaceStepById}
      onOpenGraph={() => setViewMode('graph')}
      issues={issues}
    />
  );

  const flowEditor = (
    <WorkflowFlowEditor
      steps={controller.steps}
      onUpdateSteps={controller.updateSteps}
      onEditStep={controller.editStepById}
      onReplaceStep={controller.replaceStepById}
      stage={stage}
      issues={issues}
    />
  );

  return (
    <div className={className}>
      <div
        className={
          embedded
            ? 'flex flex-col sm:flex-row sm:items-center justify-between gap-4 px-1 shrink-0'
            : 'flex items-center justify-between px-1 shrink-0'
        }
      >
        <div className="flex items-center gap-2">
          <div className="p-2 rounded-lg bg-primary/10">
            <Layout className="h-4 w-4 text-primary" />
          </div>
          <h3
            className={
              embedded
                ? 'text-sm font-semibold tracking-tight'
                : 'font-semibold tracking-tight'
            }
          >
            <Trans>Post-processing steps</Trans>
          </h3>
        </div>
        <div
          className={
            embedded
              ? 'flex flex-wrap items-center gap-2 sm:gap-4'
              : 'flex items-center gap-4'
          }
        >
          <Tabs
            value={viewMode}
            onValueChange={(v) => setViewMode(v as 'list' | 'graph')}
            className={embedded ? 'h-8' : 'h-9'}
          >
            <TabsList
              className={
                embedded
                  ? 'grid w-full grid-cols-2 h-8 p-1'
                  : 'grid w-full grid-cols-2 h-9 p-1'
              }
            >
              <TabsTrigger
                value="list"
                className={embedded ? 'h-6 px-3' : 'h-7 px-4'}
              >
                {embedded ? (
                  <List className="h-3 w-3 sm:mr-2" />
                ) : (
                  <List className="h-3.5 w-3.5 mr-2" />
                )}
                <span className={embedded ? 'text-[10px]' : 'text-xs'}>
                  <Trans>List</Trans>
                </span>
              </TabsTrigger>
              <TabsTrigger
                value="graph"
                className={embedded ? 'h-6 px-3' : 'h-7 px-4'}
              >
                {embedded ? (
                  <Share2 className="h-3 w-3 sm:mr-2" />
                ) : (
                  <Share2 className="h-3.5 w-3.5 mr-2" />
                )}
                <span className={embedded ? 'text-[10px]' : 'text-xs'}>
                  <Trans>Graph</Trans>
                </span>
              </TabsTrigger>
            </TabsList>
          </Tabs>

          {embedded && (
            <WorkflowStepLibrary
              controller={controller}
              trigger={libraryTrigger}
              stage={stage}
            />
          )}
        </div>
      </div>

      {bannerIssues.length > 0 && (
        <StageIssueList
          issues={bannerIssues}
          stage={stage}
          steps={controller.steps}
          onAddDependency={handleAddDependency}
          onPassToNextStage={handlePassToNextStage}
        />
      )}

      {embedded ? (
        <div
          className={
            viewMode === 'graph'
              ? 'h-[440px] sm:h-[540px] border rounded-lg overflow-hidden bg-background/50 relative'
              : 'h-[400px] sm:h-[500px] border rounded-lg overflow-hidden bg-background/50 relative'
          }
        >
          {viewMode === 'list' ? (
            <div className="h-full min-h-0 overflow-y-auto overscroll-contain p-4">
              {stepsList}
            </div>
          ) : (
            flowEditor
          )}
        </div>
      ) : viewMode === 'list' ? (
        <div className="flex-1">{stepsList}</div>
      ) : (
        <div className="flex-1 border border-border/40 rounded-2xl overflow-hidden bg-muted/5 relative min-h-[500px]">
          {flowEditor}
        </div>
      )}

      <StepConfigDialog
        open={controller.editingStep !== null}
        onOpenChange={handleEditorOpenChange}
        dagStep={controller.editingStep}
        onSave={controller.saveEditedStep}
        allSteps={controller.steps}
        currentStepIndex={controller.editingIndex}
        stage={stage}
      />
    </div>
  );
}
