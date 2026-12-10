import type { I18n } from '@lingui/core';
import { msg } from '@lingui/core/macro';
import type {
  DagStepDefinition,
  FileKind,
  JobPreset,
  PipelinePreset,
  Stage,
} from '@/api/schemas';
import {
  isDestructiveStep,
  resolveStepDetails,
} from '@/components/pipeline/pipeline-outcome';
import { kindLabel } from '@/components/pipeline/stage-fit';
import { findPresetByName } from '../preset-lookup';

/** Reserved React Flow node ID for the synthetic stage-input Start node. */
export const START_NODE_ID = '__start__';

const MAX_WORKFLOW_DEPTH = 4;

/** A file kind (with optional concrete format like `MP4` or `JPG`) flowing along a DAG edge. */
export interface FlowToken {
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
  /** True when this step hands no files to downstream steps (`delete`, cloud `move`, etc.). */
  consumesAll: boolean;
  /** True when this step accepts any file and removes/moves them (`delete`, `copy_move` move, cloud move). */
  consumesInputsDirectly: boolean;
  /** Nearest ancestor producing video/audio, for one-click "Also send …" fix on derivative-only uploads. */
  videoFixSource?: VideoFixSource;
}

export interface DagFileFlow {
  startTokens: FlowToken[];
  byStepId: Map<string, StepFlowInfo>;
}

function asString(value: unknown): string | undefined {
  if (typeof value !== 'string') return undefined;
  const trimmed = value.trim();
  return trimmed ? trimmed : undefined;
}

function asBool(value: unknown): boolean | undefined {
  return typeof value === 'boolean' ? value : undefined;
}

function formatExt(ext: string): string {
  return ext.replace(/^\./, '').toUpperCase();
}

function isMoveOperation(config: Record<string, unknown>): boolean {
  return asString(config.operation)?.toLowerCase() === 'move';
}

function tokenKey(token: FlowToken): string {
  return `${token.kind}:${token.format ?? ''}`;
}

function dedupeTokens(tokens: readonly FlowToken[]): FlowToken[] {
  const seen = new Set<string>();
  const out: FlowToken[] = [];
  for (const token of tokens) {
    const key = tokenKey(token);
    if (!seen.has(key)) {
      seen.add(key);
      out.push(token);
    }
  }
  return out;
}

function topologicalSteps(
  steps: readonly DagStepDefinition[],
): DagStepDefinition[] {
  const byId = new Map(steps.map((s) => [s.id, s]));
  const visited = new Set<string>();
  const ordered: DagStepDefinition[] = [];

  const visit = (step: DagStepDefinition, stack: Set<string>) => {
    if (visited.has(step.id) || stack.has(step.id)) return;
    stack.add(step.id);
    for (const depId of step.depends_on ?? []) {
      const parent = byId.get(depId);
      if (parent) visit(parent, stack);
    }
    stack.delete(step.id);
    visited.add(step.id);
    ordered.push(step);
  };

  for (const step of steps) {
    visit(step, new Set());
  }
  return ordered;
}

/** Arrival tokens entering root steps at `stage`. */
export function stageArrivalTokens(stage: Stage | undefined): FlowToken[] {
  switch (stage) {
    case 'segment':
    case 'paired':
      return [{ kind: 'video' }, { kind: 'chat' }];
    case 'session':
    default:
      return [{ kind: 'any' }];
  }
}

type StepOutputResult = {
  outputs: FlowToken[];
  consumesAll: boolean;
  consumesInputsDirectly: boolean;
};

function flowResult(
  outputs: readonly FlowToken[],
  {
    consumesAll = false,
    consumesInputsDirectly = false,
  }: { consumesAll?: boolean; consumesInputsDirectly?: boolean } = {},
): StepOutputResult {
  return {
    outputs: dedupeTokens(outputs),
    consumesAll,
    consumesInputsDirectly,
  };
}

