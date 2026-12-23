import { zodResolver } from '@hookform/resolvers/zod';
import {
  act,
  fireEvent,
  screen,
  waitFor,
  within,
} from '@testing-library/react';
import { useForm } from 'react-hook-form';
import type { z } from 'zod';
import { Form } from '@/components/ui/form';
import { PlatformConfigFormSchema } from '@/api/schemas';
import { queryKeys } from '@/api/query-keys';
import { PlatformSpecificTab } from '../../platform-specific-tab';
import { newQueryClient, renderWithProviders } from '@/test/render';

const PlatformFormSchema = PlatformConfigFormSchema.partial();
type PlatformFormValues = z.infer<typeof PlatformFormSchema>;

type Batch = boolean | null | undefined;

const platformValues = (batch_detection: Batch) => ({
  platform_specific_config:
    batch_detection === undefined ? {} : { batch_detection },
});

function batchFrom(data: unknown): unknown {
  if (!data || typeof data !== 'object') return undefined;
  const config = (data as Record<string, unknown>).platform_specific_config;
  if (!config || typeof config !== 'object') return undefined;
  return (config as Record<string, unknown>).batch_detection;
}

function renderHuyaFields(
  batch_detection?: Batch,
  capabilities: string[] = ['huya_batch_detection'],
  inherited = false,
) {
  const onSave = vi.fn();
  let getValues!: () => unknown;
  let isDirty!: () => boolean;
  let reset!: (next: Batch) => void;

  const client = newQueryClient();
  client.setQueryData(queryKeys.health, {
    status: 'healthy',
    version: '0.8.0',
    uptime_secs: 1,
    cpu_usage: 0,
    memory_usage: 0,
    components: [],
    capabilities,
  });

  function Harness() {
    const form = useForm<PlatformFormValues>({
      defaultValues: platformValues(batch_detection),
      resolver: zodResolver(PlatformFormSchema),
    });
    getValues = () => form.getValues();
    isDirty = () => form.formState.isDirty;
    reset = (next) => form.reset(platformValues(next));
    return (
      <Form {...form}>
        <form onSubmit={form.handleSubmit(onSave)}>
          <PlatformSpecificTab
            form={form}
            platformName="huya"
            inherited={inherited}
          />
          <button type="submit">Save</button>
          <button
            type="button"
            onClick={() => form.reset(platformValues(batch_detection))}
          >
            Cancel
          </button>
        </form>
      </Form>
    );
  }

  renderWithProviders(<Harness />, { client });
  return { onSave, getValues, isDirty, reset };
}

describe('Huya batch detection', () => {
  it('requires the huya_batch_detection capability rather than another platform capability', () => {
    renderHuyaFields(undefined, ['douyin_batch_detection']);
    expect(
      screen.getByRole('switch', { name: /Batch Detection/ }),
    ).toBeDisabled();
  });

  it('keeps undefined unset, saves explicit on/off, and adopts resets', async () => {
    const { onSave, getValues, isDirty, reset } = renderHuyaFields(undefined);
    const toggle = screen.getByRole('switch', { name: /Batch Detection/ });
    expect(toggle).not.toBeChecked();
    expect(batchFrom(getValues())).toBeUndefined();
    expect(isDirty()).toBe(false);

    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(onSave).toHaveBeenCalledTimes(1));
    expect(batchFrom(onSave.mock.calls[0][0])).toBeUndefined();

    fireEvent.click(toggle);
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(onSave).toHaveBeenCalledTimes(2));
    expect(batchFrom(onSave.mock.calls[1][0])).toBe(true);

    fireEvent.click(toggle);
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(onSave).toHaveBeenCalledTimes(3));
    expect(batchFrom(onSave.mock.calls[2][0])).toBe(false);

    act(() => reset(true));
    expect(
      screen.getByRole('switch', { name: /Batch Detection/ }),
    ).toBeChecked();
    act(() => reset(false));
    expect(
      screen.getByRole('switch', { name: /Batch Detection/ }),
    ).not.toBeChecked();
    expect(batchFrom(getValues())).toBe(false);
    act(() => reset(undefined));
    expect(
      screen.getByRole('switch', { name: /Batch Detection/ }),
    ).not.toBeChecked();
    expect(batchFrom(getValues())).toBeUndefined();
  });

  it('forwards inherited mode to the batch detection control', async () => {
    const { onSave } = renderHuyaFields(true, ['huya_batch_detection'], true);
    const group = screen.getByRole('radiogroup', { name: /Batch Detection/ });
    expect(within(group).getByRole('radio', { name: 'On' })).toBeChecked();

    fireEvent.click(within(group).getByRole('radio', { name: 'Inherit' }));
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(onSave).toHaveBeenCalledTimes(1));
    expect(batchFrom(onSave.mock.calls[0][0])).toBeNull();
  });

  it('allows batch detection in raw JSON and removing it restores inheritance', async () => {
    const { getValues, onSave } = renderHuyaFields(true);
    fireEvent.click(screen.getByRole('button', { name: 'JSON' }));
    const textarea = screen.getByPlaceholderText('{ ... }');

    fireEvent.change(textarea, {
      target: { value: '{"batch_detection":false}' },
    });
    expect(batchFrom(getValues())).toBe(false);

    fireEvent.change(textarea, {
      target: { value: '{"batch_detection":null}' },
    });
    expect(batchFrom(getValues())).toBeNull();

    fireEvent.change(textarea, { target: { value: '{}' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(onSave).toHaveBeenCalled());
    expect(batchFrom(onSave.mock.calls[0][0])).toBeUndefined();
  });
});
