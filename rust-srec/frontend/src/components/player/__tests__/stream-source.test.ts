import {
  extractStreams,
  renewalNeedsNewParse,
  selectInitialStream,
  selectRefreshedStream,
  selectStreamLevel,
  streamLevelOptions,
} from '../stream-source';
import { classifyPlaybackError } from '../playback-state';

const hevcSupport = vi.hoisted(() => ({ value: true }));
vi.mock('../hevc-support', async (original) => ({
  ...(await original<typeof import('../hevc-support')>()),
  isHevcSupported: () => hevcSupport.value,
}));

it('maps managed streams to their URL and handle without account headers', () => {
  const result = extractStreams({
    handle: 'opaque',
    binding: {
      identity: { kind: 'profile', profile_id: 'a' },
      revision: 1,
      epoch: 1,
    },
    title: 'Live',
    artist: 'Creator',
    is_live: true,
    streams: [
      {
        quality: '720p',
        stream_format: 'flv',
        media_format: 'flv',
        is_audio_only: false,
        url: 'https://cdn.invalid/a.flv',
      },
      {
        quality: '1080p',
        stream_format: 'hls',
        media_format: 'ts',
        is_audio_only: false,
        url: 'https://cdn.invalid/b.m3u8?sig=visible',
        headers: { Cookie: 'sentinel' },
      },
    ],
  });
  expect(result).toHaveLength(2);
  expect(result[1].url).toBe('https://cdn.invalid/b.m3u8?sig=visible');
  expect(result[1].data).toEqual({ playback_handle: 'opaque', stream: 1 });
  expect(result[1].headers).toBeUndefined();
  expect(JSON.stringify(result)).not.toContain('sentinel');
});

describe('stream selection across refreshes', () => {
  const hls = {
    url: 'https://media.example/new.m3u8',
    quality: '1080p',
    stream_format: 'hls',
    extras: { cdn: 'primary' },
  };
  const flv = {
    ...hls,
    url: 'https://media.example/new.flv',
    stream_format: 'flv',
  };
  const media = {
    streams: [flv, hls],
    headers: { Referer: 'https://source.example' },
  };

  it('preserves format, quality and CDN even when stream order and signed URLs change', () => {
    const selected = selectRefreshedStream(media, {
      url: 'https://media.example/expired.m3u8',
      quality: '1080p',
      format: 'hls',
      cdn: 'primary',
    });
    expect(selected?.url).toBe(hls.url);
    expect(selected?.data).toBe(hls);
    expect(selected?.headers).toEqual(media.headers);
  });

  it('falls back to a playable option and excludes empty URLs', () => {
    const options = { streams: [{ ...hls, url: '' }, flv] };
    expect(selectRefreshedStream(options, { url: 'expired' })?.url).toBe(
      flv.url,
    );
    expect(
      selectRefreshedStream({ streams: [] }, { url: 'expired' }),
    ).toBeUndefined();
  });

  it('handles single URLs and per-source headers', () => {
    expect(extractStreams('https://media.example/video.mp4')[0]?.format).toBe(
      'mp4',
    );
    expect(
      extractStreams({
        headers: { Referer: 'global' },
        streams: [{ ...hls, headers: { Referer: 'source' } }],
      })[0]?.headers,
    ).toEqual({ Referer: 'source' });
  });

  it('keeps deferred backend variants so they can be resolved after selection', () => {
    const deferred = { ...hls, url: '', media_format: 'mp4' };
    const options = { streams: [deferred] };
    const selected = extractStreams(options)[0]!;
    expect(selected.data).toBe(deferred);
    expect(selectRefreshedStream(options, selected)?.data).toBe(deferred);
  });
});

describe('streams the player must not open on its own', () => {
  const flv540 = {
    url: 'https://media.example/sd.flv',
    quality: '540p',
    stream_format: 'flv',
  };
  const dash720 = {
    url: 'https://media.example/hd/index.mpd',
    quality: '720p',
    stream_format: 'dash',
    format_opt_in: true,
  };

  it('does not refresh onto DASH when the previous format is gone', () => {
    const [previous] = extractStreams({
      streams: [
        {
          url: 'https://media.example/hd.m3u8',
          quality: '720p',
          stream_format: 'hls',
        },
      ],
    });
    const refreshed = selectRefreshedStream(
      { streams: [flv540, dash720] },
      previous,
    );
    expect(refreshed?.url).toBe(flv540.url);
  });

  it('opens with a playable stream even when DASH is listed first', () => {
    const { format_opt_in: _, ...unmarkedDash } = dash720;
    expect(selectInitialStream({ streams: [unmarkedDash, flv540] })?.url).toBe(
      flv540.url,
    );
  });

  it('opens with another codec than HEVC when the browser lacks it', () => {
    const open = (...codecs: string[]) => {
      const streams = codecs.map((codec, index) => ({
        ...flv540,
        codec,
        url: `https://media.example/${index}.flv`,
      }));
      return selectInitialStream({ streams })?.url;
    };
    const [first, second, third] = [0, 1, 2].map(
      (index) => `https://media.example/${index}.flv`,
    );
    hevcSupport.value = false;
    try {
      expect(open('hevc,aac', 'hvc1.1.6.L123.B0', 'avc,aac')).toBe(third);
      expect(open('H.265', '')).toBe(second);
      expect(open('hevc', 'h265')).toBe(first);
    } finally {
      hevcSupport.value = true;
    }
    expect(open('hevc', 'avc')).toBe(first);
  });

  it('skips opt-in streams in managed playback', () => {
    const managed = {
      handle: 'opaque',
      title: 'Live',
      streams: [
        {
          url: 'https://media.example/opt-in.flv',
          quality: '1080p',
          stream_format: 'flv',
          media_format: 'flv',
          format_opt_in: true,
        },
        {
          url: 'https://media.example/hd.flv',
          quality: '720p',
          stream_format: 'flv',
          media_format: 'flv',
        },
      ],
    };
    expect(selectInitialStream(managed)?.data).toEqual({
      playback_handle: 'opaque',
      stream: 1,
    });
  });

  it('picks nothing automatically when only opt-in or DASH streams exist', () => {
    const { format_opt_in: _, ...unmarkedDash } = dash720;
    const onlyDash = { streams: [dash720, unmarkedDash] };
    expect(selectInitialStream(onlyDash)).toBeUndefined();

    const [previous] = extractStreams({ streams: [flv540] });
    expect(selectRefreshedStream(onlyDash, previous)).toBeUndefined();

    // The DASH entries remain available for manual selection.
    expect(
      streamLevelOptions(extractStreams(onlyDash), previous, 'format'),
    ).toEqual([expect.objectContaining({ value: 'dash' })]);
  });
});

