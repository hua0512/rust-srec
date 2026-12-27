import { type ReactNode, useCallback, useMemo, useState } from 'react';
import type { FieldValues, Path, UseFormReturn } from 'react-hook-form';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { toast } from 'sonner';
import {
  STAGES,
  type DagStepDefinition,
  type PipelineRecipe,
  type PipelineStep,
  type Stage,
  type ValidationIssue,
} from '@/api/schemas';
import { resolveProcessorType } from '@/components/pipeline/constants';
import { computePipelineOutcome } from '@/components/pipeline/pipeline-outcome';
import { PipelineOutcomeBar } from '@/components/pipeline/pipeline-outcome-bar';
import { PipelinePreviewDialog } from '@/components/pipeline/preview/pipeline-preview-dialog';
import { getRecipeName } from '@/components/pipeline/presets/default-presets-i18n';
import { ChoosePipelineDialog } from '@/components/pipeline/recipes/choose-pipeline-dialog';
import {
  detectLinkedRecipe,
  detachWorkflowStep,
  planRecipeApplication,
  workflowsFromRecipes,
  type StageStepsMap,
} from '@/components/pipeline/recipes/recipe-plan';
import { SaveAsRecipeDialog } from '@/components/pipeline/recipes/save-as-recipe-dialog';
import { usePipelineRecipes } from '@/components/pipeline/recipes/use-recipes';
import {
  findContract,
  STAGE_LABELS,
  stageFit,
  useProcessorContracts,
  workflowStageFit,
} from '@/components/pipeline/stage-fit';
import { MissingToolsBanner } from '@/components/pipeline/workflows/missing-tools-banner';
import {
  buildPresetProcessorMap,
  getDeleteAfterTransformStepIds,
} from '@/components/pipeline/workflows/delete-warning';
import {
  useReferencedPresets,
  useReferencedWorkflows,
} from '@/components/pipeline/workflows/preset-lookup';
import { useStageActions } from '@/components/pipeline/workflows/stage-actions-context';
import { StepConfigDialog } from '@/components/pipeline/workflows/step-config-dialog';
import { StepLibrary } from '@/components/pipeline/workflows/step-library';
import {
  addStepDependency,
  getStepName,
  orderLinearChain,
  passToNextStage,
  removeStep,
  reorderLinearChain,
  updateStep,
} from '@/components/pipeline/workflows/step-operations';
import { useStageValidation } from '@/components/pipeline/workflows/use-stage-validation';
import { setConfigValue } from './form-path';
import { PipelineRecipeBar } from './pipeline-recipe-bar';
import {
  readSlotSteps,
  sameSlotValue,
  slotInherits,
  slotValue,
  writeSlotSteps,
  type SlotStorage,
} from './pipeline-slot-value';
import {
  PipelineStageColumn,
  type DraggingStep,
  type DropTarget,
} from './pipeline-stage-column';
import {
  feedsLaterStage,
  type EffectivePipelines,
} from './use-effective-pipelines';

function stepUsesDanmu(
  step: PipelineStep,
  presetProcessorMap: ReadonlyMap<string, string>,
): boolean {
  const processor =
    step.type === 'inline'
      ? step.processor
      : step.type === 'preset'
        ? presetProcessorMap.get(step.name)
        : undefined;
  const type = processor && resolveProcessorType(processor);
  return type === 'danmaku_factory' || type === 'ass_burnin';
}

interface PipelineLifecycleCanvasProps<TFieldValues extends FieldValues> {
  form: UseFormReturn<TFieldValues>;
  effective: EffectivePipelines;
  fieldFor: (stage: Stage) => Path<TFieldValues> | undefined;
  storageFor: (stage: Stage) => SlotStorage;
  canInherit: boolean;
  focusedStage?: Stage;
  recordDanmuField?: Path<TFieldValues>;
  recordDanmuOn: boolean | undefined;
  danmuUnsupported?: boolean;
  pairedIdle: boolean;
  pairedReadinessBanner?: ReactNode;
  stageTooltips: Record<Stage, ReactNode>;
  onOpenStageGraph: (stage: Stage) => void;
  /** Saved streamer ID; enables dry-run "Preview with last stream". */
  streamerId?: string;
}

