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

/** Reserved synthetic node IDs used by the graph editor that steps cannot claim. */
export const RESERVED_STEP_IDS = new Set(['__start__']);

export function getStepIdError(
  steps: DagStepDefinition[],
  index: number,
  id: string,
): 'empty' | 'duplicate' | 'reserved' | null {
  const trimmed = id.trim();
  if (!trimmed) return 'empty';
  if (RESERVED_STEP_IDS.has(trimmed)) return 'reserved';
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

/** Whether step `id` runs after step `ancestorId`, directly or through other steps. */
export function runsAfter(
  steps: readonly DagStepDefinition[],
  id: string,
  ancestorId: string,
): boolean {
  const byId = new Map(steps.map((step) => [step.id, step]));
  const visited = new Set<string>();
  const pending = [id];
  while (pending.length > 0) {
    for (const parentId of byId.get(pending.pop()!)?.depends_on ?? []) {
      if (parentId === ancestorId) return true;
      if (visited.has(parentId)) continue;
      visited.add(parentId);
      pending.push(parentId);
    }
  }
  return false;
}

/**
 * Makes `targetId` run after `sourceId`. Returns `steps` unchanged when it already does so
 * directly, or when the two would wait for each other.
 */
export function addStepDependency(
  steps: DagStepDefinition[],
  targetId: string,
  sourceId: string,
): DagStepDefinition[] {
  if (targetId === sourceId || runsAfter(steps, sourceId, targetId)) {
    return steps;
  }
  if (!steps.some((step) => step.id === sourceId)) return steps;
  let changed = false;
  const next = steps.map((step) => {
    if (step.id !== targetId) return step;
    const current = step.depends_on ?? [];
    if (current.includes(sourceId)) return step;
    changed = true;
    return {
      ...step,
      depends_on: [...current, sourceId],
    };
  });
  return changed ? next : steps;
}

/** Sends the files of step `id` to the next stage as well. */
export function passToNextStage(
  steps: DagStepDefinition[],
  id: string,
): DagStepDefinition[] {
  return steps.map((step) =>
    step.id === id ? { ...step, pass_to_next_stage: true } : step,
  );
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
 * Returns `steps` ordered from root to leaf when they form a single linear chain
 * (or `[]` when empty), or `null` for branching, multi-root, cyclic, or
 * disconnected graphs.
 */
export function orderLinearChain(
  steps: DagStepDefinition[],
): DagStepDefinition[] | null {
  if (steps.length === 0) return [];

  const byId = new Map<string, DagStepDefinition>();
  const childOf = new Map<string, DagStepDefinition>();
  let root: DagStepDefinition | null = null;

  for (const step of steps) {
    if (byId.has(step.id)) return null;
    byId.set(step.id, step);
  }

  for (const step of steps) {
    const deps = step.depends_on ?? [];
    if (deps.length > 1) return null;
    if (deps.length === 0) {
      if (root !== null) return null;
      root = step;
      continue;
    }
    const parentId = deps[0];
    if (!byId.has(parentId) || childOf.has(parentId)) return null;
    childOf.set(parentId, step);
  }

  if (!root) return null;

  const ordered: DagStepDefinition[] = [];
  let cursor: DagStepDefinition | undefined = root;
  while (cursor && ordered.length < steps.length) {
    ordered.push(cursor);
    cursor = childOf.get(cursor.id);
  }

  return ordered.length === steps.length ? ordered : null;
}

/** Rewrites `depends_on` so `steps` execute sequentially in array order. */
function linkLinearChain(steps: DagStepDefinition[]): DagStepDefinition[] {
  return steps.map((step, index) => ({
    ...step,
    depends_on: index === 0 ? [] : [steps[index - 1].id],
  }));
}

/**
 * Makes a linear chain run its steps in the order of `ids`. Returns `steps` unchanged when the
 * graph is not a linear chain, or `ids` are not the ids of its steps.
 */
export function arrangeLinearChain(
  steps: DagStepDefinition[],
  ids: readonly string[],
): DagStepDefinition[] {
  const ordered = orderLinearChain(steps);
  if (!ordered || ordered.length !== ids.length) return steps;
  const byId = new Map(ordered.map((step) => [step.id, step]));
  const next = [...new Set(ids)].flatMap((id) => byId.get(id) ?? []);
  return next.length === ordered.length ? linkLinearChain(next) : steps;
}

/**
 * Reorders a linear chain by moving the step at `fromIndex` (in execution order)
 * to `toIndex`. Returns `steps` unchanged when the graph is not a linear chain or
 * indices are out of range.
 */
export function reorderLinearChain(
  steps: DagStepDefinition[],
  fromIndex: number,
  toIndex: number,
): DagStepDefinition[] {
  const ids = orderLinearChain(steps)?.map((step) => step.id) ?? [];
  if (
    fromIndex === toIndex ||
    fromIndex < 0 ||
    toIndex < 0 ||
    fromIndex >= ids.length ||
    toIndex >= ids.length
  ) {
    return steps;
  }
  const [moved] = ids.splice(fromIndex, 1);
  ids.splice(toIndex, 0, moved);
  return arrangeLinearChain(steps, ids);
}

/**
 * The step a new one should run after: the leaf when `steps` form one linear chain, otherwise
 * none, so the new step starts as a root instead of guessing a branch.
 */
function chainLeaf(steps: DagStepDefinition[]): string | null {
  const ordered = orderLinearChain(steps);
  return ordered && ordered.length > 0 ? ordered[ordered.length - 1].id : null;
}

/**
 * Appends `dagStep` to `steps`: after the leaf of a linear chain, otherwise as a new root. Its own
 * dependencies, which belong to the stage it came from, are dropped, and its id is renamed when
 * `steps` already use it.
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
 * Inserts `dagStep` into a linear chain at `targetIndex` (clamped), renaming its id if needed
 * and rewriting `depends_on` to preserve the linear sequence. Falls back to `appendStep` when
 * `steps` is not a linear chain.
 */
export function insertStepAt(
  steps: DagStepDefinition[],
  dagStep: DagStepDefinition,
  targetIndex: number,
): DagStepDefinition[] {
  const ordered = orderLinearChain(steps);
  if (!ordered) return appendStep(steps, dagStep);
  const id = ordered.some((step) => step.id === dagStep.id)
    ? createStepId(dagStep.step, ordered)
    : dagStep.id;
  const clamped = Math.max(0, Math.min(targetIndex, ordered.length));
  const next = [...ordered];
  next.splice(clamped, 0, { ...dagStep, id, depends_on: [] });
  return linkLinearChain(next);
}

/**
 * Moves step `id` from one stage's steps to another's. Steps that ran after it in the source
 * stage now run after its own dependencies, and it joins the target at `targetIndex` (for a
 * linear chain) or as `appendStep` places it. Returns null when the source has no such step.
 */
export function moveStepBetween(
  from: DagStepDefinition[],
  to: DagStepDefinition[],
  id: string,
  targetIndex?: number,
): { from: DagStepDefinition[]; to: DagStepDefinition[] } | null {
  const moved = from.find((step) => step.id === id);
  if (!moved) return null;
  return {
    from: removeStep(from, id),
    to:
      targetIndex !== undefined
        ? insertStepAt(to, moved, targetIndex)
        : appendStep(to, moved),
  };
}
