import { fireEvent, screen } from '@testing-library/react';
import { BackendApiError } from '@/lib/api-error';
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

function connected(status: Record<string, unknown> = {}) {
  return {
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
      ...status,
    },
  };
}

describe('CloudDrive2ConnectionCard', () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it('connects, shows the saved connection, and never shows the token again', async () => {
    statusMock.mockResolvedValue(NOT_CONFIGURED);
    connectMock.mockResolvedValue(connected());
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
    expect(screen.getByText('http://192.168.1.10:19798')).toBeInTheDocument();
    expect(screen.getByText('abcd***.com')).toBeInTheDocument();
    expect(screen.getByText('rust-srec uploads')).toBeInTheDocument();
    expect(screen.queryByLabelText('API Token')).not.toBeInTheDocument();

    // Disconnecting offers the same server again, but not the token.
    fireEvent.click(screen.getByRole('button', { name: 'Disconnect' }));
    expect(await screen.findByLabelText('API Token')).toHaveValue('');
    expect(screen.getByRole('textbox', { name: 'Server URL' })).toHaveValue(
      'http://192.168.1.10:19798',
    );
  });

  it('shows why CloudDrive2 refused the connection and keeps the inputs', async () => {
    statusMock.mockResolvedValue(NOT_CONFIGURED);
    connectMock.mockRejectedValue(
      new BackendApiError(502, 'Bad Gateway', {
        code: 'CLOUDDRIVE2_UNREACHABLE',
        message: 'CloudDrive2 did not answer at this server URL',
        details: { reason: 'CloudDrive2 is not reachable: connection refused' },
      }),
    );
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

    expect(
      await screen.findByText('CloudDrive2 did not answer at this server URL'),
    ).toBeInTheDocument();
    expect(
      screen.getByText('CloudDrive2 is not reachable: connection refused'),
    ).toBeInTheDocument();
    expect(screen.getByLabelText('API Token')).toHaveValue('secret-token');
    expect(screen.queryByText('Connected')).not.toBeInTheDocument();
  });

  it('warns about permissions that look missing and about a token limited to a folder', async () => {
    statusMock.mockResolvedValue(
      connected({
        missing_permissions: ['allow_write', 'allow_modify_transfer_tasks'],
        token_root_dir: '/115/Recordings',
      }),
    );
    renderWithProviders(<CloudDrive2ConnectionCard />);

    expect(
      await screen.findByText(/may be missing permissions/),
    ).toBeInTheDocument();
    expect(screen.getByText('Upload files')).toBeInTheDocument();
    expect(screen.getByText('Manage transfer tasks')).toBeInTheDocument();
    expect(screen.queryByText('allow_write')).not.toBeInTheDocument();
    expect(
      screen.getByText(/limited to the folder \/115\/Recordings/),
    ).toBeInTheDocument();
  });
});
