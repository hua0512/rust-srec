import { act, renderHook } from '@testing-library/react';
import { useController, useForm } from 'react-hook-form';

import { startSave, useFormRecordSync } from '../use-form-record-sync';

interface Values {
  output_folder?: string | null;
  download_retry_policy?: Record<string, unknown> | null;
  credential_selection?: Record<string, unknown>;
  platform_overrides?: Record<string, Record<string, unknown>> | null;
}

const STORED: Values = {
  output_folder: '/rec',
  download_retry_policy: null,
  credential_selection: { mode: 'inherit' },
  platform_overrides: {
    huya: {
      output_folder: '/huya',
      platform_specific_config: { api_mode: 'WUP', platform: undefined },
    },
    douyu: { record_danmu: true },
  },
};

function mount(stored: Values = STORED) {
  return renderHook(
    ({ id, values }: { id: string; values: Values }) => {
      const form = useForm<Values>({ defaultValues: values });
      useFormRecordSync(form, id, values);
      const folder = useController({
        control: form.control,
        name: 'output_folder',
      });
      return { form, folder: folder.field, isDirty: form.formState.isDirty };
    },
    { initialProps: { id: 'a', values: stored } },
  );
}

describe('useFormRecordSync', () => {
  it('keeps nested edits and takes over what changed around them', () => {
    const { result, rerender } = mount();
    act(() => {
      const { form } = result.current;
      const { huya } = form.getValues('platform_overrides')!;
      form.setValue(
        'platform_overrides',
        {
          huya: {
            ...huya,
            platform_specific_config: { api_mode: null, platform: undefined },
          },
        },
        { shouldDirty: true },
      );
      form.setValue(
        'download_retry_policy',
        { max_retries: 5 },
        { shouldDirty: true },
      );
    });

    const newer: Values = {
      ...STORED,
      output_folder: '/elsewhere',
      platform_overrides: {
        huya: {
          output_folder: '/huya-2',
          platform_specific_config: { api_mode: 'WUP', platform: 'pc' },
        },
        douyu: { record_danmu: true },
        bigo: { record_danmu: false },
      },
    };
    rerender({ id: 'a', values: newer });

    expect(result.current.form.getValues()).toEqual({
      output_folder: '/elsewhere',
      download_retry_policy: { max_retries: 5 },
      credential_selection: { mode: 'inherit' },
      platform_overrides: {
        huya: {
          output_folder: '/huya-2',
          platform_specific_config: { api_mode: null, platform: 'pc' },
        },
        bigo: { record_danmu: false },
      },
    });
    expect(result.current.isDirty).toBe(true);

    // Undoing the edits leaves the newer record, not the one first loaded.
    act(() => {
      const { form } = result.current;
      form.setValue('platform_overrides', newer.platform_overrides, {
        shouldDirty: true,
      });
      form.setValue('download_retry_policy', null, { shouldDirty: true });
    });
    expect(result.current.isDirty).toBe(false);
  });

  it('keeps a chosen account selection whole when the stored one changes kind', () => {
    const { result, rerender } = mount();
    const chosen = { mode: 'fixed', credential_id: 'mine' };
    act(() =>
      result.current.form.setValue('credential_selection', chosen, {
        shouldDirty: true,
      }),
    );
    rerender({
      id: 'a',
      values: {
        ...STORED,
        credential_selection: { mode: 'pool', credential_ids: ['x'] },
      },
    });
    expect(result.current.form.getValues('credential_selection')).toEqual(
      chosen,
    );
  });

  it('keeps a mounted field the user cleared to undefined', async () => {
    const { result, rerender } = mount();
    await act(async () => result.current.folder.onChange(undefined));
    rerender({
      id: 'a',
      values: { ...STORED, credential_selection: { mode: 'none' } },
    });
    expect(result.current.form.getValues('output_folder')).toBeUndefined();
    expect(result.current.isDirty).toBe(true);
  });

  it('follows the record while nothing is edited, also after a save', async () => {
    const { result, rerender } = mount();
    rerender({ id: 'a', values: { ...STORED, output_folder: '/second' } });
    expect(result.current.folder.value).toBe('/second');
    expect(result.current.isDirty).toBe(false);

    await act(async () => result.current.folder.onChange('/typed'));
    act(() => {
      const onSaved = startSave(result.current.form);
      onSaved({ ...STORED, output_folder: '/typed' });
    });
    rerender({ id: 'a', values: { ...STORED, output_folder: '/third' } });
    expect(result.current.folder.value).toBe('/third');
    expect(result.current.isDirty).toBe(false);
  });

  it('keeps what the user edits while a save is under way', async () => {
    const { result } = mount();
    await act(async () => result.current.folder.onChange('/typed '));
    const onSaved = startSave(result.current.form);
    act(() =>
      result.current.form.setValue(
        'platform_overrides.huya.output_folder',
        '/late',
        {
          shouldDirty: true,
        },
      ),
    );
    // The server trims what was submitted.
    act(() => onSaved({ ...STORED, output_folder: '/typed' }));

    expect(result.current.folder.value).toBe('/typed');
    expect(
      result.current.form.getValues('platform_overrides.huya.output_folder'),
    ).toBe('/late');
    expect(result.current.isDirty).toBe(true);
  });

  it('starts over for another record', async () => {
    const { result, rerender } = mount();
    await act(async () => result.current.folder.onChange('/typed'));
    rerender({ id: 'b', values: STORED });
    expect(result.current.folder.value).toBe('/rec');
    expect(result.current.isDirty).toBe(false);
  });
});
