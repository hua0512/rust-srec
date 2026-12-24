import { act, renderHook } from '@testing-library/react';

import { StreamerSchema } from '@/api/schemas';
import { providersWrapper } from '@/test/render';
import { useStreamerForm } from '../use-streamer-form';

function streamer(overrides: Record<string, unknown> = {}) {
  return StreamerSchema.parse({
    id: 'streamer-1',
    name: 'Somebody',
    url: 'https://www.huya.com/123',
    platform_config_id: 'platform-huya',
    state: 'NOT_LIVE',
    group: 'waiting',
    priority: 'NORMAL',
    enabled: true,
    consecutive_error_count: 0,
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
    streamer_specific_config: { output_folder: '/rec' },
    ...overrides,
  });
}

it('keeps unsaved edits when a live update replaces the streamer', () => {
  const { result, rerender } = renderHook(
    (props: { streamer: ReturnType<typeof streamer> }) => {
      const { form } = useStreamerForm(props);
      return { form, isDirty: form.formState.isDirty };
    },
    { initialProps: { streamer: streamer() }, wrapper: providersWrapper() },
  );
  act(() =>
    result.current.form.setValue(
      'streamer_specific_config.max_part_size_bytes',
      1024,
      { shouldDirty: true },
    ),
  );

  rerender({
    streamer: streamer({
      state: 'LIVE',
      updated_at: '2026-01-01T00:01:00Z',
      enabled: false,
    }),
  });

  expect(result.current.form.getValues()).toMatchObject({
    enabled: false,
    streamer_specific_config: {
      output_folder: '/rec',
      max_part_size_bytes: 1024,
    },
  });
  expect(result.current.isDirty).toBe(true);
});
