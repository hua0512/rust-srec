import type {
  DagStepDefinition,
  JobPreset,
  PipelinePreset,
  PipelineStep,
  Stage,
} from '@/api/schemas';
import { resolveProcessorType, type ProcessorType } from './constants';
import { findPresetByName } from './workflows/preset-lookup';

export interface ResolvedStepDetails {
  processor: ProcessorType | null;
  rawProcessor: string | null;
  config: Record<string, unknown>;
  preset: JobPreset | null;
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

const MAX_WORKFLOW_DEPTH = 4;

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
  if (step.type === 'preset') {
    const preset = findPresetByName(presets, step.name);
    if (!preset) {
      return {
        processor: null,
        rawProcessor: null,
        config: {},
        preset: null,
      };
    }
    return {
      processor: resolveProcessorType(preset.processor) ?? null,
      rawProcessor: preset.processor,
      config: preset.config ?? {},
      preset,
    };
  }
  return { processor: null, rawProcessor: null, config: {}, preset: null };
}

/**
 * True when a step deletes or moves local files (either as its primary action
 * or via an option like `remove_input_on_success`). Used both for loud
 * destructive styling on step cards and for the outcome summary.
 */
export function isDestructiveStep(
  step: PipelineStep,
  presets: readonly JobPreset[],
  workflows: readonly PipelinePreset[] = [],
  seenWorkflows = new Set<string>(),
): boolean {
  if (step.type === 'workflow') {
    if (
      seenWorkflows.size >= MAX_WORKFLOW_DEPTH ||
      seenWorkflows.has(step.name)
    ) {
      return false;
    }
    const workflow = findPresetByName(workflows, step.name);
    if (!workflow) return false;
    const nextSeen = new Set(seenWorkflows);
    nextSeen.add(step.name);
    return workflow.dag.steps.some((inner) =>
      isDestructiveStep(inner.step, presets, workflows, nextSeen),
    );
  }

  const { processor, config } = resolveStepDetails(step, presets);
  if (!processor) return false;

  switch (processor) {
    case 'delete':
      return true;
    case 'rclone':
    case 'rship':
    case 'copy_move':
      return isMoveOperation(config);
    case 'baidupcs':
    case 'aliyunpan':
    case 'clouddrive2':
      return asBool(config.remove_source_after_upload) === true;
    case 'remux':
    case 'merge':
    case 'metadata':
      return asBool(config.remove_input_on_success) === true;
    case 'danmaku_factory':
      return asBool(config.delete_source_xml_on_success) === true;
    case 'ass_burnin':
      return (
        asBool(config.delete_source_videos_on_success) === true ||
        asBool(config.delete_source_ass_on_success) === true
      );
    default:
      return false;
  }
}

export type LocalArtifact =
  | { kind: 'original_video' }
  | { kind: 'converted_video'; format?: string }
  | { kind: 'merged_video'; format?: string }
  | { kind: 'burned_video'; format?: string }
  | { kind: 'thumbnail' }
  | { kind: 'audio'; format?: string }
  | { kind: 'chat_xml' }
  | { kind: 'subtitles_ass' }
  | { kind: 'archive'; format: 'ZIP' | 'TAR.GZ' };

export type OutputDestination =
  | {
      kind: 'cloud';
      service: 'rclone' | 'rship' | 'baidupcs' | 'aliyunpan' | 'clouddrive2';
      target?: string;
    }
  | { kind: 'folder'; target?: string };

export type RemovedItem =
  | 'original_video'
  | 'source_parts'
  | 'source_chat_xml'
  | 'source_subtitles'
  | 'local_after_upload'
  | 'local_moved_to_folder'
  | 'previous_outputs';

export interface PipelineOutcome {
  /** True when none of the three stages have effective steps. */
  isEmpty: boolean;
  /** True when Stage ② has steps that are skipped because Record Danmu is off or unsupported. */
  pairedSkipped: boolean;
  /** Files expected to remain in the local output folder after all active stages finish. */
  keptLocal: LocalArtifact[];
  /** Cloud or folder destinations receiving files. */
  destinations: OutputDestination[];
  /** Local files removed during post-processing. */
  removedLocally: RemovedItem[];
  /** True when any active stage runs an `execute` step whose side effects cannot be predicted. */
  hasCustomCommand: boolean;
}

interface ExpandedStep {
  id: string;
  processor: ProcessorType;
  config: Record<string, unknown>;
  /** Direct upstream step IDs in the expanded stage DAG (used to check if `delete` follows an upload). */
  dependsOn: string[];
}

