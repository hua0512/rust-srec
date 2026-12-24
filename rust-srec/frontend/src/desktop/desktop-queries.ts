import { useEffect } from 'react';
import { queryOptions, useQuery, useQueryClient } from '@tanstack/react-query';

import {
  checkDesktopTools,
  getDesktopSettings,
  getDiskUsage,
} from './desktop-settings';

export const desktopSettingsQueryOptions = queryOptions({
  queryKey: ['desktop', 'settings'],
  queryFn: getDesktopSettings,
  // The shell either answers or fails for good, and says when a setting
  // changes, so a refetch on focus would only risk overwriting an optimistic
  // change.
  retry: false,
  refetchOnWindowFocus: false,
});

export const recordingsDiskQueryOptions = queryOptions({
  queryKey: ['desktop', 'disk-usage', 'recordings'],
  queryFn: () => getDiskUsage('recordings'),
  // Counting many files takes a while.
  staleTime: 60_000,
  retry: false,
});

const desktopToolsQueryOptions = queryOptions({
  queryKey: ['desktop', 'tools'],
  queryFn: checkDesktopTools,
  // Each check starts every tool once.
  staleTime: 5_000,
  refetchOnWindowFocus: false,
  retry: false,
});

/**
 * The tools recording uses, checked again when the user comes back from
 * installing one.
 */
export function useDesktopTools() {
  const queryClient = useQueryClient();
  useEffect(() => {
    // React Query looks only at the visibility of the page, which does not
    // change while another window is in front.
    const onFocus = () =>
      void queryClient.refetchQueries({
        queryKey: desktopToolsQueryOptions.queryKey,
        stale: true,
      });
    window.addEventListener('focus', onFocus);
    return () => window.removeEventListener('focus', onFocus);
  }, [queryClient]);
  return useQuery(desktopToolsQueryOptions);
}
