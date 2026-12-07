/** The platform a streamer or media URL belongs to, or `other`. */
export function getPlatformFromUrl(url: string) {
  const lower = url.toLowerCase();
  if (lower.includes('twitch.tv')) return 'twitch';
  if (lower.includes('youtube.com') || lower.includes('youtu.be'))
    return 'youtube';
  if (lower.includes('douyin')) return 'douyin';
  if (lower.includes('huya')) return 'huya';
  if (lower.includes('douyu')) return 'douyu';
  if (lower.includes('bilibili') || lower.includes('hdslb.com'))
    return 'bilibili';
  if (lower.includes('acfun')) return 'acfun';
  if (lower.includes('tiktok.com')) return 'tiktok';
  if (lower.includes('pandalive.co.kr')) return 'pandatv';
  if (lower.includes('picarto.tv')) return 'picarto';
  if (
    lower.includes('xhslink.com') ||
    lower.includes('xhslink.cn') ||
    lower.includes('xiaohongshu.com') ||
    lower.includes('rednote.com')
  )
    return 'redbook';
  if (lower.includes('twitcasting.tv')) return 'twitcasting';
  if (lower.includes('weibo.com') || lower.includes('weibo.cn')) return 'weibo';
  if (
    lower.includes('sooplive.co.kr') ||
    lower.includes('sooplive.com') ||
    lower.includes('afreecatv.com')
  )
    return 'soop';
  if (lower.includes('bigo.tv')) return 'bigo';
  return 'other';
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