/**
 * Expands a stage's DAG steps into an approximate execution order, recursively
 * unfolding `workflow` steps up to depth 4 so built-in workflows summarize
 * accurately alongside individual preset/inline steps.
 */
function expandStageSteps(
  steps: readonly DagStepDefinition[],
  presets: readonly JobPreset[],
  workflows: readonly PipelinePreset[],
  seenWorkflows = new Set<string>(),
  idPrefix = '',
): ExpandedStep[] {
  const ordered = topologicalOrder(steps);
  const expanded: ExpandedStep[] = [];
  const leafIdsByStep = new Map<string, string[]>();

  const resolveDeps = (deps: readonly string[] | undefined): string[] =>
    (deps ?? []).flatMap(
      (depId) => leafIdsByStep.get(depId) ?? [`${idPrefix}${depId}`],
    );

  for (const dagStep of ordered) {
    const qualifiedId = `${idPrefix}${dagStep.id}`;
    if (dagStep.step.type === 'workflow') {
      if (
        seenWorkflows.size >= MAX_WORKFLOW_DEPTH ||
        seenWorkflows.has(dagStep.step.name)
      ) {
        continue;
      }
      const workflow = findPresetByName(workflows, dagStep.step.name);
      if (!workflow) continue;
      const nextSeen = new Set(seenWorkflows);
      nextSeen.add(dagStep.step.name);
      const innerSteps = expandStageSteps(
        workflow.dag.steps,
        presets,
        workflows,
        nextSeen,
        `${qualifiedId}__`,
      );
      const parentDeps = resolveDeps(dagStep.depends_on);
      for (const inner of innerSteps) {
        if (inner.dependsOn.length === 0 && parentDeps.length > 0) {
          inner.dependsOn = parentDeps;
        }
      }
      const innerDeps = new Set(innerSteps.flatMap((inner) => inner.dependsOn));
      const leaves = innerSteps
        .filter((inner) => !innerDeps.has(inner.id))
        .map((inner) => inner.id);
      leafIdsByStep.set(dagStep.id, leaves);
      expanded.push(...innerSteps);
      continue;
    }

    const { processor, config } = resolveStepDetails(dagStep.step, presets);
    if (processor) {
      leafIdsByStep.set(dagStep.id, [qualifiedId]);
      expanded.push({
        id: qualifiedId,
        processor,
        config,
        dependsOn: resolveDeps(dagStep.depends_on),
      });
    }
  }

  return expanded;
}

function topologicalOrder(
  steps: readonly DagStepDefinition[],
): DagStepDefinition[] {
  const byId = new Map(steps.map((step) => [step.id, step]));
  const visited = new Set<string>();
  const result: DagStepDefinition[] = [];

  const visit = (step: DagStepDefinition, stack: Set<string>) => {
    if (visited.has(step.id) || stack.has(step.id)) return;
    stack.add(step.id);
    for (const depId of step.depends_on ?? []) {
      const dep = byId.get(depId);
      if (dep) visit(dep, stack);
    }
    stack.delete(step.id);
    visited.add(step.id);
    result.push(step);
  };

  for (const step of steps) {
    visit(step, new Set());
  }
  return result;
}

const VIDEO_ARTIFACT_KINDS = new Set<LocalArtifact['kind']>([
  'original_video',
  'converted_video',
  'merged_video',
  'burned_video',
]);

function artifactKindFromKey(key: string): LocalArtifact['kind'] {
  const idx = key.indexOf(':');
  return (idx === -1 ? key : key.slice(0, idx)) as LocalArtifact['kind'];
}

export function artifactKey(artifact: LocalArtifact): string {
  return 'format' in artifact
    ? `${artifact.kind}:${artifact.format ?? ''}`
    : artifact.kind;
}

export function destinationKey(dest: OutputDestination): string {
  return dest.kind === 'cloud'
    ? `cloud:${dest.service}:${dest.target ?? ''}`
    : `folder:${dest.target ?? ''}`;
}

/**
 * Derives a plain-language "You end up with / Removed locally" summary across
 * all three post-processing stages from processor contracts and step configs.
 */
