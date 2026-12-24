import { resolveUrl } from '@/server/functions/parse';

/**
 * The address to fetch a stream of an unmanaged parse from. The parse can list
 * an address that is still to be signed (Huya) or none at all, so the backend
 * completes it from the `streamData` it returned for that stream.
 */
export async function resolveStreamUrl({
  sourceUrl,
  streamData,
  headers,
}: {
  sourceUrl: string;
  streamData: unknown;
  headers?: Record<string, string>;
}): Promise<string> {
  const response = await resolveUrl({
    data: {
      url: sourceUrl,
      stream_info: streamData,
      cookies: Object.entries(headers ?? {}).find(
        ([name]) => name.toLowerCase() === 'cookie',
      )?.[1],
    },
  });
  const url: unknown = response.success ? response.stream_info?.url : undefined;
  if (typeof url !== 'string' || !url) throw new Error(response.error ?? '');
  return url;
}
