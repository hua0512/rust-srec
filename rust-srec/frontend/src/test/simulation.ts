import type {
  PipelinePreviewResponse,
  PreviewStep,
  PreviewTracedFile,
  Stage,
} from '@/api/schemas';

type StepFiles = Record<
  'received' | 'written' | 'handed_on' | 'removed',
  number[]
>;

export interface SimulatedStep extends Partial<Omit<PreviewStep, 'files'>> {
  id: string;
  files?: Partial<StepFiles>;
}

export const simulatedFile = (
  name: string,
  kind: PreviewTracedFile['kind'],
  overrides: Partial<PreviewTracedFile> = {},
): PreviewTracedFile => ({
  name,
  kind,
  format: name.includes('.') ? name.slice(name.lastIndexOf('.') + 1) : '',
  is_copy: false,
  elsewhere: false,
  ...overrides,
});

const list = (files: number[] = []) => ({ total: files.length, files });

function simulatedStep({ files, ...overrides }: SimulatedStep): PreviewStep {
  return {
    submitted_id: overrides.id,
    depends_on: [],
    processor: 'remux',
    run_count: 1,
    skip_count: 0,
    skips: [],
    removes_local: Boolean(files?.removed?.length),
    uncertain: false,
    outputs_unknown: false,
    continue_on_failure: false,
    failed: false,
    stopped: false,
    ...overrides,
    files: {
      received: list(files?.received),
      written: list(files?.written),
      handed_on: list(files?.handed_on),
      removed: list(files?.removed),
      skipped: { total: 0, files: [] },
    },
  };
}

/** A simulation as the backend answers it; the numbers in `steps` are positions in `files`. */
export function makeSimulation(
  files: PreviewTracedFile[] = [],
  steps: Partial<Record<Stage, SimulatedStep[]>> = {},
  overrides: Partial<PipelinePreviewResponse> = {},
): PipelinePreviewResponse {
  return {
    segment_count: 2,
    chat_count: 2,
    paired_count: 2,
    total_size_bytes: 0,
    record_danmu: true,
    danmu_unsupported: false,
    stages: (['segment', 'paired', 'session'] as const).map((stage) => ({
      stage,
      configured: Boolean(steps[stage]?.length),
      invocations: 1,
      steps: (steps[stage] ?? []).map(simulatedStep),
      handed_on: list(steps[stage]?.at(-1)?.files?.handed_on),
      issues: [],
      errors: [],
    })),
    files,
    kept_local: [],
    uploaded: [],
    removed_local: [],
    missing_tools: [],
    has_uncertain_steps: false,
    ...overrides,
  };
}
