import { waitFor } from '@testing-library/react';

import {
  BrowserNotificationListener,
  formatBrowserNotification,
} from '../browser-notification-listener';
import type { NotificationEventLog } from '@/api/schemas/notifications';
import { setBrowserNotificationsEnabled } from '@/lib/notification-state';
import { listEvents } from '@/server/functions/notifications';
import { renderWithProviders, testI18n } from '@/test/render';

vi.mock('@/server/functions/notifications', () => ({ listEvents: vi.fn() }));
vi.mock('@tanstack/react-router', () => ({ useNavigate: () => vi.fn() }));

function log(payload: string): NotificationEventLog {
  return {
    id: '00000000-0000-4000-8000-000000000000',
    event_type: 'credential_invalid',
    priority: 10,
    payload,
    created_at: 0,
  };
}

describe('formatBrowserNotification', () => {
  it('shows the platform and reason of a credential event, whose fields sit under `event`', () => {
    const payload = JSON.stringify({
      Credential: {
        event: {
          type: 'invalid',
          platform: 'bilibili',
          reason: 'Cookie expired',
        },
      },
    });

    expect(formatBrowserNotification(log(payload), testI18n()).body).toBe(
      'bilibili — Cookie expired',
    );
  });
});

describe('BrowserNotificationListener', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    localStorage.clear();
  });

  it('announces the first critical event logged after it is switched on', async () => {
    const shown = vi.fn();
    vi.stubGlobal(
      'Notification',
      class {
        static permission = 'granted';
        constructor(title: string) {
          shown(title);
        }
      },
    );
    vi.mocked(listEvents).mockResolvedValue({
      items: [],
      total: 0,
      limit: 50,
      offset: 0,
    });
    setBrowserNotificationsEnabled(true);
    const { client } = renderWithProviders(<BrowserNotificationListener />);
    await waitFor(() => expect(listEvents).toHaveBeenCalledTimes(1));

    vi.mocked(listEvents).mockResolvedValue({
      items: [{ ...log('{}'), created_at: Date.now() + 1 }],
      total: 1,
      limit: 50,
      offset: 0,
    });
    await client.refetchQueries();

    await waitFor(() =>
      expect(shown).toHaveBeenCalledWith('rust-srec: credential_invalid'),
    );
  });
});
