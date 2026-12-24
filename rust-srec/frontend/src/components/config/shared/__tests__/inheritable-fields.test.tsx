import type { ReactElement } from 'react';
import { fireEvent, screen } from '@testing-library/react';
import { useForm, type UseFormReturn } from 'react-hook-form';

import { Form } from '@/components/ui/form';
import { chooseOption, renderWithProviders } from '@/test/render';
import { DanmuStatisticsCard } from '../danmu-statistics-card';
import { danmuStatisticsFormValue } from '../danmu-statistics-value';
import { OutputSettingsCard } from '../output-settings-card';
import { RetryPolicyForm } from '../retry-policy-form';

type Values = Record<string, unknown>;

function renderFields(
  stored: Values,
  fields: (form: UseFormReturn<Values>) => ReactElement,
) {
  let form!: UseFormReturn<Values>;
  function Harness() {
    form = useForm<Values>({ defaultValues: stored });
    return <Form {...form}>{fields(form)}</Form>;
  }
  renderWithProviders(<Harness />);
  return (name: string) => form.getValues(name);
}

/** The number input under `label`. */
function numberInput(label: string) {
  return screen
    .getByText(label)
    .closest('[data-slot="form-item"]')!
    .querySelector('input')!;
}

const POLICY = {
  max_retries: 5,
  initial_delay_ms: 500,
  max_delay_ms: 8000,
  backoff_multiplier: 1.5,
  use_jitter: false,
};

describe('retry policy', () => {
  const renderPolicy = (stored: unknown) =>
    renderFields({ download_retry_policy: stored }, (form) => (
      <RetryPolicyForm form={form} name="download_retry_policy" />
    ));

  it('takes only whole counts and delays from 0 up', () => {
    const value = renderPolicy(POLICY);
    for (const [label, entered] of [
      ['Max Retries', '2.5'],
      ['Initial Delay (ms)', '-1'],
      ['Backoff Multiplier', '1.2'],
    ]) {
      fireEvent.change(numberInput(label), { target: { value: entered } });
    }
    expect(value('download_retry_policy')).toEqual({
      ...POLICY,
      max_retries: 2,
      initial_delay_ms: 0,
      backoff_multiplier: 1.2,
    });
  });

  it('keeps every field that was edited', () => {
    const value = renderPolicy(null);

    fireEvent.click(screen.getByRole('radio', { name: 'Custom' }));
    const retries = numberInput('Max Retries');
    fireEvent.change(retries, { target: { value: '7' } });
    fireEvent.change(numberInput('Initial Delay (ms)'), {
      target: { value: '5000' },
    });

    expect(retries).toHaveValue(7);
    expect(value('download_retry_policy')).toMatchObject({
      max_retries: 7,
      initial_delay_ms: 5000,
    });
  });

  it('can go back to the inherited policy', () => {
    const value = renderPolicy(POLICY);
    expect(numberInput('Max Retries')).toHaveValue(5);

    fireEvent.click(screen.getByRole('radio', { name: 'Inherited / Default' }));

    expect(value('download_retry_policy')).toBeNull();
    expect(screen.queryByText('Max Retries')).not.toBeInTheDocument();
  });
});

describe('danmu statistics', () => {
  const renderStatistics = (
    stored: Parameters<typeof danmuStatisticsFormValue>[0],
    { inherited }: { inherited: boolean },
  ) =>
    renderFields(
      { danmu_statistics: danmuStatisticsFormValue(stored) },
      (form) => <DanmuStatisticsCard form={form} inherited={inherited} />,
    );

  it('clears a stored number', () => {
    const value = renderStatistics(
      { enabled: true, max_highlights: 20 },
      { inherited: false },
    );
    const input = numberInput('Highlights to keep');

    fireEvent.change(input, { target: { value: '' } });

    expect(input).toHaveValue(null);
    expect(value('danmu_statistics.max_highlights')).toBeNull();
  });

  it('shows and restores inheriting on an override layer', () => {
    const value = renderStatistics(
      { enabled: false, top_talkers: 50 },
      { inherited: true },
    );
    expect(screen.getByRole('radio', { name: 'Off' })).toBeChecked();

    fireEvent.click(screen.getByRole('radio', { name: 'Inherit' }));

    // Any field left behind would keep replacing the inherited statistics as a whole.
    expect(value('danmu_statistics')).toEqual(danmuStatisticsFormValue(null));
    expect(screen.getByRole('radio', { name: 'Inherit' })).toBeChecked();
  });
});

describe('output settings', () => {
  it('unsets a stored choice and a stored folder', async () => {
    const value = renderFields(
      { output_file_format: 'mp4', output_folder: '/recordings' },
      (form) => <OutputSettingsCard form={form} />,
    );
    const format = screen.getByRole('combobox', { name: 'Output Format' });

    await chooseOption(format, 'Global Default');
    fireEvent.change(screen.getByLabelText('Output Folder'), {
      target: { value: '' },
    });

    expect(format).toHaveTextContent('Global Default');
    expect(value('output_file_format')).toBeNull();
    // A streamer's empty text would override the folder with an empty one.
    expect(value('output_folder')).toBeNull();
  });
});
