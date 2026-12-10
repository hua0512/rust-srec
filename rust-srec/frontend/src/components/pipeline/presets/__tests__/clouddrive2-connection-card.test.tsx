import { fireEvent, screen } from '@testing-library/react';
import { renderWithProviders } from '@/test/render';
import { CloudDrive2ConnectionCard } from '../processors/clouddrive2-connection-card';

const statusMock = vi.fn();
const connectMock = vi.fn();
const disconnectMock = vi.fn();

vi.mock('@/server/functions/clouddrive2', () => ({
  getCloudDrive2Status: (...args: unknown[]) => statusMock(...args),
  connectCloudDrive2: (...args: unknown[]) => connectMock(...args),
  disconnectCloudDrive2: (...args: unknown[]) => disconnectMock(...args),
}));

const NOT_CONFIGURED = { configured: false, server_url: null, status: null };

const CONNECTED = {
  configured: true,
  server_url: 'http://192.168.1.10:19798',
  status: {
    reachable: true,
    error: null,
    server_ready: true,
    cd2_logged_in: true,
    cd2_user: 'abcd***.com',
    token_accepted: true,
    token_name: 'rust-srec uploads',
    token_root_dir: '/',
    token_expires_in_secs: null,
    permissions_known: true,
    missing_permissions: [],
  },
};

describe('CloudDrive2ConnectionCard', () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it('connects, shows the saved connection, and never shows the token again', async () => {
    statusMock.mockResolvedValue(NOT_CONFIGURED);
    connectMock.mockResolvedValue(CONNECTED);
    disconnectMock.mockResolvedValue(NOT_CONFIGURED);
    renderWithProviders(<CloudDrive2ConnectionCard />);

    fireEvent.change(
      await screen.findByRole('textbox', { name: 'Server URL' }),
      {
        target: { value: 'http://192.168.1.10:19798' },
      },
    );
    fireEvent.change(screen.getByLabelText('API Token'), {
      target: { value: 'secret-token' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Connect' }));

    expect(await screen.findByText('Connected')).toBeInTheDocument();
    expect(screen.queryByLabelText('API Token')).not.toBeInTheDocument();

    // Disconnecting offers the same server again, but not the token.
    fireEvent.click(screen.getByRole('button', { name: 'Disconnect' }));
    expect(await screen.findByLabelText('API Token')).toHaveValue('');
    expect(screen.getByRole('textbox', { name: 'Server URL' })).toHaveValue(
      'http://192.168.1.10:19798',
    );
  });
});
