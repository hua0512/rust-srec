import { useMemo } from 'react';
import { useQuery } from '@tanstack/react-query';
import { useWatch } from 'react-hook-form';
import type { FieldValues, Path, UseFormReturn } from 'react-hook-form';
import { platformConfigQueryOptions } from '@/api/platform-configs';
import { queryKeys } from '@/api/query-keys';
import { STAGES, type DagStepDefinition, type Stage } from '@/api/schemas';
import { getGlobalConfig, getTemplate } from '@/server/functions/config';
import { readSlotSteps, slotInherits } from './pipeline-slot-value';

/**
 * A parent configuration layer a pipeline slot inherits from, ordered most
 * specific first — mirroring `srec-recorder`'s config merge precedence:
 * streamer → template platform override → template → platform → global.
 */
export type PipelineInheritLayer =
  | { kind: 'template_self' }
  | { kind: 'template_override'; templateId: string; platformName: string }
  | { kind: 'template'; id: string }
  | { kind: 'platform'; id: string | undefined; name?: string }
  | { kind: 'global' };

export type EffectiveStageSource =
  | { kind: 'own' }
  | {
      kind: 'template_override';
      id?: string;
      name?: string;
      platformName: string;
    }
  | { kind: 'template'; id?: string; name?: string }
  | { kind: 'platform'; id?: string; name?: string }
  | { kind: 'global' }
  | { kind: 'none' };

export interface LoadedPipelineLayer {
  /**
   * `loaded` once the layer value is known, `loading` while its query is in
   * flight, or `unknown` when the parent cannot be resolved (unsaved streamer
   * without a platform ID, or a failed query) so the UI never hangs loading.
   */
  status: 'loaded' | 'loading' | 'unknown';
  /** Raw stored DAG value (`null` / `undefined` / `''` means this layer inherits too). */
  value: unknown;
  source: Exclude<EffectiveStageSource, { kind: 'own' | 'none' }>;
}

export interface EffectiveStagePipeline {
  /** Steps that will actually run at this stage (own or inherited). */
  steps: DagStepDefinition[];
  /** Raw steps stored on this scope itself (empty when inheriting). */
  ownSteps: DagStepDefinition[];
  /** True when this scope's own slot is unset (`null`/empty) and inherits. */
  inherits: boolean;
  /** Where `steps` come from. */
  source: EffectiveStageSource;
  /** True while an enabled parent query needed to resolve inheritance is still in flight. */
  loading: boolean;
  /**
   * True when inheritance depends on a parent layer that cannot be known in this
   * editor (for example a template whose platform varies per streamer, an
   * unsaved streamer without a resolved platform ID, or a failed parent query).
   */
  unknownParent: boolean;
}

export type EffectivePipelines = Record<Stage, EffectiveStagePipeline>;

/**
 * Whether a stage after `stage` has steps to use its files; undefined while an inherited stage
 * that decides it is not known. `pairedIdle` means the paired stage has steps that never run.
 */
export function feedsLaterStage(
  stage: Stage,
  effective: EffectivePipelines,
  pairedIdle: boolean,
): boolean | undefined {
  const later = STAGES.slice(STAGES.indexOf(stage) + 1).filter(
    (next) => next !== 'paired' || !pairedIdle,
  );
  if (later.some((next) => effective[next].steps.length > 0)) return true;
  return later.some(
    (next) => effective[next].unknownParent || effective[next].loading,
  )
    ? undefined
    : false;
}

const EMPTY_LAYERS: readonly PipelineInheritLayer[] = [];

const STAGE_SLOT_FIELD = {
  segment: 'pipeline',
  paired: 'paired_segment_pipeline',
  session: 'session_complete_pipeline',
} as const satisfies Record<Stage, string>;

function hasExplicitValue(value: unknown): boolean {
  return value !== null && value !== undefined && value !== '';
}

/**
 * Resolves the effective pipeline for one stage from the form's own value and
 * its ordered parent layers, matching `srec-recorder/src/config/merged.rs`:
 * the first layer with a non-null DAG wins (even an explicit empty DAG stops
 * fallback to lower layers).
 */
