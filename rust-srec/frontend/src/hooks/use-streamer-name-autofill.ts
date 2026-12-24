import { useCallback, useEffect, useRef } from 'react';
import { queryOptions, useQuery, useQueryClient } from '@tanstack/react-query';
import { useWatch, type UseFormReturn } from 'react-hook-form';

import { queryKeys } from '@/api/query-keys';
import type { StreamerFormValues } from '@/api/schemas';
import { usePlatformDetection } from '@/hooks/use-platform-detection';
import { normalizeStreamerUrl } from '@/lib/url';
import { parseUrlMetadata } from '@/server/functions';

/**
 * The name a streamer uses on their platform, read from their normalized URL.
 * Empty when the platform gives none.
 */
export const streamerNameQueryOptions = (url: string) =>
  queryOptions({
    queryKey: queryKeys.streamerName(url),
    queryFn: async () => {
      const { success, artist, error } = await parseUrlMetadata({
        data: { url },
      });
      // Thrown rather than returned, so that asking again reads the page again.
      if (!success && error) throw new Error(error);
      return (success && artist?.trim()) || '';
    },
    retry: false,
    staleTime: 5 * 60 * 1000,
  });

/**
 * Fills in a new streamer's name as soon as a platform recognizes their URL.
 * A name the user typed stays; one filled in here follows the URL.
 */
export function useStreamerNameAutofill(
  form: UseFormReturn<StreamerFormValues>,
  { enabled }: { enabled: boolean },
) {
  const queryClient = useQueryClient();
  const url = useWatch({ control: form.control, name: 'url' });
  const { platform, detectedUrl } = usePlatformDetection(enabled ? url : '');
  const { data: name, isFetching } = useQuery({
    ...streamerNameQueryOptions(detectedUrl),
    enabled: enabled && platform !== null,
  });
  /** The name filled in here last, and the link it belongs to. */
  const filled = useRef({ url: '', name: '' });

  const fill = useCallback(
    (url: string, next: string) => {
      const current = form.getValues('name');
      if (current && current !== filled.current.name) return;
      filled.current = { url, name: next };
      if (next === current) return;
      form.setValue('name', next, { shouldDirty: true });
      if (next) form.clearErrors('name');
    },
    [form],
  );

  // The name of one link must not stay with another, whose own name is still
  // being looked up or cannot be found.
  const currentUrl = normalizeStreamerUrl(url);
  useEffect(() => {
    if (enabled && filled.current.url !== currentUrl) fill(currentUrl, '');
  }, [currentUrl, enabled, fill]);

  // `name` trails the link while the user types.
  const isCurrent = detectedUrl === currentUrl;
  useEffect(() => {
    if (enabled && isCurrent && name !== undefined) fill(detectedUrl, name);
  }, [detectedUrl, enabled, fill, isCurrent, name]);

  /** Waits for the name of `url`, for a form submitted before it arrived. */
  const fillFrom = useCallback(
    async (url: string) => {
      const current = form.getValues('name');
      if (current && current !== filled.current.name) return;
      fill(url, await queryClient.fetchQuery(streamerNameQueryOptions(url)));
    },
    [fill, form, queryClient],
  );

  return { isFilling: isFetching, fillFrom };
}
