import type { I18n } from '@lingui/core';
import { msg } from '@lingui/core/macro';
import type {
  DagStepDefinition,
  JobPreset,
  PipelinePreset,
  Stage,
} from '@/api/schemas';
import {
  simulateSteps,
  stepEffects,
  type Simulation,
} from '@/components/pipeline/file-simulation';
import {
  removesFiles,
  type PipelineFile,
} from '@/components/pipeline/processor-file-effects';
import { kindLabel } from '@/components/pipeline/stage-fit';

/** Reserved React Flow node ID for the synthetic stage-input Start node. */
export const START_NODE_ID = '__start__';

/** A file kind (with optional concrete format like `MP4` or `JPG`) flowing along a DAG edge. */
export type FlowToken = Pick<PipelineFile, 'kind' | 'format'>;

export interface VideoFixSource {
  /** Ancestor step ID whose output still carries video/audio media. */
  stepId: string;
  /** Short format label if known (e.g. `"MP4"`), omitted for generic video. */
  format?: string;
}

export interface StepFlowInfo {
  outputs: FlowToken[];
  /** True when this step deletes or moves local files on success. */
  destructive: boolean;
  /** True when this step hands no files to downstream steps (`delete`, cloud `move`, etc.). */
  consumesAll: boolean;
  /** True when this step accepts any file and removes/moves them (`delete`, `copy_move` move, cloud move). */
  consumesInputsDirectly: boolean;
  /** Nearest ancestor producing video/audio, for one-click "Also send …" fix on derivative-only uploads. */
  videoFixSource?: VideoFixSource;
}

/**
 * Whether sending a step's files on would send a video. An embedded workflow sends on only what
 * its own last steps made, so a video that stops inside it needs a change to that workflow.
 */
export function handsOnVideo(info: StepFlowInfo | undefined): boolean {
  return info?.outputs.some(({ kind }) => kind === 'video') === true;
}

export interface DagFileFlow {
  startTokens: FlowToken[];
  byStepId: Map<string, StepFlowInfo>;
}

function tokenKey(token: FlowToken): string {
  return `${token.kind}:${token.format ?? ''}`;
}

function toTokens(files: readonly PipelineFile[]): FlowToken[] {
  const tokens = new Map<string, FlowToken>();
  for (const { kind, format } of files) {
    const token: FlowToken = { kind, format };
    tokens.set(tokenKey(token), token);
  }
  return [...tokens.values()];
}

/** The files that arrive at `stage`, one list for each run of it. */
function stageArrivals(stage: Stage | undefined): PipelineFile[][] {
  const video: PipelineFile = { kind: 'video', video: 'original' };
  switch (stage) {
    case 'segment':
      // "Every part" runs once for the video and once for its chat file.
      return [[video], [{ kind: 'chat' }]];
    case 'paired':
      return [[video, { kind: 'chat' }]];
    default:
      return [[{ kind: 'any' }]];
  }
}

/**
 * Finds the nearest ancestor of `stepId` (excluding direct parents) whose
 * outputs still include video/audio — used to offer a one-click "Also send …"
 * edge fix when an upload step only receives derivatives like a thumbnail.
 */
export function findVideoAncestorForFix(
  steps: readonly DagStepDefinition[],
  targetStepId: string,
  byStepId: ReadonlyMap<string, StepFlowInfo>,
): VideoFixSource | undefined {
  const stepMap = new Map(steps.map((s) => [s.id, s]));
  const target = stepMap.get(targetStepId);
  if (!target) return undefined;
  const directParents = new Set(target.depends_on ?? []);

  // Breadth-first walk backwards from direct parents so the closest transformed
  // video ancestor (e.g. `remux` before `thumbnail`) is chosen first.
  const queue = [...directParents];
  const visited = new Set<string>(queue);

  while (queue.length > 0) {
    const currentId = queue.shift()!;
    const current = stepMap.get(currentId);
    if (!current) continue;
    for (const parentId of current.depends_on ?? []) {
      if (visited.has(parentId)) continue;
      visited.add(parentId);
      if (!directParents.has(parentId)) {
        const info = byStepId.get(parentId);
        const videoToken = info?.outputs.find(
          (t) => t.kind === 'video' || t.kind === 'audio',
        );
        if (videoToken) {
          return {
            stepId: parentId,
            format: videoToken.format,
          };
        }
      }
      queue.push(parentId);
    }
  }
  return undefined;
}

