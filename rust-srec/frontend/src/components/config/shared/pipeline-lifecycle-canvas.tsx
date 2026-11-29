import { type ReactNode, useCallback, useMemo, useState } from 'react';
import type { FieldValues, Path, UseFormReturn } from 'react-hook-form';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { toast } from 'sonner';
import type {
  DagStepDefinition,
  PipelineStep,
  Stage,
  ValidationIssue,
} from '@/api/schemas';
import { computePipelineOutcome } from '@/components/pipeline/pipeline-outcome';
import { PipelineOutcomeBar } from '@/components/pipeline/pipeline-outcome-bar';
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
  getStepName,
  orderLinearChain,
  removeStep,
  reorderLinearChain,
  updateStep,
} from '@/components/pipeline/workflows/step-operations';
import { useStageValidation } from '@/components/pipeline/workflows/use-stage-validation';
import { setConfigValue } from './form-path';
import {
  readSlotSteps,
  sameSlotValue,
  slotValue,
  writeSlotSteps,
  type SlotStorage,
} from './pipeline-slot-value';
import {
  PipelineStageColumn,
  type DraggingStep,
  type DropTarget,
} from './pipeline-stage-column';
import type { EffectivePipelines } from './use-effective-pipelines';

const STAGES: readonly Stage[] = ['segment', 'paired', 'session'];

interface PipelineLifecycleCanvasProps<TFieldValues extends FieldValues> {
  form: UseFormReturn<TFieldValues>;
  effective: EffectivePipelines;
  fieldFor: (stage: Stage) => Path<TFieldValues> | undefined;
  storageFor: (stage: Stage) => SlotStorage;
  canInherit: boolean;
  focusedStage?: Stage;
  recordDanmuOn: boolean | undefined;
  danmuUnsupported?: boolean;
  pairedIdle: boolean;
  pairedReadinessBanner?: ReactNode;
  stageTooltips: Record<Stage, ReactNode>;
  onOpenStageGraph: (stage: Stage) => void;
}

/**
 * Horizontal three-stage lifecycle canvas showing Every part, Part + chat ready,
 * and Stream ended together, with live inheritance resolution, within- and
 * cross-stage drag-and-drop, and the "You end up with / Removed locally" summary.
 */
export function PipelineLifecycleCanvas<TFieldValues extends FieldValues>({
  form,
  effective,
  fieldFor,
  storageFor,
  canInherit,
  focusedStage,
  recordDanmuOn,
  danmuUnsupported,
  pairedIdle,
  pairedReadinessBanner,
  stageTooltips,
  onOpenStageGraph,
}: PipelineLifecycleCanvasProps<TFieldValues>) {
  const { i18n } = useLingui();
  const stageActions = useStageActions();
  const contracts = useProcessorContracts(true);

  const [libraryStage, setLibraryStage] = useState<Stage | null>(null);
  const [editing, setEditing] = useState<{
    stage: Stage;
    stepId: string;
  } | null>(null);
  const [dragging, setDragging] = useState<DraggingStep | null>(null);
  const [dropTarget, setDropTarget] = useState<DropTarget | null>(null);
  const [liveAnnouncement, setLiveAnnouncement] = useState('');

  // Validate all three effective stages so warnings and missing-tool banners appear live.
  const segmentIssues = useStageValidation(effective.segment.steps, 'segment');
  const pairedIssues = useStageValidation(effective.paired.steps, 'paired');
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

  const libraryUsedNames = useMemo(() => {
    if (!libraryStage) return [];
    return effective[libraryStage].ownSteps.map((step) =>
      getStepName(step.step),
    );
  }, [effective, libraryStage]);

  const hasUnknownInherited = STAGES.some(
    (stage) => effective[stage].unknownParent,
  );

  return (
    <div className="space-y-4">
      <div className="sr-only" aria-live="polite" aria-atomic="true">
        {liveAnnouncement}
      </div>

      <MissingToolsBanner issues={allIssues} />

      <div className="grid grid-cols-1 lg:grid-cols-3 gap-4 items-stretch">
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
            />
          );
        })}
      </div>

      <PipelineOutcomeBar
        outcome={outcome}
        hasUnknownInherited={hasUnknownInherited}
      />

      <StepLibrary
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
      />
    </div>
  );
}
