import { zodResolver } from '@hookform/resolvers/zod';
import { fireEvent, screen, waitFor } from '@testing-library/react';
import { useForm, type Resolver } from 'react-hook-form';
import { describe, expect, it, vi } from 'vitest';

import {
  ChannelFormSchema,
  type ChannelFormData,
} from '@/api/schemas/notifications';
import { Form } from '@/components/ui/form';
import { renderWithProviders } from '@/test/render';
import { DEFAULT_SETTINGS } from '../../channel-form';
import { TelegramForm } from '../telegram-form';

function renderTelegramForm(onSubmit = vi.fn()) {
  function Harness() {
    const form = useForm<ChannelFormData>({
      resolver: zodResolver(ChannelFormSchema) as Resolver<ChannelFormData>,
      defaultValues: {
        name: 'Telegram alerts',
        channel_type: 'Telegram',
        settings: {
          ...DEFAULT_SETTINGS.Telegram,
          bot_token: '123456:ABC-DEF',
          chat_id: '-1001234567890',
        } as never,
      },
    });

    return (
      <Form {...form}>
        <form onSubmit={form.handleSubmit(onSubmit)}>
          <TelegramForm />
          <button type="submit">Save</button>
        </form>
      </Form>
    );
  }

  renderWithProviders(<Harness />);
  return { onSubmit };
}

describe('TelegramForm topic routing disclosure', () => {
  it('re-expands a collapsed disclosure with an invalid topic ID on repeated submit attempts', async () => {
    const { onSubmit } = renderTelegramForm();
    const toggle = screen.getByRole('button', {
      name: /Forum topic routing/i,
    });
    expect(toggle).toHaveAttribute('aria-expanded', 'false');

    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute('aria-expanded', 'true');

    const defaultTopicInput = screen.getByLabelText(/Default topic ID/i);
    fireEvent.change(defaultTopicInput, { target: { value: '0' } });

    // Collapse the disclosure with an invalid value inside, then submit.
    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute('aria-expanded', 'false');

    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => {
      expect(toggle).toHaveAttribute('aria-expanded', 'true');
    });
    expect(onSubmit).not.toHaveBeenCalled();

    // Collapse again and re-submit: submitCount increments and re-opens the disclosure.
    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute('aria-expanded', 'false');
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => {
      expect(toggle).toHaveAttribute('aria-expanded', 'true');
    });
  });
});
