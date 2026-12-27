import type {
  DagStepDefinition,
  FileKind,
  JobPreset,
  PipelinePreset,
  PipelineStep,
} from '@/api/schemas';
import { resolveProcessorType, type ProcessorType } from './constants';
import {
  fileEffects,
  removesFiles,
  type FileEffects,
  type PipelineFile,
} from './processor-file-effects';
import { findPresetByName } from './workflows/preset-lookup';

const MAX_WORKFLOW_DEPTH = 4;

export interface ResolvedStepDetails {
  processor: ProcessorType | null;
  rawProcessor: string | null;
  config: Record<string, unknown>;
  preset: JobPreset | null;
}

/** Resolves an inline or preset step to its effective processor type and config object. */
export function resolveStepDetails(
  step: PipelineStep,
  presets: readonly JobPreset[],
): ResolvedStepDetails {
  if (step.type === 'inline') {
    return {
      processor: resolveProcessorType(step.processor) ?? null,
      rawProcessor: step.processor,
      config: step.config ?? {},
      preset: null,
    };
  }
  const preset =
    step.type === 'preset' ? findPresetByName(presets, step.name) : null;
  return {
    processor: preset ? (resolveProcessorType(preset.processor) ?? null) : null,
    rawProcessor: preset?.processor ?? null,
    config: preset?.config ?? {},
    preset,
  };
}

/** The effects of every step in `step`: one for an action, and those of a workflow's own steps. */
export function stepEffects(
  step: PipelineStep,
  presets: readonly JobPreset[],
  workflows: readonly PipelinePreset[] = [],
  enclosing: readonly string[] = [],
): FileEffects[] {
  if (step.type === 'workflow') {
    const inner = resolveWorkflowSteps(step.name, workflows, enclosing);
    return (inner ?? []).flatMap((innerStep) =>
      stepEffects(innerStep.step, presets, workflows, [
        ...enclosing,
        step.name,
      ]),
    );
  }
  const { processor, config } = resolveStepDetails(step, presets);
  return processor ? [fileEffects(processor, config)] : [];
}

/**
 * True when a step deletes or moves local files, as its main action or through an option such as
 * `remove_input_on_success`.
 */
export function isDestructiveStep(
  step: PipelineStep,
  presets: readonly JobPreset[],
  workflows: readonly PipelinePreset[] = [],
): boolean {
  return stepEffects(step, presets, workflows).some(removesFiles);
}

/** The steps of the workflow `name`, or null when it is unknown or already being expanded. */
function resolveWorkflowSteps(
  name: string,
  workflows: Simulation['workflows'],
  enclosing: readonly string[],
): readonly DagStepDefinition[] | null {
  if (enclosing.length >= MAX_WORKFLOW_DEPTH || enclosing.includes(name)) {
    return null;
  }
  return findPresetByName(workflows, name)?.dag.steps ?? null;
}

/** What one step did in a simulated run. */
export interface StepRun {
  processor: ProcessorType;
  effects: FileEffects;
  /** The files it worked on. */
  worked: PipelineFile[];
  removed: PipelineFile[];
}

export interface Simulation {
  presets: readonly JobPreset[];
  workflows: readonly Pick<PipelinePreset, 'name' | 'dag'>[];
  /** Whether one run handles all parts of a stream, or a single part. */
  parts: 'one' | 'all';
  /** Every file so far, in the order they came to be. */
  files: PipelineFile[];
  /** Every step run so far, in execution order. */
  runs: StepRun[];
}

export interface StepsResult {
  /** What the next stage receives: `last` and the files of steps set to send theirs on as well. */
  outputs: PipelineFile[];
  /** What the steps nothing depends on hand on, also to the steps after an embedded workflow. */
  last: PipelineFile[];
  /** What the steps set to send their files on hand on, wherever they stand. */
  flagged: PipelineFile[];
  /** What each step hands to the steps after it. */
  byStepId: Map<string, PipelineFile[]>;
}

/**
 * Follows `inputs` through one run of `steps`, the way the backend's preview simulator does: a
 * step without dependencies gets the inputs, any other step gets what the steps it depends on hand
 * on, and nobody gets a file that is already gone. A step that cannot be resolved hands on what it
 * receives.
 */
export function simulateSteps(
  steps: readonly DagStepDefinition[],
  inputs: readonly PipelineFile[],
  simulation: Simulation,
  enclosing: readonly string[] = [],
): StepsResult {
  const byStepId = new Map<string, PipelineFile[]>();
  const ordered = topologicalOrder(steps);
  const parents = new Set(steps.flatMap((step) => step.depends_on ?? []));
  const last: PipelineFile[] = [];
  const flagged: PipelineFile[] = [];

  for (const { id, step, depends_on, pass_to_next_stage } of ordered) {
    const received = unique(
      depends_on?.length
        ? depends_on.flatMap((parent) => byStepId.get(parent) ?? [])
        : inputs,
    ).filter(isPresent);

    if (step.type === 'workflow') {
      const inner = resolveWorkflowSteps(
        step.name,
        simulation.workflows,
        enclosing,
      );
      const result =
        inner &&
        simulateSteps(inner, received, simulation, [...enclosing, step.name]);
      byStepId.set(id, result?.last ?? received);
      flagged.push(...(result?.flagged ?? []));
    } else {
      const { processor, config } = resolveStepDetails(
        step,
        simulation.presets,
      );
      byStepId.set(
        id,
        processor
          ? runProcessor(processor, config, received, simulation)
          : received,
      );
    }

    const handedOn = byStepId.get(id) ?? [];
    if (!parents.has(id)) last.push(...handedOn);
    if (pass_to_next_stage) flagged.push(...handedOn);
  }

  return {
    byStepId,
    outputs: unique([...last, ...flagged]).filter(isPresent),
    last: unique(last).filter(isPresent),
    flagged: unique(flagged).filter(isPresent),
  };
}

