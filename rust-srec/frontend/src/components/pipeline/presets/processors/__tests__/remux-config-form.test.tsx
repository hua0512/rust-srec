import { act, screen } from '@testing-library/react';
import { useForm, type UseFormReturn } from 'react-hook-form';

import { queryKeys } from '@/api/query-keys';
import { Form } from '@/components/ui/form';
import { RemuxConfigForm } from '../remux-config-form';
import { RemuxConfigSchema } from '../../processor-schemas';
import { isCodecAvailable, isHwaccelAvailable } from '../video-encoding';
import { newQueryClient, renderWithProviders } from '@/test/render';

vi.mock('@/server/functions/ffmpeg', () => ({
  getFfmpegCapabilities: vi.fn(async () => {
    throw new Error('offline');
  }),
}));

it('preserves saved hardware presets, devices, and custom encoders across form resets', () => {
  let form!: UseFormReturn<Record<string, unknown>>;
  function Harness() {
    // Preset and step editors mount the form empty and reset it once the
    // saved config arrives.
    form = useForm<Record<string, unknown>>({ defaultValues: {} });
    return (
      <Form {...form}>
        <RemuxConfigForm control={form.control as never} />
      </Form>
    );
  }
  renderWithProviders(<Harness />);

  act(() =>
    form.reset({ video_codec: 'hevcnvenc', hwaccel: 'cuda', preset: 'p7' }),
  );
  expect(form.getValues('preset')).toBe('p7');
  expect(screen.getByText('Encoding Preset')).toBeTruthy();

  act(() =>
    form.reset({
      video_codec: 'h264_vaapi',
      hwaccel: 'vaapi',
      hwaccel_device: '/dev/dri/renderD129',
      crf: 23,
    }),
  );
  expect(form.getValues('video_codec')).toBe('h264_vaapi');
  expect(screen.getByDisplayValue('/dev/dri/renderD129')).toBeTruthy();
  // VA-API does not support `-preset`, so the Encoding Preset selector hides.
  expect(screen.queryByText('Encoding Preset')).toBeNull();

  act(() =>
    form.reset({
      video_codec: 'h264_v4l2m2m',
      hwaccel: 'none',
    }),
  );
  expect(form.getValues('video_codec')).toBe('h264_v4l2m2m');
  expect(screen.getByDisplayValue('h264_v4l2m2m')).toBeTruthy();
});

it('normalizes legacy custom video_codec objects in RemuxConfigSchema', () => {
  const parsed = RemuxConfigSchema.parse({
    video_codec: { custom: 'h264_vaapi' },
  });
  expect(parsed.video_codec).toBe('h264_vaapi');
});

it('surfaces host encoder availability, warnings, and DRI device placeholder from cached capabilities', () => {
  const caps = {
    ffmpeg_path: 'ffmpeg',
    available: true,
    version: '8.0',
    software_encoders: ['libx264', 'libx265'],
    hardware_accelerators: ['vaapi', 'd3d11va'],
    hardware_encoders: ['h264_vaapi', 'h264_amf'],
    dri_devices: ['/dev/dri/renderD129'],
  };

  expect(isHwaccelAvailable('amf', caps)).toBe(true);
  expect(isHwaccelAvailable('cuda', caps)).toBe(false);
  expect(isHwaccelAvailable('none', caps)).toBeUndefined();
  expect(isCodecAvailable('h264', caps)).toBe(true);
  expect(isCodecAvailable('h264nvenc', caps)).toBe(false);
  expect(isCodecAvailable('copy', caps)).toBeUndefined();
  expect(isCodecAvailable('h264_v4l2m2m', caps)).toBeUndefined();

  const client = newQueryClient();
  client.setQueryData(queryKeys.ffmpeg.capabilities(), caps);

  let form!: UseFormReturn<Record<string, unknown>>;
  function Harness() {
    form = useForm<Record<string, unknown>>({ defaultValues: {} });
    return (
      <Form {...form}>
        <RemuxConfigForm control={form.control as never} />
      </Form>
    );
  }
  renderWithProviders(<Harness />, { client });

  act(() =>
    form.reset({
      hwaccel: 'vaapi',
      video_codec: 'av1_vaapi',
    }),
  );

  expect(screen.getByPlaceholderText('/dev/dri/renderD129')).toBeTruthy();
  expect(
    screen.getByText('This encoder was not detected as working on this host.'),
  ).toBeTruthy();
});