describe('multi-CDN, multi-quality selection', () => {
  // Shaped like Bilibili: each protocol lists codecs and containers, each
  // served from several CDNs at several qualities.
  const media = {
    streams: [
      ['flv', 'flv', 'avc', 'cn-gotcha01', '原画'],
      ['flv', 'flv', 'avc', 'cn-gotcha01', '蓝光'],
      ['flv', 'flv', 'avc', 'cn-hk-eq', '原画'],
      ['hls', 'ts', 'avc', 'cn-gotcha01', '原画'],
      ['hls', 'fmp4', 'avc', 'cn-gotcha01', '原画'],
      ['hls', 'fmp4', 'hevc', 'cn-gotcha01', '原画'],
      ['hls', 'fmp4', 'hevc', 'cn-gotcha01', '蓝光'],
      ['hls', 'fmp4', 'hevc', 'cn-hk-eq', '蓝光'],
    ].map(([stream_format, media_format, codec, cdn, quality], index) => ({
      url: `https://media.example/${index}`,
      stream_format,
      media_format,
      codec,
      quality,
      extras: { cdn },
    })),
  };
  const streams = extractStreams(media);
  const values = (
    selected: (typeof streams)[number],
    level: Parameters<typeof streamLevelOptions>[2],
  ) => streamLevelOptions(streams, selected, level).map(({ value }) => value);

  it('offers each level only within the selected outer levels', () => {
    const hevc = streams[5];
    expect(values(hevc, 'format')).toEqual(['flv', 'hls']);
    expect(values(hevc, 'cdn')).toEqual(['cn-gotcha01', 'cn-hk-eq']);
    expect(values(hevc, 'quality')).toEqual(['原画', '蓝光']);
    // Same format, CDN and quality still leave codec/container variants.
    expect(values(hevc, 'variant')).toEqual([
      'avc/ts',
      'avc/fmp4',
      'hevc/fmp4',
    ]);
    expect(values(streams[0], 'variant')).toEqual(['avc/flv']);
  });

  it('keeps the quality and codec when switching CDN or format', () => {
    expect(selectStreamLevel(streams, streams[6], 'cdn', 'cn-hk-eq')).toBe(
      streams[7],
    );
    expect(selectStreamLevel(streams, streams[1], 'format', 'hls')).toBe(
      streams[6],
    );
    // A CDN without the current quality falls back to its first stream.
    expect(selectStreamLevel(streams, streams[1], 'cdn', 'cn-hk-eq')).toBe(
      streams[2],
    );
  });

  it('keeps the codec and container across refreshes', () => {
    expect(selectRefreshedStream(media, { ...streams[5], url: 'old' })).toEqual(
      streams[5],
    );
  });
});

describe('actionable playback errors', () => {
  it.each([
    ['networkError', 403, true, 'authentication'],
    ['networkError', 410, false, 'unavailable'],
    ['networkError', 400, true, 'rejected'],
    ['networkError', 502, true, 'upstream'],
    ['networkError', 502, false, 'network'],
    ['mediaError', undefined, false, 'media'],
    ['NotSupportedError', undefined, false, 'unsupported'],
  ] as const)(
    'classifies %s / %s (proxy: %s)',
    (type, status, proxy, expected) => {
      expect(classifyPlaybackError(type, status, proxy)).toBe(expected);
    },
  );
});

it('falls back to a new parse only when the bound playback cannot be renewed', () => {
  const failure = (status: number, code: string) =>
    Object.assign(new Error(code), { status, body: { code } });
  expect(renewalNeedsNewParse(failure(410, 'PLAYBACK_CONTEXT_EXPIRED'))).toBe(
    true,
  );
  expect(renewalNeedsNewParse(failure(409, 'PLAYBACK_RENEWAL_REQUIRED'))).toBe(
    true,
  );
  expect(renewalNeedsNewParse(failure(503, 'CREDENTIAL_UNAVAILABLE'))).toBe(
    true,
  );
  expect(renewalNeedsNewParse(failure(403, 'PLAYBACK_CONTEXT_FORBIDDEN'))).toBe(
    false,
  );
  expect(renewalNeedsNewParse(new Error('network'))).toBe(false);
});
