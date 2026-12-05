import { buildOutputPathPreview } from '../output-path-preview';

describe('buildOutputPathPreview', () => {
  it.each([
    {
      label: 'expands POSIX folder and filename tokens',
      input: {
        outputFolder: '/app/output/{streamer}/%Y/%m/%d',
        filenameTemplate: '%Y_%m_%d_%H_%M_%S-{title}',
        format: 'flv',
      },
      expected:
        '/app/output/demo_streamer/2026/04/18/2026_04_18_20_30_00-Evening Stream.flv',
    },
    {
      label: 'preserves Windows separators and strips leading format dot',
      input: {
        outputFolder: 'D:\\Recordings\\\\{platform}\\',
        filenameTemplate: '{streamer}-%Y%m%d',
        format: '.mp4',
      },
      expected: 'D:\\Recordings\\twitch\\demo_streamer-20260418.mp4',
    },
    {
      label: 'preserves Windows drive root',
      input: {
        outputFolder: 'C:\\',
        filenameTemplate: 'stream',
        format: 'ts',
      },
      expected: 'C:\\stream.ts',
    },
    {
      label: 'collapses redundant POSIX slashes',
      input: {
        outputFolder: '//app///output//',
        filenameTemplate: 'stream',
        format: 'mkv',
      },
      expected: '/app/output/stream.mkv',
    },
    {
      label: 'handles POSIX root folder',
      input: {
        outputFolder: '/',
        filenameTemplate: 'stream',
        format: 'flv',
      },
      expected: '/stream.flv',
    },
    {
      label: 'handles empty folder and empty format',
      input: {
        outputFolder: '',
        filenameTemplate: '{streamer}',
        format: '',
      },
      expected: 'demo_streamer',
    },
    {
      label: 'falls back to default filename when template is empty',
      input: {
        outputFolder: '/downloads',
        filenameTemplate: '',
        format: 'mp4',
      },
      expected: '/downloads/recording.mp4',
    },
  ])('$label', ({ input, expected }) => {
    expect(buildOutputPathPreview(input)).toBe(expected);
  });
});
