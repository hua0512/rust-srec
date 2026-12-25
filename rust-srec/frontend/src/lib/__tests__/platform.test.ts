import { expect, it } from 'vitest';
import { streamerPlatform } from '../platform';

it('takes the platform from the backend, and tells YouTube apart under Streamlink', () => {
  const platform = (url: string, id: string) =>
    streamerPlatform({ url, platform_config_id: id });

  // The channel name contains another platform's name.
  expect(platform('https://picarto.tv/huyafan', 'platform-picarto')).toBe(
    'picarto',
  );
  for (const [url, expected] of [
    ['https://www.youtube.com/@someone/live', 'youtube'],
    ['https://youtu.be/abc', 'youtube'],
    ['https://kick.com/youtube.com', 'other'],
  ]) {
    expect(platform(url, 'platform-streamlink')).toBe(expected);
  }
});