export function computePipelineOutcome({
  stages,
  recordDanmuOn,
  danmuUnsupported,
  presets,
  workflows = [],
}: {
  stages: Record<Stage, readonly DagStepDefinition[]>;
  recordDanmuOn: boolean | undefined;
  danmuUnsupported?: boolean;
  presets: readonly JobPreset[];
  workflows?: readonly PipelinePreset[];
}): PipelineOutcome {
  const isEmpty =
    stages.segment.length === 0 &&
    stages.paired.length === 0 &&
    stages.session.length === 0;

  const chatAvailable = !danmuUnsupported && recordDanmuOn !== false;
  const pairedSkipped = stages.paired.length > 0 && !chatAvailable;

  if (isEmpty) {
    return {
      isEmpty: true,
      pairedSkipped: false,
      keptLocal: chatAvailable
        ? [{ kind: 'original_video' }, { kind: 'chat_xml' }]
        : [{ kind: 'original_video' }],
      destinations: [],
      removedLocally: [],
      hasCustomCommand: false,
    };
  }

  const localMap = new Map<string, LocalArtifact>();
  const addLocal = (artifact: LocalArtifact) => {
    localMap.set(artifactKey(artifact), artifact);
  };
  const removeLocalKind = (kind: LocalArtifact['kind']) => {
    for (const [key, value] of localMap.entries()) {
      if (value.kind === kind) localMap.delete(key);
    }
  };

  addLocal({ kind: 'original_video' });
  if (chatAvailable) {
    addLocal({ kind: 'chat_xml' });
  }

  const destMap = new Map<string, OutputDestination>();
  const addDest = (dest: OutputDestination) => {
    destMap.set(destinationKey(dest), dest);
  };

  const removedSet = new Set<RemovedItem>();
  let hasCustomCommand = false;

  const activeStages: Stage[] = pairedSkipped
    ? ['segment', 'session']
    : ['segment', 'paired', 'session'];

  const isUploadProcessor = (proc: ProcessorType | undefined) =>
    proc === 'rclone' ||
    proc === 'rship' ||
    proc === 'baidupcs' ||
    proc === 'aliyunpan' ||
    proc === 'clouddrive2';

  for (const stage of activeStages) {
    const expanded = expandStageSteps(stages[stage], presets, workflows);
    const processorById = new Map(
      expanded.map((step) => [step.id, step.processor]),
    );
    const stageEntryKeys = new Set(localMap.keys());
    const outputsById = new Map<string, Set<string>>();

    for (const { id, processor, config, dependsOn } of expanded) {
      const received =
        dependsOn.length === 0
          ? new Set(stageEntryKeys)
          : new Set(
              dependsOn.flatMap((depId) => [...(outputsById.get(depId) ?? [])]),
            );
      const hasVideo = [...received].some((key) =>
        VIDEO_ARTIFACT_KINDS.has(artifactKindFromKey(key)),
      );
      const nonVideoKeys = [...received].filter(
        (key) => !VIDEO_ARTIFACT_KINDS.has(artifactKindFromKey(key)),
      );
      const deleteReceivedFromLocal = () => {
        for (const key of received) {
          localMap.delete(key);
        }
      };

      switch (processor) {
        case 'remux': {
          const fmt = asString(config.format);
          const out = new Set(nonVideoKeys);
          if (hasVideo) {
            const art: LocalArtifact = {
              kind: 'converted_video',
              format: fmt ? formatExt(fmt) : undefined,
            };
            addLocal(art);
            out.add(artifactKey(art));
            if (asBool(config.remove_input_on_success)) {
              removeLocalKind('original_video');
              removedSet.add('original_video');
            }
          }
          outputsById.set(id, out);
          break;
        }
        case 'merge': {
          // Merge only runs meaningfully in Stage ③; still summarise accurately wherever placed.
          const fmt = asString(config.format);
          const out = new Set(
            asBool(config.passthrough_non_video) !== false ? nonVideoKeys : [],
          );
          if (hasVideo) {
            const art: LocalArtifact = {
              kind: 'merged_video',
              format: fmt ? formatExt(fmt) : undefined,
            };
            addLocal(art);
            out.add(artifactKey(art));
            if (asBool(config.remove_input_on_success)) {
              removeLocalKind('original_video');
              removeLocalKind('converted_video');
              removedSet.add('source_parts');
            }
          }
          outputsById.set(id, out);
          break;
        }
        case 'thumbnail': {
          // Thumbnail emits JPG and passes non-video files on; it does not forward video downstream.
          const out = new Set(nonVideoKeys);
          if (hasVideo) {
            const art: LocalArtifact = { kind: 'thumbnail' };
            addLocal(art);
            out.add(artifactKey(art));
          }
          outputsById.set(id, out);
          break;
        }
        case 'audio_extract': {
          const fmt = asString(config.format);
          const hasMedia =
            hasVideo ||
            [...received].some((key) => artifactKindFromKey(key) === 'audio');
          const out = new Set(
            [...received].filter((key) => {
              const kind = artifactKindFromKey(key);
              return !VIDEO_ARTIFACT_KINDS.has(kind) && kind !== 'audio';
            }),
          );
          if (hasMedia) {
            const art: LocalArtifact = {
              kind: 'audio',
              format: fmt ? formatExt(fmt) : undefined,
            };
            addLocal(art);
            out.add(artifactKey(art));
          }
          outputsById.set(id, out);
          break;
        }
        case 'danmaku_factory': {
          const out = new Set<string>();
          const deletesXml =
            asBool(config.delete_source_xml_on_success) === true;
          if (chatAvailable && received.has('chat_xml')) {
            const art: LocalArtifact = { kind: 'subtitles_ass' };
            addLocal(art);
            out.add(artifactKey(art));
            if (deletesXml) {
              removeLocalKind('chat_xml');
              removedSet.add('source_chat_xml');
            }
          }
          if (asBool(config.passthrough_inputs) !== false) {
            for (const key of received) {
              if (!(deletesXml && key === 'chat_xml')) out.add(key);
            }
          }
          outputsById.set(id, out);
          break;
        }
        case 'ass_burnin': {
          const out = new Set<string>();
          const deletesVideo =
            asBool(config.delete_source_videos_on_success) === true;
          const deletesAss =
            asBool(config.delete_source_ass_on_success) === true;
          const excludesAss =
            asBool(config.exclude_ass_from_passthrough) === true || deletesAss;
          // Burn-in only has video + chat pairs in paired or session stages.
          if (stage !== 'segment' && chatAvailable && hasVideo) {
            const ext = asString(config.output_extension);
            const art: LocalArtifact = {
              kind: 'burned_video',
              format: ext ? formatExt(ext) : 'MP4',
            };
            addLocal(art);
            out.add(artifactKey(art));
            if (deletesVideo) {
              removeLocalKind('original_video');
              removeLocalKind('converted_video');
              removedSet.add('original_video');
            }
            if (deletesAss) {
              removeLocalKind('subtitles_ass');
              removedSet.add('source_subtitles');
            }
          }
          if (asBool(config.passthrough_inputs) !== false) {
            for (const key of received) {
              const kind = artifactKindFromKey(key);
              if (excludesAss && kind === 'subtitles_ass') continue;
              if (deletesVideo && VIDEO_ARTIFACT_KINDS.has(kind)) continue;
              out.add(key);
            }
          }
          outputsById.set(id, out);
          break;
        }
        case 'compression': {
          const fmt = asString(config.format)?.toLowerCase();
          if (received.size > 0) {
            const art: LocalArtifact = {
              kind: 'archive',
              format: fmt === 'targz' ? 'TAR.GZ' : 'ZIP',
            };
            addLocal(art);
            outputsById.set(id, new Set([artifactKey(art)]));
          } else {
            outputsById.set(id, new Set());
          }
          break;
        }
        case 'rclone':
        case 'rship': {
          addDest({
            kind: 'cloud',
            service: processor,
            target: asString(config.destination_root),
          });
          if (isMoveOperation(config)) {
            deleteReceivedFromLocal();
            removedSet.add('local_after_upload');
            outputsById.set(id, new Set());
          } else {
            outputsById.set(id, new Set(received));
          }
          break;
        }
        case 'baidupcs':
        case 'aliyunpan':
        case 'clouddrive2': {
          addDest({
            kind: 'cloud',
            service: processor,
            target: asString(config.destination_root),
          });
          if (asBool(config.remove_source_after_upload)) {
            deleteReceivedFromLocal();
            removedSet.add('local_after_upload');
            outputsById.set(id, new Set());
          } else {
            outputsById.set(id, new Set(received));
          }
          break;
        }
        case 'copy_move': {
          addDest({
            kind: 'folder',
            target: asString(config.destination),
          });
          if (isMoveOperation(config)) {
            deleteReceivedFromLocal();
            removedSet.add('local_moved_to_folder');
          }
          outputsById.set(id, new Set(received));
          break;
        }
        case 'delete': {
          const followsUpload =
            dependsOn.length > 0 &&
            dependsOn.every((depId) =>
              isUploadProcessor(processorById.get(depId)),
            );
          if (followsUpload) {
            deleteReceivedFromLocal();
            removedSet.add('local_after_upload');
          } else {
            removedSet.add('previous_outputs');
          }
          outputsById.set(id, new Set());
          break;
        }
        case 'execute':
          hasCustomCommand = true;
          outputsById.set(id, new Set(received));
          break;
        case 'metadata':
          if (asBool(config.remove_input_on_success)) {
            removedSet.add('original_video');
          }
          outputsById.set(id, new Set(received));
          break;
      }
    }
  }

  return {
    isEmpty: false,
    pairedSkipped,
    keptLocal: [...localMap.values()],
    destinations: [...destMap.values()],
    removedLocally: [...removedSet],
    hasCustomCommand,
  };
}
