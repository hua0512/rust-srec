import type { SessionSegment } from '@/api/schemas/session';
import type { MediaOutput } from '@/api/schemas/system';
import { resolvePlaybackTarget } from '../session-playback';

function makeOutput(
  overrides: Partial<MediaOutput> & Pick<MediaOutput, 'id' | 'file_path'>,
): MediaOutput {
  return {
    session_id: 'sess-1',
    streamer_id: 'streamer-1',
    file_size_bytes: 1_000_000,
    duration_secs: 600,
    format: 'VIDEO',
    created_at: '2026-12-14T14:10:00Z',
    uploads: [],
    ...overrides,
  };
}

function makeSegment(
  overrides: Partial<SessionSegment> &
    Pick<SessionSegment, 'id' | 'segment_index' | 'file_path'>,
): SessionSegment {
  return {
    session_id: 'sess-1',
    duration_secs: 600,
    size_bytes: 1_000_000,
    created_at: '2026-12-14T14:00:00Z',
    completed_at: '2026-12-14T14:10:00Z',
    persisted_at: '2026-12-14T14:10:01Z',
    ...overrides,
  };
}

describe('resolvePlaybackTarget', () => {
  const session = {
    start_time: '2026-12-14T14:00:00Z',
    duration_secs: 1800,
  };

  it('resolves multi-segment FLV recordings with lead-in and returns null in gaps or out of range', () => {
    const seg1 = makeSegment({
      id: 's1',
      segment_index: 0,
      file_path: '/rec/alice/seg01.flv',
      created_at: '2026-12-14T14:00:00Z',
      completed_at: '2026-12-14T14:10:00Z',
      duration_secs: 600,
    });
    const seg2 = makeSegment({
      id: 's2',
      segment_index: 1,
      file_path: '/rec/alice/seg02.flv',
      created_at: '2026-12-14T14:15:00Z',
      completed_at: '2026-12-14T14:25:00Z',
      duration_secs: 600,
    });
    const out1 = makeOutput({
      id: 'o1',
      file_path: '/rec/alice/seg01.flv',
      created_at: '2026-12-14T14:10:02Z',
      duration_secs: 600,
    });
    const out2 = makeOutput({
      id: 'o2',
      file_path: '/rec/alice/seg02.flv',
      created_at: '2026-12-14T14:25:02Z',
      duration_secs: 600,
    });

    const inSeg1 = resolvePlaybackTarget(
      Date.parse('2026-12-14T14:05:30Z'),
      session,
      [out1, out2],
      [seg1, seg2],
    );
    expect(inSeg1).toEqual({
      output: out1,
      seekSecs: 320,
      relativeSessionSecs: 330,
    });

    const inSeg2 = resolvePlaybackTarget(
      Date.parse('2026-12-14T14:17:00Z'),
      session,
      [out1, out2],
      [seg1, seg2],
    );
    expect(inSeg2).toEqual({
      output: out2,
      seekSecs: 110,
      relativeSessionSecs: 1020,
    });

    // Timestamp inside the 5-minute break between seg1 and seg2.
    expect(
      resolvePlaybackTarget(
        Date.parse('2026-12-14T14:12:30Z'),
        session,
        [out1, out2],
        [seg1, seg2],
      ),
    ).toBeNull();

    // Timestamp past the end of all segments.
    expect(
      resolvePlaybackTarget(
        Date.parse('2026-12-14T14:30:00Z'),
        session,
        [out1, out2],
        [seg1, seg2],
      ),
    ).toBeNull();
  });

  it('matches remuxed MP4 outputs to original FLV segments across Windows paths and prefixes', () => {
    const seg1 = makeSegment({
      id: 's1',
      segment_index: 0,
      file_path: '\\\\?\\d:\\Recordings\\Alice\\seg01.flv',
      created_at: '2026-12-14T14:00:00Z',
      completed_at: null,
      duration_secs: 600,
    });
    const seg2 = makeSegment({
      id: 's2',
      segment_index: 1,
      file_path: 'D:\\Recordings\\Alice\\seg02.flv',
      created_at: '2026-12-14T14:10:00Z',
      completed_at: '2026-12-14T14:20:00Z',
      duration_secs: 600,
    });
    // Remuxed in place, plus moved + remuxed into an archive directory.
    const remux1 = makeOutput({
      id: 'o1',
      file_path: 'D:/Recordings/Alice/seg01.mp4',
      // Created 15 minutes later after remuxing completed.
      created_at: '2026-12-14T14:25:00Z',
      duration_secs: 600,
    });
    const remux2 = makeOutput({
      id: 'o2',
      file_path: 'E:\\Archive\\seg02.mp4',
      created_at: '2026-12-14T14:35:00Z',
      duration_secs: 600,
    });

    expect(
      resolvePlaybackTarget(
        Date.parse('2026-12-14T14:04:00Z'),
        session,
        [remux1, remux2],
        [seg1, seg2],
      ),
    ).toEqual({
      output: remux1,
      seekSecs: 230,
      relativeSessionSecs: 240,
    });

    expect(
      resolvePlaybackTarget(
        Date.parse('2026-12-14T14:12:00Z'),
        session,
        [remux1, remux2],
        [seg1, seg2],
      ),
    ).toEqual({
      output: remux2,
      seekSecs: 110,
      relativeSessionSecs: 720,
    });

    // Duplicate basenames in distinct directories resolve by full stem, not ambiguous filename.
    const dupSegA = makeSegment({
      id: 'sa',
      segment_index: 0,
      file_path: '/rec/a/part.flv',
      created_at: '2026-12-14T14:00:00Z',
      completed_at: '2026-12-14T14:05:00Z',
      duration_secs: 300,
    });
    const dupSegB = makeSegment({
      id: 'sb',
      segment_index: 1,
      file_path: '/rec/b/part.flv',
      created_at: '2026-12-14T14:05:00Z',
      completed_at: '2026-12-14T14:10:00Z',
      duration_secs: 300,
    });
    const dupOutA = makeOutput({
      id: 'oa',
      file_path: '/rec/a/part.mp4',
      created_at: '2026-12-14T14:30:00Z',
      duration_secs: 300,
    });
    const dupOutB = makeOutput({
      id: 'ob',
      file_path: '/rec/b/part.mp4',
      created_at: '2026-12-14T14:30:00Z',
      duration_secs: 300,
    });
    expect(
      resolvePlaybackTarget(
        Date.parse('2026-12-14T14:07:00Z'),
        session,
        [dupOutA, dupOutB],
        [dupSegA, dupSegB],
      ),
    ).toEqual({
      output: dupOutB,
      seekSecs: 110,
      relativeSessionSecs: 420,
    });
  });

  it('anchors a single concatenated MP4 at session start (or earliest segment) instead of post-processing created_at', () => {
    const thumb = makeOutput({
      id: 'thumb',
      format: 'THUMBNAIL',
      file_path: '/rec/session.jpg',
      duration_secs: null,
    });
    const danmu = makeOutput({
      id: 'xml',
      format: 'DANMU_XML',
      file_path: '/rec/2026_12_14_14_45_16-作曲系大二弹唱.xml',
      duration_secs: null,
    });
    const merged = makeOutput({
      id: 'merged',
      format: 'VIDEO',
      file_path: '/rec/2026_12_14_14_45_16-作曲系大二弹唱.mp4',
      // Post-processing finished 8 minutes after the 1-hour session ended.
      created_at: '2026-12-14T15:53:16Z',
      duration_secs: 3600,
    });
    const segments = [
      makeSegment({
        id: 's1',
        segment_index: 0,
        file_path: '/tmp/raw_part1.flv',
        created_at: '2026-12-14T14:45:10Z',
        completed_at: '2026-12-14T15:15:10Z',
        duration_secs: 1800,
      }),
      makeSegment({
        id: 's2',
        segment_index: 1,
        file_path: '/tmp/raw_part2.flv',
        created_at: '2026-12-14T15:15:10Z',
        completed_at: '2026-12-14T15:45:10Z',
        duration_secs: 1800,
      }),
    ];

    // Earliest segment (14:45:10Z) is 6 seconds earlier than session.start_time (14:45:16Z).
    const result = resolvePlaybackTarget(
      Date.parse('2026-12-14T14:55:10Z'),
      { start_time: '2026-12-14T14:45:16Z', duration_secs: 3600 },
      [thumb, danmu, merged],
      segments,
    );
    expect(result).toEqual({
      output: merged,
      seekSecs: 590,
      relativeSessionSecs: 594,
    });

    // Timestamp after anchor + duration + 5s slack returns null.
    expect(
      resolvePlaybackTarget(
        Date.parse('2026-12-14T15:46:00Z'),
        { start_time: '2026-12-14T14:45:16Z', duration_secs: 3600 },
        [thumb, danmu, merged],
        segments,
      ),
    ).toBeNull();
  });

  it('falls back to [created_at - duration_secs, created_at] for multiple unmatched outputs', () => {
    const out1 = makeOutput({
      id: 'o1',
      file_path: '/rec/part1.mp4',
      created_at: '2026-12-14T14:10:00Z',
      duration_secs: 600,
    });
    const out2 = makeOutput({
      id: 'o2',
      file_path: '/rec/part2.mp4',
      created_at: '2026-12-14T14:20:00Z',
      duration_secs: 600,
    });

    expect(
      resolvePlaybackTarget(
        Date.parse('2026-12-14T14:14:00Z'),
        session,
        [out1, out2],
        [],
      ),
    ).toEqual({
      output: out2,
      seekSecs: 230,
      relativeSessionSecs: 840,
    });
  });

  it('prefers VIDEO over AUDIO when both cover the same timestamp, and ignores non-playable outputs', () => {
    const seg = makeSegment({
      id: 's1',
      segment_index: 0,
      file_path: '/rec/seg01.flv',
      created_at: '2026-12-14T14:00:00Z',
      completed_at: '2026-12-14T14:10:00Z',
      duration_secs: 600,
    });
    const audio = makeOutput({
      id: 'audio',
      format: 'AUDIO',
      file_path: '/rec/seg01.mp3',
      duration_secs: 600,
    });
    const video = makeOutput({
      id: 'video',
      format: 'VIDEO',
      file_path: '/rec/seg01.mp4',
      duration_secs: 600,
    });
    const danmu = makeOutput({
      id: 'xml',
      format: 'DANMU_XML',
      file_path: '/rec/seg01.xml',
      duration_secs: 600,
    });

    // Audio listed first must still lose to VIDEO covering the same interval.
    expect(
      resolvePlaybackTarget(
        Date.parse('2026-12-14T14:03:00Z'),
        session,
        [danmu, audio, video],
        [seg],
      )?.output,
    ).toBe(video);

    // Audio alone is still playable.
    expect(
      resolvePlaybackTarget(
        Date.parse('2026-12-14T14:03:00Z'),
        session,
        [danmu, audio],
        [seg],
      )?.output,
    ).toBe(audio);

    // Non-playable outputs only return null.
    expect(
      resolvePlaybackTarget(
        Date.parse('2026-12-14T14:03:00Z'),
        session,
        [danmu],
        [seg],
      ),
    ).toBeNull();
  });

  it('clamps lead-in to 0, clamps upper bound to duration - 1, and respects 5s boundary slack', () => {
    const seg1 = makeSegment({
      id: 's1',
      segment_index: 0,
      file_path: '/rec/seg01.flv',
      created_at: '2026-12-14T14:00:00Z',
      completed_at: '2026-12-14T14:05:00Z',
      duration_secs: 300,
    });
    const seg2 = makeSegment({
      id: 's2',
      segment_index: 1,
      file_path: '/rec/seg02.flv',
      created_at: '2026-12-14T14:05:00Z',
      completed_at: '2026-12-14T14:10:00Z',
      duration_secs: 300,
    });
    const out1 = makeOutput({
      id: 'o1',
      file_path: '/rec/seg01.mp4',
      duration_secs: 300,
    });
    const out2 = makeOutput({
      id: 'o2',
      file_path: '/rec/seg02.mp4',
      duration_secs: 300,
    });

    // 4 seconds after start with 10s lead-in clamps to 0.
    expect(
      resolvePlaybackTarget(
        Date.parse('2026-12-14T14:00:04Z'),
        session,
        [out1, out2],
        [seg1, seg2],
      )?.seekSecs,
    ).toBe(0);

    // 4 seconds before start (within 5s slack) still resolves with seekSecs = 0.
    expect(
      resolvePlaybackTarget(
        Date.parse('2026-12-14T13:59:56Z'),
        session,
        [out1, out2],
        [seg1, seg2],
      ),
    ).toEqual({
      output: out1,
      seekSecs: 0,
      relativeSessionSecs: 0,
    });

    // 6 seconds before start exceeds 5s slack.
    expect(
      resolvePlaybackTarget(
        Date.parse('2026-12-14T13:59:54Z'),
        session,
        [out1, out2],
        [seg1, seg2],
      ),
    ).toBeNull();

    // 2 seconds into seg2 prefers strict containment in seg2 over seg1's +5s slack.
    expect(
      resolvePlaybackTarget(
        Date.parse('2026-12-14T14:05:02Z'),
        session,
        [out1, out2],
        [seg1, seg2],
      ),
    ).toEqual({
      output: out2,
      seekSecs: 0,
      relativeSessionSecs: 302,
    });

    // 3 seconds past seg2 end (within 5s slack) with 0s lead-in clamps to duration - 1.
    expect(
      resolvePlaybackTarget(
        Date.parse('2026-12-14T14:10:03Z'),
        session,
        [out1, out2],
        [seg1, seg2],
        0,
      ),
    ).toEqual({
      output: out2,
      seekSecs: 299,
      relativeSessionSecs: 603,
    });
  });

  it('handles unknown duration on a single output and returns null for invalid timestamps', () => {
    const solo = makeOutput({
      id: 'solo',
      file_path: '/rec/solo.mp4',
      duration_secs: null,
    });

    expect(
      resolvePlaybackTarget(
        Date.parse('2026-12-14T14:02:00Z'),
        { start_time: '2026-12-14T14:00:00Z', duration_secs: null },
        [solo],
        [],
      ),
    ).toEqual({
      output: solo,
      seekSecs: 110,
      relativeSessionSecs: 120,
    });

    expect(resolvePlaybackTarget(Number.NaN, session, [solo], [])).toBeNull();
    expect(
      resolvePlaybackTarget(Number.POSITIVE_INFINITY, session, [solo], []),
    ).toBeNull();
    expect(
      resolvePlaybackTarget(
        Date.parse('2026-12-14T14:02:00Z'),
        { start_time: 'not-a-date' },
        [solo],
        [],
      ),
    ).toBeNull();
  });
});
