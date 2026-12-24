import { zodResolver } from '@hookform/resolvers/zod';
import { act, fireEvent, screen } from '@testing-library/react';
import { useState } from 'react';
import { useForm, type UseFormReturn } from 'react-hook-form';
import { z } from 'zod';

import { PlatformOptionsFormSchema } from '@/api/schemas/platform-configs';
import { Form } from '@/components/ui/form';
import { platformOptionsFormValue } from '../../platform-options-value';
import { PlatformSpecificTab } from '../platform-specific-tab';
import { renderWithProviders } from '@/test/render';

const Schema = z.object({
  platform_specific_config: PlatformOptionsFormSchema,
});
type Values = z.input<typeof Schema>;

const editor = () =>
  screen.getByPlaceholderText('{ ... }') as HTMLTextAreaElement;

function renderEditor(
  initial?: Record<string, unknown>,
  // A platform without a form view opens straight into the JSON editor.
  platformName = 'unknown',
) {
  let form!: UseFormReturn<Values>;
  let setTabOpen!: (open: boolean) => void;
  const onSave = vi.fn();
  function Harness() {
    const [tabOpen, setOpen] = useState(true);
    setTabOpen = setOpen;
    form = useForm<Values>({
      resolver: zodResolver(Schema),
      defaultValues: { platform_specific_config: initial },
    });
    return (
      <Form {...form}>
        {tabOpen && (
          <PlatformSpecificTab form={form} platformName={platformName} />
        )}
      </Form>
    );
  }
  renderWithProviders(<Harness />);
  if (platformName !== 'unknown') {
    fireEvent.click(screen.getByRole('button', { name: 'JSON' }));
  }
  return {
    textarea: editor(),
    save: async () => {
      await act(() =>
        form.handleSubmit((data) => onSave(data.platform_specific_config))(),
      );
      return onSave.mock.calls.at(-1)?.[0] as unknown;
    },
    reopenTab: () => {
      act(() => setTabOpen(false));
      act(() => setTabOpen(true));
    },
    stored: () => form.getValues('platform_specific_config'),
    form: () => form,
  };
}

async function type(textarea: HTMLTextAreaElement, value: string) {
  await act(async () => {
    fireEvent.change(textarea, { target: { value } });
  });
}

describe('platform raw JSON editor', () => {
  it('shows the saved options as indented JSON', () => {
    const { textarea } = renderEditor({ cdn: 'ws-h5' });

    expect(textarea.value).toBe('{\n  "cdn": "ws-h5"\n}');
  });

  it('leaves compact JSON exactly as typed', async () => {
    const { textarea, stored } = renderEditor();

    await type(textarea, '{"cdn":"hw-h5"}');

    expect(textarea.value).toBe('{"cdn":"hw-h5"}');
    expect(stored()).toEqual({ cdn: 'hw-h5' });
  });

  it('saves nothing until broken JSON is fixed', async () => {
    const { textarea, save } = renderEditor({ cdn: 'ws-h5' });

    await type(textarea, '{"cdn":');

    expect(textarea.value).toBe('{"cdn":');
    expect(screen.getByText(/Invalid JSON/)).toBeInTheDocument();
    expect(await save()).toBeUndefined();

    await type(textarea, '{"cdn":"hw-h5"}');

    expect(screen.queryByText(/Invalid JSON/)).not.toBeInTheDocument();
    expect(await save()).toEqual({ cdn: 'hw-h5' });
  });

  it('keeps broken JSON when the tab is left and opened again', async () => {
    const { textarea, reopenTab } = renderEditor({ cdn: 'ws-h5' }, 'douyu');

    await type(textarea, '{"cdn":');
    reopenTab();

    expect(editor().value).toBe('{"cdn":');
    // A field of the form view would replace the text with its own option.
    expect(screen.getByRole('button', { name: 'Form' })).toBeDisabled();
  });

  it('drops broken JSON when the form is reset', async () => {
    const { textarea, form } = renderEditor({ cdn: 'ws-h5' });

    await type(textarea, '{"cdn":');
    act(() => form().reset());

    expect(textarea.value).toBe('{\n  "cdn": "ws-h5"\n}');
    expect(screen.queryByText(/Invalid JSON/)).not.toBeInTheDocument();
  });

  it('accepts every option the server reads and names a key it refuses', async () => {
    const { textarea, save } = renderEditor({}, 'douyu');
    const options = {
      onlyAudio: true,
      split_on_title_change: true,
      streamlink: { binary_path: '/opt/streamlink', extra_args: ['--no-ads'] },
    };

    await type(textarea, JSON.stringify(options));
    expect(await save()).toEqual(options);

    await type(textarea, '{"device_id":"0123"}');
    expect(screen.getByText(/Invalid JSON.*device_id/)).toBeInTheDocument();
  });

  it('clears the options when the box is emptied', async () => {
    const { textarea, stored } = renderEditor({ cdn: 'ws-h5' });

    await type(textarea, '');

    expect(stored()).toBeNull();
  });

  it('adopts options loaded from outside the editor', async () => {
    const { textarea, form } = renderEditor({ cdn: 'ws-h5' });

    await type(textarea, '{"cdn":"hw-h5"}');
    act(() => form().reset({ platform_specific_config: { cdn: 'tct-h5' } }));

    expect(textarea.value).toBe('{\n  "cdn": "tct-h5"\n}');
  });

  it('displays seeded all-undefined platform options as empty rather than {}', () => {
    const { textarea } = renderEditor(
      platformOptionsFormValue('bigo', null) as Record<string, unknown>,
    );

    expect(textarea.value).toBe('');
  });
});
