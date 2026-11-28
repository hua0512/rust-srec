import type { FieldValues, Path, UseFormReturn } from 'react-hook-form';
import type { DagPipelineDefinition, DagStepDefinition } from '@/api/schemas';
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
 * Writes `steps` into a stage field. Writing steps into an inherited (`null`) override field makes
 * it an override, which is what adding or moving a step there means.
 */
export function writeSlotSteps<TFieldValues extends FieldValues>(
  form: UseFormReturn<TFieldValues>,
  name: Path<TFieldValues>,
  steps: DagStepDefinition[],
  { mode, dagName, emptyValue }: SlotStorage,
): void {
  const dagConfig: DagPipelineDefinition = { name: dagName, steps };
  const value =
    steps.length === 0 && emptyValue === 'null'
      ? null
      : mode === 'json'
        ? JSON.stringify(dagConfig)
        : dagConfig;

  setConfigValue(form, name, value, {
    shouldDirty: true,
    shouldTouch: true,
    shouldValidate: true,
  });
}
