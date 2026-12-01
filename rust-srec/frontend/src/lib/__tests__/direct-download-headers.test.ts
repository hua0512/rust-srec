import { describe, expect, it } from 'vitest';
import {
  buildCustomHeaders,
  countFilledQuickHeaders,
  findIncompleteHeaderRowIndex,
  mergeHeadersCaseInsensitive,
  parseBatchUrlLines,
} from '@/lib/direct-download-headers';

describe('buildCustomHeaders', () => {
  it('merges quick fields and custom rows with case-insensitive override and returns undefined when empty', () => {
    expect(
      buildCustomHeaders(
        {
          referer: ' https://quick.example/ ',
          userAgent: 'QuickUA/1.0',
          cookie: '   ',
        },
        [
          { key: 'referer', value: 'https://override.example/' },
          { key: ' X-Token ', value: ' abc123 ' },
          { key: '', value: 'ignored' },
          { key: 'EmptyVal', value: '   ' },
        ],
      ),
    ).toEqual({
      referer: 'https://override.example/',
      'User-Agent': 'QuickUA/1.0',
      'X-Token': 'abc123',
    });

    expect(buildCustomHeaders({}, [{ key: '  ', value: 'x' }])).toBeUndefined();
  });

  it('flags half-filled custom rows, counts filled quick headers, and ignores batch comments', () => {
    expect(
      findIncompleteHeaderRowIndex([
        { key: '', value: '  ' },
        { key: 'X-Auth', value: 'ok' },
      ]),
    ).toBe(-1);
    expect(
      findIncompleteHeaderRowIndex([
        { key: 'X-Auth', value: 'ok' },
        { key: 'X-Only-Key', value: '   ' },
      ]),
    ).toBe(1);
    expect(
      countFilledQuickHeaders(
        { referer: 'https://a.test', userAgent: '', cookie: 'a=1' },
        true,
      ),
    ).toBe(2);
    expect(
      countFilledQuickHeaders(
        { referer: 'https://a.test', userAgent: '', cookie: 'a=1' },
        false,
      ),
    ).toBe(1);
    expect(
      parseBatchUrlLines(
        '# comment\r\n https://a.test/1.flv \n\nhttps://b.test/2.m3u8',
      ),
    ).toEqual(['https://a.test/1.flv', 'https://b.test/2.m3u8']);
    expect(
      mergeHeadersCaseInsensitive(
        { referer: 'https://old.test/', cookie: 'a=1' },
        { Referer: 'https://new.test/', Cookie: 'b=2', 'X-Extra': 'ok' },
      ),
    ).toEqual({
      Referer: 'https://new.test/',
      Cookie: 'b=2',
      'X-Extra': 'ok',
    });
  });
});
