import type { I18n } from '@lingui/core';
import { msg } from '@lingui/core/macro';
import type {
  DagStepDefinition,
  FileKind,
  PipelinePreviewResponse,
  PreviewFileList,
  PreviewStep,
  Stage,
} from '@/api/schemas';
import { kindLabel } from '@/components/pipeline/stage-fit';

/** Reserved React Flow node ID for the synthetic stage-input Start node. */
export const START_NODE_ID = '__start__';

/** A file kind (with optional concrete format like `MP4` or `JPG`) flowing along a DAG edge. */
export interface FlowToken {
  /** `any` stands for files that cannot be told in advance. */
  kind: FileKind | 'any';
  format?: string;
}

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
  /** True when this step receives files but hands none to the steps after it. */
  consumesAll: boolean;
  /** True when this step takes files away without making new ones (`delete`, any move). */
  takesFilesAway: boolean;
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

function tokenKey(token: FlowToken): string {
  return `${token.kind}:${token.format ?? ''}`;
}

function toTokens(
  lists: readonly PreviewFileList[],
  { files }: PipelinePreviewResponse,
): FlowToken[] {
  const tokens = new Map<string, FlowToken>();
  for (const position of lists.flatMap((list) => list.files)) {
    const { kind, format } = files[position];
    const token: FlowToken = {
      kind,
      format: format ? format.toUpperCase() : undefined,
    };
    tokens.set(tokenKey(token), token);
  }
  return [...tokens.values()];
}

/** What the simulated steps a submitted step stands for did: itself, or those of a workflow. */
function flowOf(
  steps: readonly PreviewStep[],
  simulation: PipelinePreviewResponse,
): StepFlowInfo {
  const followed = new Set(steps.flatMap((step) => step.depends_on));
  const last = steps.filter((step) => !followed.has(step.id));
  const outputs = last.some((step) => step.outputs_unknown)
    ? [{ kind: 'any' as const }]
    : toTokens(
        last.map((step) => step.files.handed_on),
        simulation,
      );
  return {
    outputs,
    destructive: steps.some((step) => step.removes_local),
    consumesAll:
      outputs.length === 0 &&
      steps.some((step) => step.files.received.total > 0),
    takesFilesAway: steps.some(
      (step) =>
        step.files.removed.total > 0 &&
        step.files.written.files.every(
          (position) => simulation.files[position].is_copy,
        ),
    ),
  };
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
 * What each of `steps` does with files when they run at `stage` in `simulation`, by step ID. Steps
 * the simulation does not cover yet are left out.
 */
export function dagFileFlow(
  steps: readonly DagStepDefinition[],
  stage: Stage,
  simulation: PipelinePreviewResponse | undefined,
): Map<string, StepFlowInfo> {
  const byStepId = new Map<string, StepFlowInfo>();
  const simulated =
    simulation?.stages.find((candidate) => candidate.stage === stage)?.steps ??
    [];
  if (!simulation) return byStepId;
  for (const { id } of steps) {
    const own = simulated.filter((step) => step.submitted_id === id);
    if (own.length > 0) byStepId.set(id, flowOf(own, simulation));
  }

  // Attach one-click video ancestor suggestions for steps that receive no video.
  for (const [stepId, info] of byStepId) {
    const videoFixSource = findVideoAncestorForFix(steps, stepId, byStepId);
    if (videoFixSource) info.videoFixSource = videoFixSource;
  }
  return byStepId;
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
  if (token.kind === 'any') return i18n._(msg`all files`);
  // Chat files are always XML, which says less than their kind.
  if (token.kind === 'chat') return kindLabel(i18n, token.kind);
  if (token.format) return token.format;
  if (token.kind === 'other') return i18n._(msg`file`);
  return kindLabel(i18n, token.kind);
}

/** Concise localised label of the edge from Start: what arrives at `stage`. */
export function formatStartLabel(stage: Stage | undefined, i18n: I18n): string {
  if (stage === 'segment') return i18n._(msg`video / chat`);
  if (stage === 'paired') return i18n._(msg`video + chat`);
  return i18n._(msg`all files`);
}

/** Concise localised label rendered on a graph edge showing what flows along it. */
export function formatEdgeFlowLabel(
  tokens: readonly FlowToken[],
  i18n: I18n,
): string {
  if (tokens.length === 0) return i18n._(msg`nothing`);
  if (tokens.some((t) => t.kind === 'any')) return i18n._(msg`all files`);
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
