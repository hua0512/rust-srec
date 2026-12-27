import type { DagStepDefinition, ProcessorContract } from '@/api/schemas';
import { resolveProcessorType } from '@/components/pipeline/constants';
import { findContract } from '@/components/pipeline/stage-fit';

// Build a preset-name -> processor lookup from the job preset list.
export function buildPresetProcessorMap(
  presets: { name: string; processor: string }[] | undefined,
): Map<string, string> {
  const map = new Map<string, string>();
  for (const p of presets ?? []) map.set(p.name, p.processor);
  return map;
}

// Resolve a step to its processor: inline steps carry it directly; preset steps are looked up in
// the name -> processor map; workflow steps expand into their own steps later and are skipped.
function resolveStepProcessor(
  step: DagStepDefinition | null | undefined,
  presetProcessorByName: Map<string, string>,
): string | null {
  const st = step?.step;
  if (!st) return null;
  if (st.type === 'inline') return st.processor;
  if (st.type === 'preset') return presetProcessorByName.get(st.name) ?? null;
  return null;
}

function isDelete(processor: string | null): boolean {
  return processor !== null && resolveProcessorType(processor) === 'delete';
}

// For a delete step, the ids of its dependencies that write new files. A step receives what the
// steps it depends on hand on, so the delete removes those files, not the original recording;
// options such as `remove_input_on_success` are what delete a source. Empty unless `step` is a
// delete step with at least one such dependency, and while `contracts` are not known.
export function getTransformDependencyIds(
  step: DagStepDefinition,
  allSteps: DagStepDefinition[],
  presetProcessorByName: Map<string, string>,
  contracts: readonly ProcessorContract[] | undefined,
): string[] {
  if (!isDelete(resolveStepProcessor(step, presetProcessorByName))) return [];
  return (step.depends_on ?? []).filter((depId) => {
    const depProc = resolveStepProcessor(
      allSteps.find((s) => s.id === depId),
      presetProcessorByName,
    );
    return (
      depProc !== null &&
      findContract(contracts, depProc)?.writes_files === true
    );
  });
}

// Step ids that are delete steps wired directly after a step that writes new files (a data-loss
// risk).
export function getDeleteAfterTransformStepIds(
  steps: DagStepDefinition[],
  presetProcessorByName: Map<string, string>,
  contracts: readonly ProcessorContract[] | undefined,
): Set<string> {
  const ids = new Set<string>();
  for (const step of steps) {
    if (
      getTransformDependencyIds(step, steps, presetProcessorByName, contracts)
        .length > 0
    ) {
      ids.add(step.id);
    }
  }
  return ids;
}

// Whether `step` may be a delete step that removes files an earlier step made, without the presets
// or `contracts` known that would tell.
export function hasUnresolvedDeleteRisk(
  step: DagStepDefinition,
  allSteps: DagStepDefinition[],
  presetProcessorByName: Map<string, string>,
  contracts: readonly ProcessorContract[] | undefined,
): boolean {
  if (!step.depends_on?.length) return false;
  const processor = resolveStepProcessor(step, presetProcessorByName);
  if (step.step.type === 'preset' && processor === null) return true;
  if (!isDelete(processor)) return false;
  return (
    !contracts ||
    step.depends_on.some((id) => {
      const dependency = allSteps.find((candidate) => candidate.id === id);
      return (
        !dependency ||
        (dependency.step.type === 'preset' &&
          resolveStepProcessor(dependency, presetProcessorByName) === null)
      );
    })
  );
}
