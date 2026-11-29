import type { FieldValues, Path, UseFormReturn } from 'react-hook-form';
import type { DagPipelineDefinition, DagStepDefinition } from '@/api/schemas';
import { moveStepBetween } from '@/components/pipeline/workflows/step-operations';
import { setConfigValue } from './form-path';

/** How a form stores one stage's DAG. See `PipelineConfigAdapter`. */
export interface SlotStorage {
  /** `json` fields keep the DAG as a serialized string; `object` fields hold it as-is. */
  mode: 'json' | 'object';
  /** Name stored inside the DAG definition when steps are written back. */
  dagName: string;
  /** What to write once the last step is removed: `null` to clear the field, or an empty DAG. */
  emptyValue: 'null' | 'dag';
}

/** Shared empty result so a field without steps keeps a stable identity across renders. */
const NO_STEPS: DagStepDefinition[] = [];

/** Reads a field holding either a DAG object or its serialized form. */
export function readSlotSteps(value: unknown): DagStepDefinition[] {
  if (!value) return NO_STEPS;

  let parsed: unknown = value;
  if (typeof value === 'string') {
    try {
      parsed = JSON.parse(value);
    } catch (error) {
      console.warn('Invalid Pipeline data', error);
      return NO_STEPS;
    }
  }

  const steps = (parsed as DagPipelineDefinition | null)?.steps;
  return Array.isArray(steps) ? steps : NO_STEPS;
}

/**
 * The value a stage field stores for `steps`. Writing steps into an inherited (`null`) override
 * field makes it an override, which is what adding or moving a step there means.
 */
export function slotValue(
  steps: DagStepDefinition[],
  { mode, dagName, emptyValue }: SlotStorage,
): unknown {
  if (steps.length === 0 && emptyValue === 'null') return null;
  const dagConfig: DagPipelineDefinition = { name: dagName, steps };
  return mode === 'json' ? JSON.stringify(dagConfig) : dagConfig;
}

/**
 * Whether a stage field inherits its steps: an override field (one that clears to `null`) with no
 * value. Writing any step there replaces everything it inherited.
 */
export function slotInherits(
  value: unknown,
  { emptyValue }: Pick<SlotStorage, 'emptyValue'>,
): boolean {
  return (
    emptyValue === 'null' &&
    (value === null || value === undefined || value === '')
  );
}

/** The raw values of the two stage fields a step moves between. */
export interface SlotPair {
  from: unknown;
  to: unknown;
}

/**
 * The field values after moving step `stepId` from one stage to another (see `moveStepBetween`),
 * or null when the source has no such step. `replacesInherited` is set when the target inherited its steps, which stop
 * applying once it holds the moved step.
 */
export function planStepMove(
  previous: SlotPair,
  stepId: string,
  storage: { from: SlotStorage; to: SlotStorage },
  targetIndex?: number,
): (SlotPair & { replacesInherited: boolean }) | null {
  const moved = moveStepBetween(
    readSlotSteps(previous.from),
    readSlotSteps(previous.to),
    stepId,
    targetIndex,
  );
  if (!moved) return null;
  return {
    from: slotValue(moved.from, storage.from),
    to: slotValue(moved.to, storage.to),
    replacesInherited: slotInherits(previous.to, storage.to),
  };
}

/** Structural equality for raw slot values (form writes clone objects). */
export function sameSlotValue(a: unknown, b: unknown): boolean {
  return a === b || JSON.stringify(a ?? null) === JSON.stringify(b ?? null);
}

/**
 * The values Undo restores: the raw values from before the move, so an inherited stage goes back
 * to inheriting. Null when either field was edited after the move, since restoring then would
 * throw that edit away.
 */
export function undoStepMove(
  current: SlotPair,
  moved: SlotPair,
  previous: SlotPair,
): SlotPair | null {
  return sameSlotValue(current.from, moved.from) &&
    sameSlotValue(current.to, moved.to)
    ? previous
    : null;
}

/** Writes `steps` into a stage field; see `slotValue`. */
export function writeSlotSteps<TFieldValues extends FieldValues>(
  form: UseFormReturn<TFieldValues>,
  name: Path<TFieldValues>,
  steps: DagStepDefinition[],
  storage: SlotStorage,
): void {
  setConfigValue(form, name, slotValue(steps, storage), {
    shouldDirty: true,
    shouldTouch: true,
    shouldValidate: true,
  });
}
