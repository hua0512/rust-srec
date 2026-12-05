import { describe, expect, it } from 'vitest';
import { DEFAULT_SETTINGS } from '../channel-form';
import {
  EmailSettingsSchema,
  TelegramSettingsSchema,
} from '@/api/schemas/notifications';

describe('channel form defaults', () => {
  it('seeds Email with the keys EmailChannelSettings requires', () => {
    // `smtp_host`, `from_address` and `to_addresses` are the user's to fill in, so the seed is
    // intentionally invalid until then; the rest must already round-trip.
    const result = EmailSettingsSchema.safeParse({
      ...DEFAULT_SETTINGS.Email,
      smtp_host: 'smtp.example.com',
      from_address: 'notifier@example.com',
      to_addresses: ['ops@example.com'],
    });

    expect(result.success).toBe(true);
  });

  it('seeds Telegram defaults that round-trip and coerces topic ID inputs', () => {
    const base = {
      ...DEFAULT_SETTINGS.Telegram,
      bot_token: '123456:ABC-DEF',
      chat_id: '-1001234567890',
    };

    expect(TelegramSettingsSchema.safeParse(base).success).toBe(true);

    // Topic IDs coerce numeric form strings to integers and empty strings to null
    // (avoiding JS `Number('') === 0` which would fail `.positive()` when clearing a field).
    const validTopics = TelegramSettingsSchema.safeParse({
      ...base,
      message_thread_id: '42',
      topic_routes: {
        stream: '101',
        download: '',
      },
    });
    expect(validTopics.success).toBe(true);
    if (validTopics.success) {
      expect(validTopics.data.message_thread_id).toBe(42);
      expect(validTopics.data.topic_routes).toEqual({
        stream: 101,
        download: null,
      });
    }
  });
});

describe('email settings credentials', () => {
  const base = {
    smtp_host: 'smtp.example.com',
    smtp_port: 587,
    from_address: 'notifier@example.com',
    to_addresses: ['ops@example.com'],
    use_tls: true,
    min_priority: 8,
    locale: '',
    enabled: true,
  };

  it('accepts an unauthenticated relay', () => {
    const result = EmailSettingsSchema.safeParse({
      ...base,
      username: '',
      password: '',
    });

    expect(result.success).toBe(true);
  });

  it('accepts a complete credential pair', () => {
    const result = EmailSettingsSchema.safeParse({
      ...base,
      username: 'notifier',
      password: 'hunter2',
    });

    expect(result.success).toBe(true);
  });

  // `EmailChannel::build_transport` errors on a half-configured pair rather than silently
  // dropping it, so the form has to reject the same input.
  it('rejects a username with no password', () => {
    const result = EmailSettingsSchema.safeParse({
      ...base,
      username: 'notifier',
      password: '',
    });

    expect(result.success).toBe(false);
    expect(result.error?.issues[0]?.path).toEqual(['password']);
  });

  it('rejects a password with no username', () => {
    const result = EmailSettingsSchema.safeParse({
      ...base,
      username: '   ',
      password: 'hunter2',
    });

    expect(result.success).toBe(false);
    expect(result.error?.issues[0]?.path).toEqual(['username']);
  });
});