function runProcessor(
  processor: ProcessorType,
  config: Record<string, unknown>,
  allReceived: readonly PipelineFile[],
  simulation: Simulation,
): PipelineFile[] {
  const effects = fileEffects(processor, config);
  const received =
    processor === 'merge' ? withoutReplacedVideos(allReceived) : allReceived;

  const { needs } = effects;
  const canWork =
    !needs ||
    received.some((file) => file.kind === 'any' || isOfKind(file, needs));
  const matching = received.filter((file) => worksOn(effects, file));
  // A single part is not merged: it goes on as it is.
  const onlyPart =
    processor === 'merge' &&
    simulation.parts === 'one' &&
    matching.length === 1;
  const worked = canWork && !onlyPart ? matching : [];

  const written: PipelineFile[] = [];
  if (effects.writes && worked.length > 0) {
    for (const input of effects.joins ? worked.slice(0, 1) : worked) {
      written.push({
        // Processors write next to their input.
        folder: input.folder,
        ...effects.writes(input),
        from: effects.joins ? undefined : input,
      });
    }
    simulation.files.push(...written);
  }

  const cloud = effects.sendsTo?.kind === 'cloud' ? effects.sendsTo : null;
  const spared = (file: PipelineFile) =>
    (effects.sparesFilesMadeWithChat === true && file.madeWithChat === true) ||
    (effects.sparesUploadedFiles === true &&
      file.uploadedTo?.some(
        (earlier) =>
          earlier.service === cloud?.service && earlier.target === cloud.target,
      ) === true);
  const removed =
    worked.length > 0
      ? received.filter(
          (file) =>
            isOfKind(file, effects.removes) &&
            // Of the kinds it works on, only the files it really worked on.
            (worked.includes(file) || !isOfKind(file, effects.worksOn)) &&
            !spared(file),
        )
      : [];
  for (const file of removed) file.removed = true;
  if (cloud) {
    for (const file of worked) {
      file.uploadedTo = [...(file.uploadedTo ?? []), cloud];
    }
  }

  simulation.runs.push({ processor, effects, worked, removed });

  const passed = received.filter((file) => {
    if (!isPresent(file) || file.kind === effects.withholds) return false;
    if (effects.handsOn === 'everything') return true;
    return (
      (effects.handsOn === 'skipped' && !worksOn(effects, file)) ||
      // It could not do its work on this one, and hands it on as it is.
      (matching.includes(file) && worked.length === 0)
    );
  });
  return [...written, ...passed];
}

/**
 * Merge joins one video per part. When "Part + chat ready" made one, that is the part; the
 * recording it was made from is neither joined, handed on nor deleted.
 */
function withoutReplacedVideos(
  received: readonly PipelineFile[],
): readonly PipelineFile[] {
  const chosen = received.find(
    (file) => file.kind === 'video' && comesFromPartWithChat(file),
  );
  if (!chosen) return received;
  return received.filter((file) => file.kind !== 'video' || file === chosen);
}

function comesFromPartWithChat(file: PipelineFile): boolean {
  return (
    file.madeWithChat === true ||
    (file.from !== undefined && comesFromPartWithChat(file.from))
  );
}

/** `any` may hold every kind, so it matches a step that works on some of them. */
function worksOn(effects: FileEffects, file: PipelineFile): boolean {
  if (file.kind === 'any') return true;
  return (
    isOfKind(file, effects.worksOn) &&
    (!effects.formats || !file.format || effects.formats.has(file.format))
  );
}

function isOfKind(
  file: PipelineFile,
  kinds: readonly FileKind[] | 'all',
): boolean {
  return kinds === 'all' || (file.kind !== 'any' && kinds.includes(file.kind));
}

export function isPresent(file: PipelineFile): boolean {
  return !file.removed;
}

function unique<T>(items: readonly T[]): T[] {
  return [...new Set(items)];
}

/** Steps after everything they depend on; a cycle is cut where it closes. */
export function topologicalOrder(
  steps: readonly DagStepDefinition[],
): DagStepDefinition[] {
  const byId = new Map(steps.map((step) => [step.id, step]));
  const visited = new Set<string>();
  const ordered: DagStepDefinition[] = [];
  const visit = (step: DagStepDefinition) => {
    if (visited.has(step.id)) return;
    visited.add(step.id);
    for (const parentId of step.depends_on ?? []) {
      const parent = byId.get(parentId);
      if (parent) visit(parent);
    }
    ordered.push(step);
  };
  steps.forEach(visit);
  return ordered;
}
