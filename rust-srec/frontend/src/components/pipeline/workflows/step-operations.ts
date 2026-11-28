import type { DagStepDefinition, PipelineStep } from '@/api/schemas';

/** The processor of an inline step, otherwise the preset or workflow it references. */
export function getStepName(step: PipelineStep): string {
  return step.type === 'inline' ? step.processor : step.name;
}

export function createStepId(
  step: PipelineStep,
  steps: DagStepDefinition[],
): string {
  const base = getStepName(step);
  const existingIds = new Set(steps.map((candidate) => candidate.id));
  let suffix = steps.length;

  while (existingIds.has(`${base}-${suffix}`)) {
    suffix += 1;
  }

  return `${base}-${suffix}`;
}

export function replaceStep(
  steps: DagStepDefinition[],
  index: number,
  step: PipelineStep,
): DagStepDefinition[] {
  return steps.map((candidate, candidateIndex) =>
    candidateIndex === index ? { ...candidate, step } : candidate,
  );
}

export function getStepIdError(
  steps: DagStepDefinition[],
  index: number,
  id: string,
): 'empty' | 'duplicate' | null {
  if (!id.trim()) return 'empty';
  return steps.some(
    (step, candidateIndex) => candidateIndex !== index && step.id === id,
  )
    ? 'duplicate'
    : null;
}

export function updateStep(
  steps: DagStepDefinition[],
  index: number,
  replacement: DagStepDefinition,
): DagStepDefinition[] {
  const original = steps[index];
  if (!original || getStepIdError(steps, index, replacement.id)) return steps;

  return steps.map((candidate, candidateIndex) => {
    const step = candidateIndex === index ? replacement : candidate;
    if (
      original.id === replacement.id ||
      !step.depends_on?.includes(original.id)
    )
      return step;
    return {
      ...step,
      depends_on: step.depends_on.map((id) =>
        id === original.id ? replacement.id : id,
      ),
    };
  });
}

export function removeStep(
  steps: DagStepDefinition[],
  id: string,
): DagStepDefinition[] {
  const removedStep = steps.find((step) => step.id === id);
  if (!removedStep) return steps;

  const predecessors = removedStep.depends_on ?? [];

  return steps
    .filter((step) => step.id !== id)
    .map((step) => {
      if (!step.depends_on?.includes(id)) return step;

      return {
        ...step,
        depends_on: [
          ...new Set([
            ...step.depends_on.filter((dependencyId) => dependencyId !== id),
            ...predecessors,
          ]),
        ],
      };
    });
}

/**
 * The step a new one should run after: the leaf when `steps` form one linear chain, otherwise
 * none, so the new step starts as a root instead of guessing a branch.
 */
function chainLeaf(steps: DagStepDefinition[]): string | null {
  if (steps.length === 0) return null;
  const dependents = new Map<string, number>();
  let roots = 0;
  for (const step of steps) {
    const deps = step.depends_on ?? [];
    if (deps.length > 1) return null;
    if (deps.length === 0) roots += 1;
    for (const dep of deps) dependents.set(dep, (dependents.get(dep) ?? 0) + 1);
  }
  if (roots !== 1) return null;
  if ([...dependents.values()].some((count) => count > 1)) return null;
  const leaves = steps.filter((step) => !dependents.has(step.id));
  return leaves.length === 1 ? leaves[0].id : null;
}

/**
 * Appends `dagStep` to another stage's `steps`: after the leaf of a linear chain, otherwise as a
 * new root. Its own dependencies belong to the stage it came from and are dropped, and its id is
 * renamed when the target already uses it.
 */
export function appendStep(
  steps: DagStepDefinition[],
  dagStep: DagStepDefinition,
): DagStepDefinition[] {
  const leaf = chainLeaf(steps);
  const id = steps.some((step) => step.id === dagStep.id)
    ? createStepId(dagStep.step, steps)
    : dagStep.id;
  return [...steps, { ...dagStep, id, depends_on: leaf ? [leaf] : [] }];
}

/**
 * Moves step `id` from one stage's steps to another's. Steps that ran after it in the source
 * stage now run after its own dependencies, and it joins the target as `appendStep` places it.
 * Returns null when the source has no such step.
 */
export function moveStepBetween(
  from: DagStepDefinition[],
  to: DagStepDefinition[],
  id: string,
): { from: DagStepDefinition[]; to: DagStepDefinition[] } | null {
  const moved = from.find((step) => step.id === id);
  if (!moved) return null;
  return { from: removeStep(from, id), to: appendStep(to, moved) };
}
