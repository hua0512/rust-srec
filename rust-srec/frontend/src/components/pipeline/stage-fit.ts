import { useQuery } from '@tanstack/react-query';
import type { I18n, MessageDescriptor } from '@lingui/core';
import { msg } from '@lingui/core/macro';
import { queryKeys } from '@/api/query-keys';
import type { FileKind, ProcessorContract, Stage } from '@/api/schemas';
import { getProcessorContracts } from '@/server/functions/pipeline';

/** Stage headings, matching the tab tooltips and alerts of the post-processing editor. */
export const STAGE_TITLES: Record<Stage, MessageDescriptor> = {
  segment: msg`While recording · every part`,
  paired: msg`When a part's chat is ready`,
  session: msg`When the stream ends`,
};

/** Short stage names, matching the post-processing editor's tabs. */
export const STAGE_LABELS: Record<Stage, MessageDescriptor> = {
  segment: msg`Every part`,
  paired: msg`Part + chat ready`,
  session: msg`Stream ended`,
};

const KIND_LABELS: Record<FileKind, MessageDescriptor> = {
  video: msg({ message: 'video', context: 'file kind' }),
  audio: msg({ message: 'audio', context: 'file kind' }),
  chat: msg({ message: 'chat', context: 'file kind' }),
  subtitle: msg({ message: 'subtitle', context: 'file kind' }),
  image: msg({ message: 'image', context: 'file kind' }),
  archive: msg({ message: 'archive', context: 'file kind' }),
  other: msg({ message: 'other', context: 'file kind' }),
};

/** A file kind's localised name; a value this build does not know is shown as sent. */
export function kindLabel(i18n: I18n, kind: string): string {
  return Object.hasOwn(KIND_LABELS, kind)
    ? i18n._(KIND_LABELS[kind as FileKind])
    : kind;
}

/** `kinds` as a localised list, such as "video and audio". */
export function formatKinds(i18n: I18n, kinds: readonly FileKind[]): string {
  return new Intl.ListFormat(i18n.locale).format(
    kinds.map((kind) => i18n._(KIND_LABELS[kind])),
  );
}

/**
 * The processor contracts, fetched once per page load. A backend without the endpoint leaves
 * `contracts` undefined, and every caller then behaves as if nothing were known about fit.
 */
export function useProcessorContracts(
  enabled = true,
): ProcessorContract[] | undefined {
  const { data } = useQuery({
    queryKey: queryKeys.pipeline.processorContracts(),
    queryFn: () => getProcessorContracts(),
    staleTime: Infinity,
    retry: false,
    enabled,
  });
  return data;
}

/** The contract of the processor `name` refers to, by its own name or an alias. */
export function findContract(
  contracts: readonly ProcessorContract[] | undefined,
  name: string | undefined,
): ProcessorContract | undefined {
  if (!contracts || !name) return undefined;
  return contracts.find(
    (contract) =>
      contract.processor === name || contract.aliases.includes(name),
  );
}

export type StageFit =
  /** Fits; `skips` lists the kinds it passes over at this stage (info only). */
  | { fits: true; skips: FileKind[] }
  /** Does not fit; `suggested` is the first stage it does fit, if any. */
  | { fits: false; suggested: Stage | null };

/**
 * How a single processor fits `stage`, from its contract. Returns null when the contract is
 * unknown or the processor is unchecked (`execute`), which never warns. Graph rules (what reaches
 * a step from earlier steps) stay with the backend's validation.
 */
export function stageFit(
  contract: ProcessorContract | undefined,
  stage: Stage,
): StageFit | null {
  if (!contract || !contract.checked) return null;
  if (contract.stages.includes(stage)) {
    return {
      fits: true,
      skips: stage === 'segment' ? contract.skips_at_segment : [],
    };
  }
  return { fits: false, suggested: contract.stages[0] ?? null };
}

/**
 * How a workflow fits `stage`, from its server-computed `compatible_stages`. Null when the
 * backend sent none or an empty list, which means the fit is unknown.
 */
export function workflowStageFit(
  compatibleStages: readonly Stage[] | undefined,
  stage: Stage,
): StageFit | null {
  if (!compatibleStages || compatibleStages.length === 0) return null;
  if (compatibleStages.includes(stage)) return { fits: true, skips: [] };
  return { fits: false, suggested: compatibleStages[0] ?? null };
}

/**
 * Splits library items into those that fit the stage (or whose fit is unknown) and those that
 * fit another stage better, keeping each group in its original order.
 */
export function partitionByFit<T>(
  items: readonly T[],
  fitOf: (item: T) => StageFit | null,
): {
  fitting: { item: T; skips: FileKind[] }[];
  misplaced: { item: T; suggested: Stage | null }[];
} {
  const fitting: { item: T; skips: FileKind[] }[] = [];
  const misplaced: { item: T; suggested: Stage | null }[] = [];
  for (const item of items) {
    const fit = fitOf(item);
    if (fit && !fit.fits) misplaced.push({ item, suggested: fit.suggested });
    else fitting.push({ item, skips: fit?.skips ?? [] });
  }
  return { fitting, misplaced };
}