/**
 * Horizontal three-stage lifecycle canvas showing Every part, Part + chat ready,
 * and Stream ended together, with live inheritance resolution, within- and
 * cross-stage drag-and-drop, recipes / setup wizard integration, and the
 * "You end up with / Removed locally" summary.
 */
export function PipelineLifecycleCanvas<TFieldValues extends FieldValues>({
  form,
  effective,
  fieldFor,
  storageFor,
  canInherit,
  focusedStage,
  recordDanmuField,
  recordDanmuOn,
  danmuUnsupported,
  pairedIdle,
  pairedReadinessBanner,
  stageTooltips,
  onOpenStageGraph,
  streamerId,
}: PipelineLifecycleCanvasProps<TFieldValues>) {
  const { i18n } = useLingui();
  const stageActions = useStageActions();
  const contracts = useProcessorContracts(true);
  const { data: recipesData } = usePipelineRecipes();
  const recipes = useMemo(
    () => recipesData?.recipes ?? [],
    [recipesData?.recipes],
  );

  const [libraryStage, setLibraryStage] = useState<Stage | null>(null);
  const [chooseDialog, setChooseDialog] = useState<{
    open: boolean;
    tab: 'recipes' | 'wizard';
  }>({ open: false, tab: 'recipes' });
  const [saveRecipeOpen, setSaveRecipeOpen] = useState(false);
  const [previewOpen, setPreviewOpen] = useState(false);
  const [editing, setEditing] = useState<{
    stage: Stage;
    stepId: string;
  } | null>(null);
  const [dragging, setDragging] = useState<DraggingStep | null>(null);
  const [dropTarget, setDropTarget] = useState<DropTarget | null>(null);
  const [liveAnnouncement, setLiveAnnouncement] = useState('');

  // Validate all three effective stages so warnings and missing-tool banners appear live.
  const segmentIssues = useStageValidation(
    effective.segment.steps,
    'segment',
    feedsLaterStage('segment', effective, pairedIdle),
  );
  const pairedIssues = useStageValidation(
    effective.paired.steps,
    'paired',
    feedsLaterStage('paired', effective, pairedIdle),
  );
  const sessionIssues = useStageValidation(effective.session.steps, 'session');

  const issuesByStage: Record<Stage, ValidationIssue[]> = useMemo(
    () => ({
      segment: segmentIssues,
      paired: pairedIssues,
      session: sessionIssues,
    }),
    [pairedIssues, segmentIssues, sessionIssues],
  );

  // Deduplicate missing-tool notices across all three stages at the top of the canvas.
  const allIssues = useMemo(
    () => [...segmentIssues, ...pairedIssues, ...sessionIssues],
    [pairedIssues, segmentIssues, sessionIssues],
  );

  // Resolve workflows first so we can also look up presets nested inside embedded workflows.
  const allTopLevelSteps = useMemo(
    () => [
      ...effective.segment.steps,
      ...effective.paired.steps,
      ...effective.session.steps,
    ],
    [effective.paired.steps, effective.segment.steps, effective.session.steps],
  );
  const workflows = useReferencedWorkflows(allTopLevelSteps);

  const allStepsIncludingWorkflowInner = useMemo(() => {
    const inner = workflows.flatMap((workflow) => workflow.dag.steps);
    return [...allTopLevelSteps, ...inner];
  }, [allTopLevelSteps, workflows]);

  const presetLookup = useReferencedPresets(allStepsIncludingWorkflowInner);
  const presets = presetLookup.presets;

  const presetProcessorMap = useMemo(
    () => buildPresetProcessorMap(presets),
    [presets],
  );
  const warnedDeleteByStage = useMemo<Record<Stage, Set<string>>>(
    () => ({
      segment: getDeleteAfterTransformStepIds(
        effective.segment.steps,
        presetProcessorMap,
      ),
      paired: getDeleteAfterTransformStepIds(
        effective.paired.steps,
        presetProcessorMap,
      ),
      session: getDeleteAfterTransformStepIds(
        effective.session.steps,
        presetProcessorMap,
      ),
    }),
    [
      effective.paired.steps,
      effective.segment.steps,
      effective.session.steps,
      presetProcessorMap,
    ],
  );

  const outcome = useMemo(
    () =>
      computePipelineOutcome({
        stages: {
          segment: effective.segment.steps,
          paired: effective.paired.steps,
          session: effective.session.steps,
        },
        recordDanmuOn,
        danmuUnsupported,
        presets,
        workflows,
      }),
    [
      danmuUnsupported,
      effective.paired.steps,
      effective.segment.steps,
      effective.session.steps,
      presets,
      recordDanmuOn,
      workflows,
    ],
  );

  const editableStages = useMemo(
    () => STAGES.filter((stage) => fieldFor(stage) !== undefined),
    [fieldFor],
  );

  const writeRawWithUndo = useCallback(
    (
      stage: Stage,
      nextRaw: unknown,
      toastTitle: string,
      toastDescription?: string,
    ) => {
      const name = fieldFor(stage);
      if (!name) return;
      const previousRaw: unknown = form.getValues(name);
      const options = {
        shouldDirty: true,
        shouldTouch: true,
        shouldValidate: true,
      };
      setConfigValue(form, name, nextRaw, options);
      toast(toastTitle, {
        description: toastDescription,
        duration: 6000,
        action: {
          label: i18n._(msg`Undo`),
          onClick: () => {
            if (!sameSlotValue(form.getValues(name), nextRaw)) {
              toast.error(
                i18n._(
                  msg`Not undone: this stage was edited after the change.`,
                ),
              );
              return;
            }
            setConfigValue(form, name, previousRaw, options);
          },
        },
      });
    },
    [fieldFor, form, i18n],
  );

  const handleReorderStep = useCallback(
    (stage: Stage, fromIndex: number, toIndex: number) => {
      const name = fieldFor(stage);
      if (!name) return;
      const current = readSlotSteps(form.getValues(name));
      const reordered = reorderLinearChain(current, fromIndex, toIndex);
      if (reordered === current) return;
      writeSlotSteps(form, name, reordered, storageFor(stage));
      const moved = reordered[toIndex];
      if (moved) {
        const label = getStepName(moved.step);
        setLiveAnnouncement(
          i18n._(
            msg`Moved ${label} to position ${toIndex + 1} in ${i18n._(STAGE_LABELS[stage])}.`,
          ),
        );
      }
    },
    [fieldFor, form, i18n, storageFor],
  );

  const handleMoveStepToStage = useCallback(
    (from: Stage, stepId: string, to: Stage, targetIndex?: number) => {
      if (from === to) return;
      stageActions?.moveStep(from, stepId, to, targetIndex);
      setLiveAnnouncement(
        i18n._(msg`Moved step to ${i18n._(STAGE_LABELS[to])}.`),
      );
    },
    [i18n, stageActions],
  );

  const handleRemoveStep = useCallback(
    (stage: Stage, stepId: string) => {
      const name = fieldFor(stage);
      if (!name) return;
      const current = readSlotSteps(form.getValues(name));
      const target = current.find((step) => step.id === stepId);
      if (!target) return;
      const next = removeStep(current, stepId);
      const nextRaw = slotValue(next, storageFor(stage));
      writeRawWithUndo(
        stage,
        nextRaw,
        i18n._(msg`Removed “${getStepName(target.step)}”`),
      );
    },
    [fieldFor, form, i18n, storageFor, writeRawWithUndo],
  );

  const handleAddDependency = useCallback(
    (stage: Stage, targetId: string, sourceId: string) => {
      const name = fieldFor(stage);
      if (!name) return;
      const current = readSlotSteps(form.getValues(name));
      const next = addStepDependency(current, targetId, sourceId);
      if (next === current) return;
      writeSlotSteps(form, name, next, storageFor(stage));
    },
    [fieldFor, form, storageFor],
  );

  const handlePassToNextStage = useCallback(
    (stage: Stage, stepId: string) => {
      const name = fieldFor(stage);
      if (!name) return;
      const current = readSlotSteps(form.getValues(name));
      writeSlotSteps(
        form,
        name,
        passToNextStage(current, stepId),
        storageFor(stage),
      );
    },
    [fieldFor, form, storageFor],
  );

  const handleOverrideInherited = useCallback(
    (stage: Stage) => {
      const name = fieldFor(stage);
      if (!name) return;
      const inheritedSteps = effective[stage].steps;
      const nextRaw = slotValue(inheritedSteps, storageFor(stage));
      const stageLabel = i18n._(STAGE_LABELS[stage]);
      writeRawWithUndo(
        stage,
        nextRaw,
        i18n._(msg`Customising “${stageLabel}” here`),
        i18n._(
          msg`Copied the inherited steps so you can edit them for this scope only.`,
        ),
      );
    },
    [effective, fieldFor, i18n, storageFor, writeRawWithUndo],
  );

  const handleResetToInherited = useCallback(
    (stage: Stage) => {
      const name = fieldFor(stage);
      if (!name) return;
      const stageLabel = i18n._(STAGE_LABELS[stage]);
      writeRawWithUndo(
        stage,
        null,
        i18n._(msg`Reset “${stageLabel}” to inherited`),
      );
    },
    [fieldFor, i18n, writeRawWithUndo],
  );

  const handleDropOnSlot = useCallback(
    (target: DropTarget) => {
      if (!dragging) return;
      if (dragging.stage === target.stage) {
        const name = fieldFor(target.stage);
        if (name) {
          const ordered = orderLinearChain(readSlotSteps(form.getValues(name)));
          const fromIndex = ordered
            ? ordered.findIndex((step) => step.id === dragging.stepId)
            : -1;
          if (fromIndex !== -1) {
            const adjusted =
              target.index > fromIndex ? target.index - 1 : target.index;
            if (adjusted !== fromIndex) {
              handleReorderStep(target.stage, fromIndex, adjusted);
            }
          }
        }
      } else {
        handleMoveStepToStage(
          dragging.stage,
          dragging.stepId,
          target.stage,
          target.index,
        );
      }
      setDragging(null);
      setDropTarget(null);
    },
    [dragging, fieldFor, form, handleMoveStepToStage, handleReorderStep],
  );

  const handleAddStepFromLibrary = useCallback(
    (step: PipelineStep) => {
      if (!libraryStage) return;
      stageActions?.addStep(libraryStage, step);
    },
    [libraryStage, stageActions],
  );

  const editingSteps: DagStepDefinition[] = editing
    ? effective[editing.stage].ownSteps
    : [];
  const editingIndex = editing
    ? editingSteps.findIndex((step) => step.id === editing.stepId)
    : -1;
  const editingStep = editingIndex >= 0 ? editingSteps[editingIndex] : null;

  const handleSaveEditedStep = useCallback(
    (updated: DagStepDefinition) => {
      if (!editing) return;
      const name = fieldFor(editing.stage);
      if (!name) return;
      const current = readSlotSteps(form.getValues(name));
      const idx = current.findIndex((step) => step.id === editing.stepId);
      if (idx < 0) return;
      const next = updateStep(current, idx, updated);
      writeSlotSteps(form, name, next, storageFor(editing.stage));
      setEditing(null);
    },
    [editing, fieldFor, form, storageFor],
  );

  const ownStages = useMemo<StageStepsMap>(
    () => ({
      segment: effective.segment.ownSteps,
      paired: effective.paired.ownSteps,
      session: effective.session.ownSteps,
    }),
    [
      effective.paired.ownSteps,
      effective.segment.ownSteps,
      effective.session.ownSteps,
    ],
  );

  const linkedRecipe = useMemo(
    () => detectLinkedRecipe(ownStages, recipes),
    [ownStages, recipes],
  );

  const hasOwnSteps = STAGES.some((stage) => ownStages[stage].length > 0);
  const isAllEmpty =
    STAGES.every(
      (stage) =>
        effective[stage].steps.length === 0 && !effective[stage].loading,
    ) && editableStages.length > 0;

  const ownStagesRequireDanmu = useMemo(() => {
    if (ownStages.paired.length > 0) return true;
    const workflowByName = new Map(workflows.map((wf) => [wf.name, wf.dag]));
    return STAGES.some((stage) =>
      ownStages[stage].some((dagStep) => {
        if (stepUsesDanmu(dagStep.step, presetProcessorMap)) return true;
        if (dagStep.step.type === 'workflow') {
          const inner = workflowByName.get(dagStep.step.name);
          return (
            inner?.steps.some((s) =>
              stepUsesDanmu(s.step, presetProcessorMap),
            ) ?? false
          );
        }
        return false;
      }),
    );
  }, [ownStages, presetProcessorMap, workflows]);

  const detachableWorkflows = useMemo(
    () => [...workflows, ...workflowsFromRecipes(recipes)],
    [recipes, workflows],
  );

  const applyStagesWithUndo = useCallback(
    (
      nextStages: StageStepsMap,
      {
        enableDanmu = false,
        overrideInheritedEmpty = false,
        toastTitle,
        toastDescription,
      }: {
        enableDanmu?: boolean;
        /** Whether a stage that inherits steps and is left empty stops inheriting them. */
        overrideInheritedEmpty?: boolean;
        toastTitle: string;
        toastDescription?: string;
      },
    ) => {
      const options = {
        shouldDirty: true,
        shouldTouch: true,
        shouldValidate: true,
      };
      const snapshots: {
        name: Path<TFieldValues>;
        previous: unknown;
        next: unknown;
      }[] = [];

      for (const stage of STAGES) {
        const name = fieldFor(stage);
        if (!name) continue;
        const previous: unknown = form.getValues(name);
        const storage = storageFor(stage);
        // `null` makes a stage inherit. A stage that did not inherit before
        // would start running its parent's steps, so it gets an explicit empty
        // DAG when nothing is left to run there.
        const keepsInheriting =
          slotInherits(previous, storage) &&
          !(overrideInheritedEmpty && effective[stage].steps.length > 0);
        const next = slotValue(
          nextStages[stage],
          keepsInheriting ? storage : { ...storage, emptyValue: 'dag' },
        );
        snapshots.push({ name, previous, next });
        setConfigValue(form, name, next, options);
      }

      const danmuPrev =
        enableDanmu && recordDanmuField
          ? (form.getValues(recordDanmuField) as unknown)
          : undefined;
      if (enableDanmu && recordDanmuField) {
        setConfigValue(form, recordDanmuField, true, options);
      }

      toast(toastTitle, {
        description: toastDescription,
        duration: 8000,
        action: {
          label: i18n._(msg`Undo`),
          onClick: () => {
            const unchanged = snapshots.every((entry) =>
              sameSlotValue(form.getValues(entry.name), entry.next),
            );
            if (!unchanged) {
              toast.error(
                i18n._(
                  msg`Not undone: one of the stages was edited after the change.`,
                ),
              );
              return;
            }
            for (const entry of snapshots) {
              setConfigValue(form, entry.name, entry.previous, options);
            }
            if (enableDanmu && recordDanmuField) {
              setConfigValue(form, recordDanmuField, danmuPrev, options);
            }
          },
        },
      });
    },
    [effective, fieldFor, form, i18n, recordDanmuField, storageFor],
  );

  const handleUseQuickRecipe = useCallback(
    (recipe: PipelineRecipe) => {
      const plan = planRecipeApplication([recipe], presets);
      const enableDanmu =
        !danmuUnsupported &&
        plan.requiresDanmu &&
        recordDanmuOn === false &&
        Boolean(recordDanmuField);
      const label = getRecipeName(recipe, i18n);
      applyStagesWithUndo(plan.stages, {
        enableDanmu,
        overrideInheritedEmpty: true,
        toastTitle: i18n._(msg`Applied “${label}”`),
        toastDescription: enableDanmu
          ? i18n._(msg`Also turned on Record chat so chat steps can run.`)
          : undefined,
      });
    },
    [
      applyStagesWithUndo,
      danmuUnsupported,
      i18n,
      presets,
      recordDanmuField,
      recordDanmuOn,
    ],
  );

  const handleDetachStep = useCallback(
    (stage: Stage, stepId: string) => {
      const name = fieldFor(stage);
      if (!name) return;
      const current = readSlotSteps(form.getValues(name));
      const detached = detachWorkflowStep(current, stepId, detachableWorkflows);
      if (!detached) {
        toast.error(
          i18n._(
            msg`Could not detach this workflow because its definition has not loaded yet.`,
          ),
        );
        return;
      }
      const nextRaw = slotValue(detached, storageFor(stage));
      writeRawWithUndo(
        stage,
        nextRaw,
        i18n._(msg`Detached workflow into local steps`),
        i18n._(msg`Edits here will no longer affect other streamers.`),
      );
    },
    [detachableWorkflows, fieldFor, form, i18n, storageFor, writeRawWithUndo],
  );

  const handleDetachLinkedRecipe = useCallback(() => {
    if (!linkedRecipe) return;
    const expanded: StageStepsMap = {
      segment: [...ownStages.segment],
      paired: [...ownStages.paired],
      session: [...ownStages.session],
    };
    let workflowStageCount = 0;
    for (const stage of STAGES) {
      const only = ownStages[stage];
      if (only.length === 1 && only[0].step.type === 'workflow') {
        workflowStageCount += 1;
        const detached = detachWorkflowStep(
          only,
          only[0].id,
          detachableWorkflows,
        );
        if (!detached) {
          toast.error(
            i18n._(
              msg`Could not detach this recipe because its stage workflows have not loaded yet.`,
            ),
          );
          return;
        }
        expanded[stage] = detached;
      }
    }
    if (workflowStageCount === 0) return;
    const label = getRecipeName(linkedRecipe, i18n);
    applyStagesWithUndo(expanded, {
      toastTitle: i18n._(msg`Detached “${label}”`),
      toastDescription: i18n._(
        msg`Replaced the linked recipe with editable local steps for this scope only.`,
      ),
    });
  }, [applyStagesWithUndo, detachableWorkflows, i18n, linkedRecipe, ownStages]);

  const libraryUsedNames = useMemo(() => {
    if (!libraryStage) return [];
    return effective[libraryStage].ownSteps.map((step) =>
      getStepName(step.step),
    );
  }, [effective, libraryStage]);

  const hasUnknownInherited = STAGES.some(
    (stage) => effective[stage].unknownParent,
  );
  const effectiveStagesReady = !STAGES.some(
    (stage) => effective[stage].loading,
  );
  const previewStages = useMemo(
    () => ({
      segment: effective.segment.steps,
      paired: effective.paired.steps,
      session: effective.session.steps,
    }),
    [effective.paired.steps, effective.segment.steps, effective.session.steps],
  );

  return (
    <div className="space-y-4">
      <div className="sr-only" aria-live="polite" aria-atomic="true">
        {liveAnnouncement}
      </div>

      <PipelineRecipeBar
        recipes={recipes}
        linkedRecipe={linkedRecipe}
        hasOwnSteps={hasOwnSteps}
        isAllEmpty={isAllEmpty}
        recordDanmuOn={recordDanmuOn}
        danmuUnsupported={danmuUnsupported}
        canEnableDanmu={Boolean(recordDanmuField)}
        onOpenGallery={() => setChooseDialog({ open: true, tab: 'recipes' })}
        onOpenWizard={() => setChooseDialog({ open: true, tab: 'wizard' })}
        onUseQuickRecipe={handleUseQuickRecipe}
        onDetachRecipe={handleDetachLinkedRecipe}
        onSaveAsRecipe={() => setSaveRecipeOpen(true)}
        onOpenPreview={streamerId ? () => setPreviewOpen(true) : undefined}
      />

      <MissingToolsBanner issues={allIssues} />

      <div className="@container">
        <div className="grid grid-cols-1 @3xl:grid-cols-3 gap-4 items-stretch">
          {STAGES.map((stage) => {
            const dragFit =
              dragging && dragging.stage !== stage
                ? dragging.processor
                  ? stageFit(findContract(contracts, dragging.processor), stage)
                  : workflowStageFit(dragging.workflowStages, stage)
                : null;

            return (
              <PipelineStageColumn
                key={stage}
                stage={stage}
                effective={effective[stage]}
                canEdit={fieldFor(stage) !== undefined}
                canInherit={canInherit}
                isFocused={focusedStage === stage}
                dimmed={stage === 'paired' && pairedIdle}
                readinessBanner={
                  stage === 'paired' ? pairedReadinessBanner : undefined
                }
                tooltipContent={stageTooltips[stage]}
                issues={issuesByStage[stage]}
                warnedDeleteStepIds={warnedDeleteByStage[stage]}
                presets={presets}
                workflows={workflows}
                contracts={contracts}
                editableStages={editableStages}
                drag={{
                  active: dragging,
                  fit: dragFit,
                  dropTarget,
                  onStartStep: setDragging,
                  onOverSlot: setDropTarget,
                  onLeaveColumn: () =>
                    setDropTarget((prev) =>
                      prev?.stage === stage ? null : prev,
                    ),
                  onDropSlot: handleDropOnSlot,
                  onEndStep: () => {
                    setDragging(null);
                    setDropTarget(null);
                  },
                }}
                onAddAction={() => setLibraryStage(stage)}
                onEditStep={(stepId) => setEditing({ stage, stepId })}
                onDetachStep={(stepId) => handleDetachStep(stage, stepId)}
                onRemoveStep={(stepId) => handleRemoveStep(stage, stepId)}
                onReorderStep={(fromIndex, toIndex) =>
                  handleReorderStep(stage, fromIndex, toIndex)
                }
                onMoveStepToStage={(stepId, target) =>
                  handleMoveStepToStage(stage, stepId, target)
                }
                onOverrideInherited={() => handleOverrideInherited(stage)}
                onResetToInherited={() => handleResetToInherited(stage)}
                onOpenGraph={() => onOpenStageGraph(stage)}
                onAddDependency={(targetId, sourceId) =>
                  handleAddDependency(stage, targetId, sourceId)
                }
                onPassToNextStage={(stepId) =>
                  handlePassToNextStage(stage, stepId)
                }
              />
            );
          })}
        </div>
      </div>

      <PipelineOutcomeBar
        outcome={outcome}
        hasUnknownInherited={hasUnknownInherited}
      />

      <StepLibrary
        trigger={null}
        open={libraryStage !== null}
        onOpenChange={(open) => {
          if (!open) setLibraryStage(null);
        }}
        onAddStep={handleAddStepFromLibrary}
        currentSteps={libraryUsedNames}
        stage={libraryStage ?? undefined}
      />

      <StepConfigDialog
        open={editingStep !== null}
        onOpenChange={(open) => {
          if (!open) setEditing(null);
        }}
        dagStep={editingStep}
        onSave={handleSaveEditedStep}
        allSteps={editingSteps}
        currentStepIndex={editingIndex}
        stage={editing?.stage}
      />

      <ChoosePipelineDialog
        open={chooseDialog.open}
        initialTab={chooseDialog.tab}
        onOpenChange={(open) => setChooseDialog((prev) => ({ ...prev, open }))}
        recordDanmuOn={recordDanmuOn}
        danmuUnsupported={danmuUnsupported}
        canEnableDanmu={Boolean(recordDanmuField)}
        onApply={({ stages, enableDanmu, label }) => {
          applyStagesWithUndo(stages, {
            enableDanmu,
            overrideInheritedEmpty: true,
            toastTitle: i18n._(msg`Applied “${label}”`),
            toastDescription: enableDanmu
              ? i18n._(msg`Also turned on Record chat so chat steps can run.`)
              : undefined,
          });
        }}
      />

      <SaveAsRecipeDialog
        open={saveRecipeOpen}
        onOpenChange={setSaveRecipeOpen}
        stages={ownStages}
        requiresDanmu={ownStagesRequireDanmu}
        onSaved={(created) => {
          const linked = planRecipeApplication([created], presets);
          applyStagesWithUndo(linked.stages, {
            toastTitle: i18n._(msg`Linked recipe “${created.name}”`),
            toastDescription: i18n._(
              msg`Future edits to this recipe's workflows will update this configuration.`,
            ),
          });
        }}
      />

      {streamerId && (
        <PipelinePreviewDialog
          open={previewOpen}
          onOpenChange={setPreviewOpen}
          streamerId={streamerId}
          stages={previewStages}
          recordDanmu={recordDanmuOn}
          draftReady={effectiveStagesReady}
          useSavedConfig={hasUnknownInherited && !hasOwnSteps}
        />
      )}
    </div>
  );
}