export function resolveEffectiveStage(
  ownRaw: unknown,
  emptyValue: 'null' | 'dag',
  layers: readonly LoadedPipelineLayer[],
): EffectiveStagePipeline {
  const ownSteps = readSlotSteps(ownRaw);
  const inherits = slotInherits(ownRaw, { emptyValue });

  if (!inherits) {
    return {
      steps: ownSteps,
      ownSteps,
      inherits: false,
      source: ownSteps.length > 0 ? { kind: 'own' } : { kind: 'none' },
      loading: false,
      unknownParent: false,
    };
  }

  if (layers.length === 0) {
    return {
      steps: ownSteps,
      ownSteps,
      inherits: true,
      source: { kind: 'none' },
      loading: false,
      unknownParent: true,
    };
  }

  for (const layer of layers) {
    if (layer.status === 'loading') {
      return {
        steps: ownSteps,
        ownSteps,
        inherits: true,
        source: { kind: 'none' },
        loading: true,
        unknownParent: false,
      };
    }
    if (layer.status === 'unknown') {
      return {
        steps: ownSteps,
        ownSteps,
        inherits: true,
        source: { kind: 'none' },
        loading: false,
        unknownParent: true,
      };
    }
    if (hasExplicitValue(layer.value)) {
      const steps = readSlotSteps(layer.value);
      return {
        steps,
        ownSteps,
        inherits: true,
        source: steps.length > 0 ? layer.source : { kind: 'none' },
        loading: false,
        unknownParent: false,
      };
    }
  }

  return {
    steps: ownSteps,
    ownSteps,
    inherits: true,
    source: { kind: 'none' },
    loading: false,
    unknownParent: false,
  };
}

/**
 * Reads a pipeline slot from a template's `platform_overrides` map. Matches
 * keys case-insensitively because URL detection yields display names (e.g.
 * `"Bilibili"`) while stored override maps are keyed by lowercase platform IDs.
 */
export function readOverrideSlot(
  platformOverrides: unknown,
  platformName: string,
  stage: Stage,
): unknown {
  if (!platformOverrides || typeof platformOverrides !== 'object') {
    return null;
  }
  const map = platformOverrides as Record<string, unknown>;
  let entry = map[platformName];
  if (entry === undefined) {
    const needle = platformName.toLowerCase();
    const matchedKey = Object.keys(map).find(
      (key) => key.toLowerCase() === needle,
    );
    if (matchedKey !== undefined) {
      entry = map[matchedKey];
    }
  }
  if (!entry || typeof entry !== 'object') return null;
  return (entry as Record<string, unknown>)[STAGE_SLOT_FIELD[stage]] ?? null;
}

function queryLayerStatus(
  enabled: boolean,
  query: { isSuccess: boolean; isError: boolean },
): LoadedPipelineLayer['status'] {
  if (!enabled || query.isError) return 'unknown';
  return query.isSuccess ? 'loaded' : 'loading';
}

/**
 * Resolves the effective pipeline for all three stages on the current form,
 * sharing the query cache entries used by `useEffectiveRecordDanmu`.
 */
