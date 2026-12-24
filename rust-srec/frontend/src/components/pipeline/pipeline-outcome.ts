import type {
  DagStepDefinition,
  JobPreset,
  PipelinePreset,
  Stage,
} from '@/api/schemas';
import {
  isPresent,
  simulateSteps,
  type Simulation,
  type StepRun,
} from './file-simulation';
import type { OutputDestination, PipelineFile } from './processor-file-effects';

export type LocalArtifact =
  | { kind: 'original_video' }
  | { kind: 'converted_video'; format?: string }
  | { kind: 'merged_video'; format?: string }
  | { kind: 'burned_video'; format?: string }
  | { kind: 'thumbnail' }
  | { kind: 'audio'; format?: string }
  | { kind: 'chat_xml' }
  | { kind: 'subtitles_ass' }
  | { kind: 'archive'; format: string };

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

export interface PipelineOutcomeInput {
  stages: Record<Stage, readonly DagStepDefinition[]>;
  recordDanmuOn: boolean | undefined;
  danmuUnsupported?: boolean;
  presets: readonly JobPreset[];
  workflows?: readonly PipelinePreset[];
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

/** What `file` is called in the summary, or null for one nothing is known about. */
function artifactOf(file: PipelineFile): LocalArtifact | null {
  const { format } = file;
  switch (file.kind) {
    case 'video':
      switch (file.video) {
        case 'converted':
          return { kind: 'converted_video', format };
        case 'merged':
          return { kind: 'merged_video', format };
        case 'burned':
          return { kind: 'burned_video', format };
        default:
          return { kind: 'original_video' };
      }
    case 'audio':
      return { kind: 'audio', format };
    case 'image':
      return { kind: 'thumbnail' };
    case 'chat':
      return { kind: 'chat_xml' };
    case 'subtitle':
      return { kind: 'subtitles_ass' };
    case 'archive':
      return { kind: 'archive', format: format ?? '' };
    default:
      return null;
  }
}

function removedItemOf(
  { processor, effects }: StepRun,
  file: PipelineFile,
): RemovedItem {
  if (effects.sendsTo) {
    return effects.sendsTo.kind === 'cloud'
      ? 'local_after_upload'
      : 'local_moved_to_folder';
  }
  if (processor === 'merge') return 'source_parts';
  if (processor === 'delete' && file.uploadedTo) return 'local_after_upload';
  if (file.folder) return 'previous_outputs';
  switch (artifactOf(file)?.kind) {
    case 'original_video':
      return 'original_video';
    case 'chat_xml':
      return 'source_chat_xml';
    case 'subtitles_ass':
      return 'source_subtitles';
    default:
      return 'previous_outputs';
  }
}

/**
 * Follows one part's video and chat file through the three stages.
 *
 * "Every part" runs once per file, and what its last steps hand on replaces that file for the
 * later stages. "Part + chat ready" gets both. "When the stream ends" gets what "Every part" handed
 * on and is still there, then the new files "Part + chat ready" handed on; it never starts when no
 * file came out of the video's "Every part" run. A file a stage does not hand on stays where it is.
 */
export function simulatePipeline({
  stages,
  recordDanmuOn,
  danmuUnsupported,
  presets,
  workflows = [],
}: PipelineOutcomeInput): Simulation {
  const recording: PipelineFile = { kind: 'video', video: 'original' };
  const chat: PipelineFile | null =
    !danmuUnsupported && recordDanmuOn !== false ? { kind: 'chat' } : null;
  const simulation: Simulation = {
    presets,
    workflows,
    parts: 'one',
    files: chat ? [recording, chat] : [recording],
    runs: [],
  };

  const afterEveryPart = (file: PipelineFile) =>
    stages.segment.length > 0
      ? simulateSteps(stages.segment, [file], simulation).outputs
      : [file];
  const videoOutputs = afterEveryPart(recording);
  const chatOutputs = chat ? afterEveryPart(chat) : [];

  const partFiles = [...videoOutputs, ...chatOutputs];
  const pairedOutputs =
    stages.paired.length > 0 &&
    videoOutputs.length > 0 &&
    chatOutputs.length > 0
      ? simulateSteps(stages.paired, partFiles, simulation).outputs
      : [];

  const left = partFiles.filter(isPresent);
  const made = pairedOutputs.filter(
    (file) =>
      !left.includes(file) && !(file.copyOf && left.includes(file.copyOf)),
  );
  for (const file of made) file.madeWithChat = true;

  if (videoOutputs.length > 0 && left.length + made.length > 0) {
    simulation.parts = 'all';
    simulateSteps(stages.session, [...left, ...made], simulation);
  }
  return simulation;
}

/**
 * Derives a plain-language "You end up with / Removed locally" summary across all three
 * post-processing stages.
 */
export function computePipelineOutcome(
  input: PipelineOutcomeInput,
): PipelineOutcome {
  const { stages, recordDanmuOn, danmuUnsupported } = input;
  const chatAvailable = !danmuUnsupported && recordDanmuOn !== false;
  const isEmpty = Object.values(stages).every((steps) => steps.length === 0);
  const { files, runs } = simulatePipeline(input);

  const kept = new Map<string, LocalArtifact>();
  for (const file of files) {
    const artifact = file.removed || file.folder ? null : artifactOf(file);
    if (artifact) kept.set(artifactKey(artifact), artifact);
  }

  // A folder later steps receive files from counts only while something is left in it.
  const filledFolders = new Set(
    files.flatMap(({ folder, removed: gone }) =>
      folder && !gone ? [destinationKey(folder)] : [],
    ),
  );
  const destinations = new Map<string, OutputDestination>();
  const removed = new Set<RemovedItem>();
  for (const run of runs) {
    const { sendsTo, writes } = run.effects;
    if (sendsTo && run.worked.length > 0) {
      const key = destinationKey(sendsTo);
      if (sendsTo.kind === 'cloud' || !writes || filledFolders.has(key)) {
        destinations.set(key, sendsTo);
      }
    }
    for (const file of run.removed) removed.add(removedItemOf(run, file));
  }

  return {
    isEmpty,
    pairedSkipped: stages.paired.length > 0 && !chatAvailable,
    keptLocal: [...kept.values()],
    destinations: [...destinations.values()],
    removedLocally: [...removed],
    hasCustomCommand: runs.some((run) => run.processor === 'execute'),
  };
}
