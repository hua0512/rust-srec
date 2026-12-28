import { useCallback, useEffect, useMemo, useState } from 'react';
import { useQuery, type QueryClient } from '@tanstack/react-query';
import { queryKeys } from '@/api/query-keys';
import type { LintReportEntry } from '@/api/schemas';
import { getLintReport } from '@/server/functions/pipeline';

/** Entries the user dismissed the notice for, kept per browser. */
const DISMISSED_KEY = 'rust-srec:review-setups-dismissed';

/**
 * Identifies an entry by what it warns about, so a dismissed notice comes back when a setup gains
 * a new kind of warning but not when an existing one is merely re-reported. Includes `platform` so
 * a template's per-platform overrides stay distinct from each other and from the template itself.
 */
export function entryKey(entry: LintReportEntry): string {
  const codes = [
    ...new Set(
      entry.issues
        .filter((issue) => issue.severity === 'warning')
        .map((issue) => issue.code),
    ),
  ].sort();
  return `${entry.scope_kind}:${entry.scope_id}:${entry.platform ?? ''}:${entry.stage ?? ''}:${codes.join(',')}`;
}

/**
 * Refetches the lint report and preset/workflow `used_by` lists after a saved
 * config, streamer, template, platform, or workflow changes.
 */
export function invalidateLintReport(client: QueryClient) {
  return Promise.all([
    client.invalidateQueries({
      queryKey: queryKeys.pipeline.lintReport(),
    }),
    client.invalidateQueries({ queryKey: queryKeys.jobPresets.all }),
    client.invalidateQueries({ queryKey: queryKeys.pipeline.workflows.all }),
    client.invalidateQueries({ queryKey: queryKeys.pipeline.recipes.all }),
  ]);
}

/**
 * Refetches the lint report and cached stage/workflow validations and simulations after a shared
 * preset, workflow or config import changes what steps resolve to.
 */
export function invalidatePipelineChecks(client: QueryClient) {
  return Promise.all([
    invalidateLintReport(client),
    client.invalidateQueries({ queryKey: queryKeys.pipeline.validations() }),
    client.invalidateQueries({ queryKey: queryKeys.pipeline.simulations() }),
  ]);
}

function readDismissed(): Set<string> {
  try {
    const raw = window.localStorage.getItem(DISMISSED_KEY);
    const parsed: unknown = raw ? JSON.parse(raw) : [];
    return new Set(
      Array.isArray(parsed)
        ? parsed.filter((key): key is string => typeof key === 'string')
        : [],
    );
  } catch {
    return new Set();
  }
}

/** The lint report; empty against a backend without the endpoint. */
export function useLintReport() {
  return useQuery({
    queryKey: queryKeys.pipeline.lintReport(),
    queryFn: () => getLintReport(),
    staleTime: 60_000,
    retry: false,
  });
}

/**
 * The entries the Review setups notice still has to mention, and a way to dismiss them. Nothing is
 * shown until the browser's dismissals are read, so the server render and hydration agree.
 */
export function useUndismissedLintEntries(): {
  entries: LintReportEntry[];
  dismiss: () => void;
} {
  const { data } = useLintReport();
  const [dismissed, setDismissed] = useState<Set<string> | null>(null);
  useEffect(() => setDismissed(readDismissed()), []);

  const entries = useMemo(
    () =>
      dismissed && data
        ? data.filter((entry) => !dismissed.has(entryKey(entry)))
        : [],
    [data, dismissed],
  );

  const dismiss = useCallback(() => {
    const next = new Set([...readDismissed(), ...(data ?? []).map(entryKey)]);
    try {
      window.localStorage.setItem(DISMISSED_KEY, JSON.stringify([...next]));
    } catch {
      // Storage may be full or disabled; the notice then hides for this page view only.
    }
    setDismissed(next);
  }, [data]);

  return { entries, dismiss };
}