export function useEffectivePipelines<TFieldValues extends FieldValues>(
  form: UseFormReturn<TFieldValues>,
  names: {
    perSegment: Path<TFieldValues>;
    paired?: Path<TFieldValues>;
    session?: Path<TFieldValues>;
  },
  emptyValue: 'null' | 'dag',
  inherits?: readonly PipelineInheritLayer[],
): EffectivePipelines {
  const segmentRaw: unknown = useWatch({
    control: form.control,
    name: names.perSegment,
  });
  const pairedRaw: unknown = useWatch({
    control: form.control,
    name: names.paired as Path<TFieldValues>,
    disabled: !names.paired,
  });
  const sessionRaw: unknown = useWatch({
    control: form.control,
    name: names.session as Path<TFieldValues>,
    disabled: !names.session,
  });

  const layers = inherits ?? EMPTY_LAYERS;
  const hasTemplateSelf = layers.some(
    (layer) => layer.kind === 'template_self',
  );

  const selfSegmentRaw: unknown = useWatch({
    control: form.control,
    name: 'pipeline' as Path<TFieldValues>,
    disabled: !hasTemplateSelf,
  });
  const selfPairedRaw: unknown = useWatch({
    control: form.control,
    name: 'paired_segment_pipeline' as Path<TFieldValues>,
    disabled: !hasTemplateSelf,
  });
  const selfSessionRaw: unknown = useWatch({
    control: form.control,
    name: 'session_complete_pipeline' as Path<TFieldValues>,
    disabled: !hasTemplateSelf,
  });

  const anySlotInherits =
    slotInherits(segmentRaw, { emptyValue }) ||
    (names.paired !== undefined && slotInherits(pairedRaw, { emptyValue })) ||
    (names.session !== undefined && slotInherits(sessionRaw, { emptyValue }));

  const templateId =
    layers.find((layer) => layer.kind === 'template_override')?.templateId ??
    layers.find((layer) => layer.kind === 'template')?.id;
  const platformLayer = layers.find((layer) => layer.kind === 'platform');
  const platformId = platformLayer?.id;
  const needsGlobal = layers.some((layer) => layer.kind === 'global');

  const templateEnabled = anySlotInherits && !!templateId;
  const platformEnabled = anySlotInherits && !!platformId;
  const globalEnabled = anySlotInherits && needsGlobal;

  const templateQuery = useQuery({
    queryKey: queryKeys.templates.detail(templateId ?? ''),
    queryFn: () => getTemplate({ data: templateId ?? '' }),
    enabled: templateEnabled,
  });
  const platformQuery = useQuery({
    ...platformConfigQueryOptions(platformId ?? ''),
    enabled: platformEnabled,
  });
  const globalQuery = useQuery({
    queryKey: queryKeys.config.global(),
    queryFn: () => getGlobalConfig(),
    enabled: globalEnabled,
  });

  // Extract primitive statuses and data references so `useMemo` stays stable
  // across renders (TanStack Query returns a fresh query result wrapper each render).
  const templateStatus = queryLayerStatus(templateEnabled, templateQuery);
  const platformStatus = queryLayerStatus(platformEnabled, platformQuery);
  const globalStatus = queryLayerStatus(globalEnabled, globalQuery);
  const templateData = templateQuery.data;
  const platformData = platformQuery.data;
  const globalData = globalQuery.data;

  return useMemo(() => {
    const selfByStage: Record<Stage, unknown> = {
      segment: selfSegmentRaw,
      paired: selfPairedRaw,
      session: selfSessionRaw,
    };

    const buildLayers = (stage: Stage): LoadedPipelineLayer[] => {
      const field = STAGE_SLOT_FIELD[stage];
      return layers.map((layer): LoadedPipelineLayer => {
        switch (layer.kind) {
          case 'template_self':
            return {
              status: 'loaded',
              value: selfByStage[stage],
              source: { kind: 'template' },
            };
          case 'template_override':
            return {
              status: templateStatus,
              value: readOverrideSlot(
                templateData?.platform_overrides,
                layer.platformName,
                stage,
              ),
              source: {
                kind: 'template_override',
                id: templateData?.id ?? layer.templateId,
                name: templateData?.name,
                platformName: layer.platformName,
              },
            };
          case 'template':
            return {
              status: templateStatus,
              value: templateData?.[field],
              source: {
                kind: 'template',
                id: templateData?.id ?? layer.id,
                name: templateData?.name,
              },
            };
          case 'platform':
            return {
              status: layer.id ? platformStatus : 'unknown',
              value: platformData?.[field],
              source: {
                kind: 'platform',
                id: platformData?.id ?? layer.id,
                name: platformData?.name ?? layer.name,
              },
            };
          case 'global':
            return {
              status: globalStatus,
              value: globalData?.[field],
              source: { kind: 'global' },
            };
        }
      });
    };

    const unavailable: EffectiveStagePipeline = {
      steps: [],
      ownSteps: [],
      inherits: false,
      source: { kind: 'none' },
      loading: false,
      unknownParent: false,
    };

    return {
      segment: resolveEffectiveStage(
        segmentRaw,
        emptyValue,
        buildLayers('segment'),
      ),
      paired:
        names.paired !== undefined
          ? resolveEffectiveStage(pairedRaw, emptyValue, buildLayers('paired'))
          : unavailable,
      session:
        names.session !== undefined
          ? resolveEffectiveStage(
              sessionRaw,
              emptyValue,
              buildLayers('session'),
            )
          : unavailable,
    };
  }, [
    emptyValue,
    globalData,
    globalStatus,
    layers,
    names.paired,
    names.session,
    pairedRaw,
    platformData,
    platformStatus,
    segmentRaw,
    selfPairedRaw,
    selfSegmentRaw,
    selfSessionRaw,
    sessionRaw,
    templateData,
    templateStatus,
  ]);
}
