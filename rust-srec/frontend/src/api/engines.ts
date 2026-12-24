import { queryOptions } from '@tanstack/react-query';
import { queryKeys } from '@/api/query-keys';
import type { EngineConfig } from '@/api/schemas';
import { listEngines } from '@/server/functions';

/** The engine list, shared by every page that reads it under one key. */
export const enginesQueryOptions = queryOptions({
  queryKey: queryKeys.engines.list(),
  queryFn: () => listEngines(),
});

/**
 * What to call the engine a setting refers to. Settings hold an engine's ID or
 * an engine type; a type, or the ID of an engine that no longer exists, has no
 * entry in the list and is shown as stored.
 */
export function engineLabel(
  reference: string,
  engines: EngineConfig[] | undefined,
): string {
  return engines?.find((engine) => engine.id === reference)?.name ?? reference;
}