function stepOutputTokens(
  dagStep: DagStepDefinition,
  received: readonly FlowToken[],
  presets: readonly JobPreset[],
  workflows: readonly PipelinePreset[],
  stage: Stage | undefined,
  seenWorkflows = new Set<string>(),
): StepOutputResult {
  if (dagStep.step.type === 'workflow') {
    if (
      seenWorkflows.size >= MAX_WORKFLOW_DEPTH ||
      seenWorkflows.has(dagStep.step.name)
    ) {
      return flowResult([{ kind: 'any' }]);
    }
    const wf = findPresetByName(workflows, dagStep.step.name);
    if (!wf || wf.dag.steps.length === 0) {
      return flowResult([{ kind: 'any' }]);
    }
    const nextSeen = new Set(seenWorkflows);
    nextSeen.add(dagStep.step.name);
    return computeInnerOutputs(
      wf.dag.steps,
      received,
      presets,
      workflows,
      stage,
      nextSeen,
    );
  }

  const { processor, config } = resolveStepDetails(dagStep.step, presets);
  if (!processor) {
    return flowResult(received.length > 0 ? received : [{ kind: 'any' }]);
  }

  const hasKind = (kind: FileKind) =>
    received.some((t) => t.kind === 'any' || t.kind === kind);
  const nonMatching = (kinds: readonly FileKind[]) =>
    received.filter((t) => t.kind !== 'any' && !kinds.includes(t.kind));

  switch (processor) {
    case 'remux': {
      const fmt = asString(config.format);
      const out: FlowToken[] = [];
      if (hasKind('video')) {
        out.push({ kind: 'video', format: fmt ? formatExt(fmt) : 'MP4' });
      }
      if (hasKind('audio')) {
        out.push({ kind: 'audio', format: fmt ? formatExt(fmt) : undefined });
      }
      // `remux` passes skipped non-media files (e.g. chat) downstream.
      out.push(...nonMatching(['video', 'audio']));
      return flowResult(out);
    }
    case 'merge': {
      const fmt = asString(config.format);
      const out: FlowToken[] = [];
      if (hasKind('video')) {
        out.push({ kind: 'video', format: fmt ? formatExt(fmt) : 'MP4' });
      }
      if (asBool(config.passthrough_non_video) !== false) {
        out.push(...nonMatching(['video']));
      }
      return flowResult(out);
    }
    case 'thumbnail': {
      const out: FlowToken[] = [];
      if (hasKind('video')) out.push({ kind: 'image', format: 'JPG' });
      out.push(...nonMatching(['video']));
      return flowResult(out);
    }
    case 'audio_extract': {
      const rawFmt = asString(config.format)?.toLowerCase();
      const fmt = rawFmt === 'aac' ? 'M4A' : rawFmt ? formatExt(rawFmt) : 'MKA';
      const out: FlowToken[] = [];
      if (hasKind('video') || hasKind('audio')) {
        out.push({ kind: 'audio', format: fmt });
      }
      out.push(...nonMatching(['video', 'audio']));
      return flowResult(out);
    }
    case 'danmaku_factory': {
      const out: FlowToken[] = [];
      if (hasKind('chat')) out.push({ kind: 'subtitle', format: 'ASS' });
      if (asBool(config.passthrough_inputs) !== false) {
        const deletesXml = asBool(config.delete_source_xml_on_success) === true;
        out.push(...received.filter((t) => !(deletesXml && t.kind === 'chat')));
      }
      return flowResult(out);
    }
    case 'ass_burnin': {
      const ext = asString(config.output_extension);
      const inputVideoFormat = received.find((t) => t.kind === 'video')?.format;
      const out: FlowToken[] = [];
      if (hasKind('video') && stage !== 'segment') {
        out.push({
          kind: 'video',
          format: ext ? formatExt(ext) : inputVideoFormat,
        });
      }
      if (asBool(config.passthrough_inputs) !== false) {
        const excludeAss =
          asBool(config.exclude_ass_from_passthrough) === true ||
          asBool(config.delete_source_ass_on_success) === true;
        const excludeVideo =
          asBool(config.delete_source_videos_on_success) === true;
        out.push(
          ...received.filter(
            (t) =>
              !(excludeAss && t.kind === 'subtitle') &&
              !(excludeVideo && t.kind === 'video'),
          ),
        );
      }
      return flowResult(out);
    }
    case 'compression': {
      const fmt = asString(config.format)?.toLowerCase();
      return flowResult(
        received.length > 0
          ? [{ kind: 'archive', format: fmt === 'targz' ? 'TAR.GZ' : 'ZIP' }]
          : [],
      );
    }
    case 'rclone':
    case 'rship': {
      const moves = isMoveOperation(config);
      return flowResult(moves ? [] : received, {
        consumesAll: moves,
        consumesInputsDirectly: moves,
      });
    }
    case 'baidupcs':
    case 'aliyunpan':
    case 'clouddrive2': {
      const removes = asBool(config.remove_source_after_upload) === true;
      return flowResult(removes ? [] : received, {
        consumesAll: removes,
        consumesInputsDirectly: removes,
      });
    }
    case 'copy_move':
      return flowResult(received, {
        consumesInputsDirectly: isMoveOperation(config),
      });
    case 'delete':
      return flowResult([], {
        consumesAll: true,
        consumesInputsDirectly: true,
      });
    case 'execute':
      return flowResult([{ kind: 'any' }]);
    case 'metadata':
    default:
      return flowResult(received);
  }
}

