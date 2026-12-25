import type { Streamer } from '@/api/schemas/streamer';

const YOUTUBE_URL =
  /^https?:\/\/(?:[\w-]+\.)*(?:youtube\.com|youtu\.be)(?:[/?#]|$)/i;

/**
 * The lowercase name of the platform a saved streamer is on, or `other`.
 *
 * The backend resolves it from the URL. It files every site without a built-in
 * extractor under Streamlink, so YouTube is told apart here.
 */
export function streamerPlatform({
  url,
  platform_config_id,
}: Pick<Streamer, 'url' | 'platform_config_id'>): string {
  const name = platform_config_id.replace(/^platform-/, '');
  if (name !== 'streamlink') return name;
  return YOUTUBE_URL.test(url) ? 'youtube' : 'other';
}

/**
 * Brand spellings of the platforms whose name is not just the stored key
 * capitalized. Keys are the lowercase platform names the backend stores.
 */
const PLATFORM_BRAND_NAMES: Readonly<Record<string, string>> = {
  acfun: 'AcFun',
  bigo: 'Bigo Live',
  pandatv: 'PandaTV',
  soop: 'SOOP',
  tiktok: 'TikTok',
  twitcasting: 'TwitCasting',
  youtube: 'YouTube',
};

/**
 * A platform's display name. Platforms are stored by lowercase name
 * (`bilibili`); the UI shows the brand spelling (`SOOP`, `TikTok`), or the
 * name capitalized (`Bilibili`) for platforms without one.
 */
export function formatPlatformName(name: string): string {
  if (Object.hasOwn(PLATFORM_BRAND_NAMES, name))
    return PLATFORM_BRAND_NAMES[name];
  return name.charAt(0).toUpperCase() + name.slice(1);
}
