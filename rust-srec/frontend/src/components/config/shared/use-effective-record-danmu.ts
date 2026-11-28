import { useQuery } from '@tanstack/react-query';
import { useWatch } from 'react-hook-form';
import type { FieldValues, Path, UseFormReturn } from 'react-hook-form';
import { platformConfigQueryOptions } from '@/api/platform-configs';
import { queryKeys } from '@/api/query-keys';
import { getGlobalConfig, getTemplate } from '@/server/functions/config';

/**
 * A layer the edited config inherits Record Danmu from, most specific first. The recorder merges
 * global, then platform, then template, then streamer, so a streamer lists its template, its
 * platform and the global config. A platform layer without an id is one not known yet (a new
 * streamer's URL still being detected), which makes the result unknown rather than guessed.
 */
export type RecordDanmuLayer =
  | { kind: 'template'; id: string }
  | { kind: 'platform'; id: string | undefined }
  | { kind: 'global' };

/** A parent layer's value once loaded; `null` or `undefined` means it inherits too. */
export interface LoadedLayer {
  loaded: boolean;
  value: boolean | null | undefined;
}

/**
 * The first set value from the form's own value down through `layers`. Undefined while a layer
 * the answer depends on is unknown or still loading, so nothing flashes a wrong warning.
 */
export function resolveRecordDanmu(
  own: boolean | null | undefined,
  layers: readonly LoadedLayer[],
): boolean | undefined {
  if (own != null) return own;
  for (const layer of layers) {
    if (!layer.loaded) return undefined;
    if (layer.value != null) return layer.value;
  }
  return undefined;
}

export interface RecordDanmuSource<TFieldValues extends FieldValues> {
  /** The form field holding this config's own Record Danmu value. */
  field: Path<TFieldValues>;
  inherits: readonly RecordDanmuLayer[];
}

/**
 * Whether Record Danmu ends up on for the config being edited, reflecting unsaved edits. Undefined
 * when `source` is absent or the answer is not known yet.
 */
export function useEffectiveRecordDanmu<TFieldValues extends FieldValues>(
  form: UseFormReturn<TFieldValues>,
  source: RecordDanmuSource<TFieldValues> | undefined,
): boolean | undefined {
  const own = useWatch({
    control: form.control,
    name: source?.field as Path<TFieldValues>,
    disabled: !source,
  }) as boolean | null | undefined;

  const inherits = source?.inherits ?? [];
  const templateId = inherits.find((layer) => layer.kind === 'template')?.id;
  const platformLayer = inherits.find((layer) => layer.kind === 'platform');
  const platformId = platformLayer?.id;
  const needsParents = source !== undefined && own == null;

  const template = useQuery({
    queryKey: queryKeys.templates.detail(templateId ?? ''),
    queryFn: () => getTemplate({ data: templateId ?? '' }),
    enabled: needsParents && !!templateId,
  });
  const platform = useQuery({
    ...platformConfigQueryOptions(platformId ?? ''),
    enabled: needsParents && !!platformId,
  });
  const global = useQuery({
    queryKey: queryKeys.config.global(),
    queryFn: () => getGlobalConfig(),
    enabled: needsParents && inherits.some((layer) => layer.kind === 'global'),
  });

  if (!source) return undefined;
  const loaded: LoadedLayer[] = inherits.map((layer) => {
    switch (layer.kind) {
      case 'template':
        return {
          loaded: template.isSuccess,
          value: template.data?.record_danmu,
        };
      case 'platform':
        return {
          loaded: !!layer.id && platform.isSuccess,
          value: platform.data?.record_danmu,
        };
      case 'global':
        return { loaded: global.isSuccess, value: global.data?.record_danmu };
    }
  });
  return resolveRecordDanmu(own, loaded);
}