function computeInnerOutputs(
  steps: readonly DagStepDefinition[],
  rootTokens: readonly FlowToken[],
  presets: readonly JobPreset[],
  workflows: readonly PipelinePreset[],
  stage: Stage | undefined,
  seenWorkflows: Set<string>,
): {
  outputs: FlowToken[];
  consumesAll: boolean;
  consumesInputsDirectly: boolean;
} {
  const ordered = topologicalSteps(steps);
  const outputsById = new Map<string, FlowToken[]>();
  const hasDependents = new Set<string>();
  for (const s of ordered) {
    for (const dep of s.depends_on ?? []) hasDependents.add(dep);
  }
  let anyConsumesDirectly = false;

  for (const s of ordered) {
    const deps = s.depends_on ?? [];
    const received =
      deps.length === 0
        ? rootTokens
        : dedupeTokens(deps.flatMap((dep) => outputsById.get(dep) ?? []));
    const res = stepOutputTokens(
      s,
      received,
      presets,
      workflows,
      stage,
      seenWorkflows,
    );
    outputsById.set(s.id, res.outputs);
    if (res.consumesInputsDirectly) anyConsumesDirectly = true;
  }

  const leaves = ordered.filter((s) => !hasDependents.has(s.id));
  const leafOutputs = dedupeTokens(
    leaves.flatMap((s) => outputsById.get(s.id) ?? []),
  );
  return {
    outputs: leafOutputs,
    consumesAll: leaves.length > 0 && leafOutputs.length === 0,
    consumesInputsDirectly: anyConsumesDirectly,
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
  const startTokens = stageArrivalTokens(stage);
  const ordered = topologicalSteps(steps);
  const byStepId = new Map<string, StepFlowInfo>();

  for (const dagStep of ordered) {
    const deps = dagStep.depends_on ?? [];
    const received =
      deps.length === 0
        ? startTokens
        : dedupeTokens(
            deps.flatMap((depId) => byStepId.get(depId)?.outputs ?? []),
          );

    const { outputs, consumesAll, consumesInputsDirectly } = stepOutputTokens(
      dagStep,
      received,
      presets,
      workflows,
      stage,
    );
    const destructive = isDestructiveStep(dagStep.step, presets, workflows);

    byStepId.set(dagStep.id, {
      outputs,
      destructive,
      consumesAll,
      consumesInputsDirectly,
    });
  }

  // Attach one-click video ancestor suggestions for steps that receive no video.
  for (const dagStep of ordered) {
    const info = byStepId.get(dagStep.id);
    if (!info) continue;
    const videoFixSource = findVideoAncestorForFix(steps, dagStep.id, byStepId);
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