/**
 * Computes per-step output file kinds, destructive flags, and one-click
 * routing fixes across a stage or standalone workflow DAG.
 */
export function computeDagFileFlow({
  steps,
  stage,
  presets,
  workflows = [],
}: {
  steps: readonly DagStepDefinition[];
  stage?: Stage;
  presets: readonly JobPreset[];
  workflows?: readonly PipelinePreset[];
}): DagFileFlow {
  const arrivals = stageArrivals(stage);
  const startTokens = toTokens(arrivals.flat());
  const runs = arrivals.map((files) => {
    const simulation: Simulation = {
      presets,
      workflows,
      parts: stage === 'segment' || stage === 'paired' ? 'one' : 'all',
      files: [...files],
      runs: [],
    };
    return simulateSteps(steps, files, simulation).byStepId;
  });

  const byStepId = new Map<string, StepFlowInfo>();
  for (const { id, step } of steps) {
    const outputs = toTokens(runs.flatMap((byId) => byId.get(id) ?? []));
    const effects = stepEffects(step, presets, workflows);
    byStepId.set(id, {
      outputs,
      destructive: effects.some(removesFiles),
      consumesAll:
        step.type === 'workflow'
          ? effects.length > 0 && outputs.length === 0
          : effects.some(({ removes, writes }) => removes === 'all' && !writes),
      consumesInputsDirectly: effects.some(({ removes }) => removes === 'all'),
    });
  }

  // Attach one-click video ancestor suggestions for steps that receive no video.
  for (const [stepId, info] of byStepId) {
    const videoFixSource = findVideoAncestorForFix(steps, stepId, byStepId);
    if (videoFixSource) {
      info.videoFixSource = videoFixSource;
    }
  }

  return { startTokens, byStepId };
}

const TOKEN_PRIORITY: Record<FlowToken['kind'], number> = {
  video: 0,
  audio: 1,
  image: 2,
  subtitle: 3,
  chat: 4,
  archive: 5,
  other: 6,
  any: 7,
};

function tokenDisplayLabel(token: FlowToken, i18n: I18n): string {
  if (token.format) return token.format;
  if (token.kind === 'any') return i18n._(msg`all files`);
  if (token.kind === 'subtitle') return 'ASS';
  if (token.kind === 'other') return i18n._(msg`file`);
  return kindLabel(i18n, token.kind);
}

/** Concise localised label rendered on a graph edge showing what flows along it. */
export function formatEdgeFlowLabel(
  tokens: readonly FlowToken[],
  options: {
    consumesAll?: boolean;
    fromStart?: boolean;
    stage?: Stage;
    i18n: I18n;
  },
): string {
  const { consumesAll, fromStart, stage, i18n } = options;
  if (consumesAll || tokens.length === 0) {
    return i18n._(msg`nothing`);
  }
  if (fromStart) {
    if (stage === 'segment') return i18n._(msg`video / chat`);
    if (stage === 'paired') return i18n._(msg`video + chat`);
    if (stage === 'session') return i18n._(msg`all files`);
  }
  if (tokens.some((t) => t.kind === 'any')) {
    return i18n._(msg`all files`);
  }
  // Order primary media first (video/MP4 before derivatives/chat) so merged
  // edges never hide the main video behind secondary files.
  const ordered = [...tokens].sort(
    (a, b) => TOKEN_PRIORITY[a.kind] - TOKEN_PRIORITY[b.kind],
  );
  const labels = [...new Set(ordered.map((t) => tokenDisplayLabel(t, i18n)))];
  if (labels.length <= 3) {
    return labels.join(' + ');
  }
  return `${labels.slice(0, 3).join(' + ')} +${labels.length - 3}`;
}
