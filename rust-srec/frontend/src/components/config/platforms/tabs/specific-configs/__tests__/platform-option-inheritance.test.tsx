import { fireEvent, screen } from '@testing-library/react';
import { useForm, type UseFormReturn } from 'react-hook-form';

import { platformOptionsFormValue } from '@/components/config/platforms/platform-options-value';
import { Form } from '@/components/ui/form';
import { chooseOption, renderWithProviders } from '@/test/render';
import { PlatformSpecificTab } from '../../platform-specific-tab';

type Values = { platform_specific_config: Record<string, unknown> };

/** A template's or streamer's options for `platformName`. */
function renderOverride(
  platformName: string,
  stored: Record<string, unknown> = {},
) {
  let form!: UseFormReturn<Values>;
  function Harness() {
    form = useForm<Values>({
      defaultValues: {
        platform_specific_config: platformOptionsFormValue(
          platformName,
          stored,
        )!,
      },
    });
    return (
      <Form {...form}>
        <PlatformSpecificTab
          form={form}
          platformName={platformName}
          inherited
        />
      </Form>
    );
  }
  renderWithProviders(<Harness />);
  return () => form.getValues('platform_specific_config');
}

describe('platform options of an override layer', () => {
  it.each([
    ['huya', 'Extraction API Mode', 'api_mode', 'MP'],
    [
      'douyin',
      'TTWID Management Mode',
      'ttwid_management_mode',
      'per-streamer',
    ],
  ])(
    'returns the %s option "%s" to inheriting',
    async (platformName, label, key, stored) => {
      const options = renderOverride(platformName, { [key]: stored });
      const select = screen.getByRole('combobox', { name: label });

      await chooseOption(select, 'Inherited');

      expect(select).toHaveTextContent('Inherited');
      expect(options()[key]).toBeNull();
    },
  );

  it('does not present the built-in Douyu rate as this layer’s choice', () => {
    const options = renderOverride('douyu');
    const rate = screen.getByLabelText('Quality Rate');
    expect(rate).toHaveValue('');
    expect(rate).toHaveAttribute('placeholder', 'Inherited');

    fireEvent.change(rate, { target: { value: '3' } });
    fireEvent.blur(rate);
    expect(options()).toMatchObject({ rate: 3, only_audio: false });

    fireEvent.change(rate, { target: { value: '' } });
    fireEvent.blur(rate);
    expect(options()).toMatchObject({ rate: null, only_audio: null });
  });

  it('returns the Twitch codecs to inheriting', () => {
    const options = renderOverride('twitch', {
      supported_codecs: ['h265', 'h264'],
    });
    expect(
      screen.getByRole('switch', { name: 'Allow H.265 (HEVC)' }),
    ).toBeChecked();

    fireEvent.click(screen.getByRole('radio', { name: 'Inherited' }));

    expect(options().supported_codecs).toBeNull();
    // An unchecked switch would say this layer turns the codec off.
    expect(
      screen.queryByRole('switch', { name: 'Allow H.265 (HEVC)' }),
    ).not.toBeInTheDocument();
  });

  it.each([
    ['soop', 'stream_password'],
    ['bigo', 'stream_password'],
    ['twitcasting', 'password'],
  ])('clears a stored %s password', (platformName, key) => {
    const options = renderOverride(platformName, { [key]: 'secret' });
    const input = screen.getByLabelText('Stream Password');

    fireEvent.change(input, { target: { value: '' } });

    expect(input).toHaveValue('');
    expect(options()[key]).toBeNull();
  });
});
