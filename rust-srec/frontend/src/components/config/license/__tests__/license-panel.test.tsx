import { fireEvent, screen, waitFor } from '@testing-library/react';
import { toast } from 'sonner';

import { queryKeys } from '@/api/query-keys';
import type { LicenseStatus } from '@/api/schemas/license';
import { useHasBackendCapability } from '@/hooks/use-backend-capabilities';
import { BackendApiError } from '@/lib/api-error';
import { SettingsMenu } from '@/components/sidebar/settings-menu';
import {
  deleteLicense,
  getLicenseStatus,
  updateLicense,
} from '@/server/functions/license';
import { getSystemHealth } from '@/server/functions/system';
import { newQueryClient, renderWithProviders } from '@/test/render';
import { LicensePanel } from '../license-panel';

vi.mock('sonner', () => ({
  toast: { success: vi.fn(), error: vi.fn() },
}));

vi.mock('@tanstack/react-router', async () => ({
  Link: (await import('@/test/router')).MockLink,
  useLocation: (opts?: { select?: (loc: { pathname: string }) => unknown }) => {
    const loc = { pathname: '/config/global' };
    return opts?.select ? opts.select(loc) : loc;
  },
}));

vi.mock('@/server/functions/license', () => ({
  getLicenseStatus: vi.fn(),
  updateLicense: vi.fn(),
  deleteLicense: vi.fn(),
}));

vi.mock('@/server/functions/system', () => ({
  getSystemHealth: vi.fn(),
}));

function makeHealth(capabilities: string[], license?: LicenseStatus | null) {
  return {
    status: 'healthy',
    version: '0.9.0',
    uptime_secs: 60,
    cpu_usage: 0,
    memory_usage: 0,
    components: [],
    capabilities,
    ...(license !== undefined ? { license } : {}),
  };
}

function makeLicense(overrides: Partial<LicenseStatus> = {}): LicenseStatus {
  return {
    status: 'none',
    plan: null,
    features: [],
    updates_until: null,
    expires_at: null,
    refreshed_at: null,
    source: 'none',
    license_id: null,
    network_route: 'auto',
    offline: false,
    ...overrides,
  };
}

function CapabilityProbe({ capability }: { capability: string }) {
  const enabled = useHasBackendCapability(capability);
  return (
    <output data-testid={`capability-${capability}`}>
      {enabled ? 'enabled' : 'disabled'}
    </output>
  );
}

describe('Settings License capability gating and management', () => {
  beforeEach(() => {
    vi.mocked(getLicenseStatus).mockReset();
    vi.mocked(updateLicense).mockReset();
    vi.mocked(deleteLicense).mockReset();
    vi.mocked(getSystemHealth).mockReset();
    vi.mocked(toast.success).mockReset();
    vi.mocked(toast.error).mockReset();
  });

  it('hides the License settings link when license_management is absent and shows it when declared', () => {
    const ossClient = newQueryClient();
    ossClient.setQueryData(queryKeys.health, makeHealth([]));
    const first = renderWithProviders(<SettingsMenu isOpen />, {
      client: ossClient,
    });
    expect(
      screen.queryByRole('link', { name: 'License' }),
    ).not.toBeInTheDocument();
    first.unmount();

    const licensedClient = newQueryClient();
    licensedClient.setQueryData(
      queryKeys.health,
      makeHealth(['license_management']),
    );
    renderWithProviders(<SettingsMenu isOpen />, { client: licensedClient });
    expect(screen.getByRole('link', { name: 'License' })).toHaveAttribute(
      'href',
      '/config/license',
    );
  });

  it('shows a retryable error without calling /api/license when /api/health fails', async () => {
    const client = newQueryClient();
    const installed = makeLicense({
      status: 'active',
      source: 'file',
      license_id: 'lic_ok',
    });
    vi.mocked(getSystemHealth)
      .mockRejectedValueOnce(new Error('backend unreachable'))
      .mockResolvedValueOnce(makeHealth(['license_management'], installed));
    vi.mocked(getLicenseStatus).mockResolvedValue(installed);

    renderWithProviders(<LicensePanel />, { client });

    expect(
      await screen.findByText('Failed to load license status'),
    ).toBeInTheDocument();
    expect(screen.getByText('backend unreachable')).toBeInTheDocument();
    expect(
      screen.queryByText(
        'License management is not enabled on this server instance.',
      ),
    ).not.toBeInTheDocument();
    expect(getLicenseStatus).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole('button', { name: 'Retry' }));

    expect(await screen.findByText('lic_ok')).toBeInTheDocument();
    expect(getSystemHealth).toHaveBeenCalledTimes(2);
    expect(getLicenseStatus).toHaveBeenCalledTimes(1);
  });

  it('shows an unavailable notice without calling /api/license when license_management is absent', () => {
    const client = newQueryClient();
    client.setQueryData(queryKeys.health, makeHealth([]));

    renderWithProviders(<LicensePanel />, { client });

    expect(
      screen.getByText(
        'License management is not enabled on this server instance.',
      ),
    ).toBeInTheDocument();
    expect(getLicenseStatus).not.toHaveBeenCalled();
  });

  it('invalidates and refetches /api/health immediately after activation so capability-gated features unlock', async () => {
    const client = newQueryClient();
    client.setQueryData(queryKeys.health, makeHealth(['license_management']));

    const activated = makeLicense({
      status: 'active',
      plan: 'Pro',
      features: ['douyin_batch_detection'],
      updates_until: 1_800_000_000,
      expires_at: 1_810_000_000,
      source: 'file',
      license_id: 'lic_abcd',
      network_route: 'auto',
    });

    vi.mocked(getLicenseStatus).mockResolvedValue(makeLicense());
    vi.mocked(updateLicense).mockResolvedValue(activated);
    vi.mocked(getSystemHealth).mockResolvedValue(
      makeHealth(['license_management', 'douyin_batch_detection'], activated),
    );

    renderWithProviders(
      <>
        <CapabilityProbe capability="douyin_batch_detection" />
        <LicensePanel />
      </>,
      { client },
    );

    const tokenInput = await screen.findByLabelText('License token');
    expect(
      screen.getByTestId('capability-douyin_batch_detection'),
    ).toHaveTextContent('disabled');

    fireEvent.change(tokenInput, { target: { value: '  srec_live_token  ' } });
    fireEvent.click(screen.getByRole('button', { name: 'Activate license' }));

    await waitFor(() => {
      expect(updateLicense).toHaveBeenCalledWith({
        data: { token: 'srec_live_token' },
      });
    });

    await waitFor(() => {
      expect(getSystemHealth).toHaveBeenCalledTimes(1);
      expect(
        screen.getByTestId('capability-douyin_batch_detection'),
      ).toHaveTextContent('enabled');
    });

    // Activation collapses the key drawer once the license becomes active.
    expect(screen.queryByLabelText('License token')).not.toBeInTheDocument();
    expect(screen.getByText('lic_abcd')).toBeInTheDocument();
  });

  it('confirms removal, calls DELETE /api/license, and immediately refreshes /api/health', async () => {
    const client = newQueryClient();
    const installed = makeLicense({
      status: 'active',
      features: ['douyin_batch_detection'],
      source: 'file',
      license_id: 'lic_abcd',
    });
    const cleared = makeLicense();
    client.setQueryData(
      queryKeys.health,
      makeHealth(['license_management', 'douyin_batch_detection'], installed),
    );

    vi.mocked(getLicenseStatus).mockResolvedValue(installed);
    vi.mocked(deleteLicense).mockResolvedValue(cleared);
    vi.mocked(getSystemHealth).mockResolvedValue(
      makeHealth(['license_management'], cleared),
    );

    renderWithProviders(
      <>
        <CapabilityProbe capability="douyin_batch_detection" />
        <LicensePanel />
      </>,
      { client },
    );

    fireEvent.click(await screen.findByRole('button', { name: 'Manage key' }));
    const removeButton = await screen.findByRole('button', {
      name: 'Remove license',
    });
    expect(
      screen.getByTestId('capability-douyin_batch_detection'),
    ).toHaveTextContent('enabled');

    fireEvent.click(removeButton);
    expect(deleteLicense).not.toHaveBeenCalled();

    fireEvent.click(await screen.findByRole('button', { name: 'Remove' }));

    await waitFor(() => {
      expect(deleteLicense).toHaveBeenCalledTimes(1);
      expect(getSystemHealth).toHaveBeenCalledTimes(1);
      expect(
        screen.getByTestId('capability-douyin_batch_detection'),
      ).toHaveTextContent('disabled');
    });
  });

  it('skips redundant PUT when re-selecting the active network route, disables unavailable Asia route, and clears stale conflict notices on route change', async () => {
    const client = newQueryClient();
    const initial = makeLicense({
      status: 'active',
      source: 'file',
      network_route: 'auto',
    });
    const updated = makeLicense({
      status: 'active',
      source: 'file',
      network_route: 'global',
    });
    client.setQueryData(
      queryKeys.health,
      makeHealth(['license_management'], initial),
    );

    vi.mocked(getLicenseStatus).mockResolvedValue(initial);
    vi.mocked(updateLicense)
      .mockRejectedValueOnce(
        new BackendApiError(409, 'Conflict', {
          message: 'Route locked by pending verification',
        }),
      )
      .mockResolvedValueOnce(updated);
    vi.mocked(getSystemHealth).mockResolvedValue(
      makeHealth(['license_management'], updated),
    );

    renderWithProviders(<LicensePanel />, { client });

    const autoBtn = await screen.findByRole('button', { name: 'Auto' });
    const globalBtn = screen.getByRole('button', { name: 'Global' });
    const asiaBtn = screen.getByRole('button', { name: /Asia/ });

    expect(autoBtn).toHaveAttribute('aria-pressed', 'true');
    expect(asiaBtn).toBeDisabled();

    fireEvent.click(autoBtn);
    expect(updateLicense).not.toHaveBeenCalled();

    fireEvent.click(globalBtn);
    expect(
      await screen.findByText('Route locked by pending verification'),
    ).toBeInTheDocument();

    fireEvent.click(globalBtn);
    await waitFor(() => {
      expect(updateLicense).toHaveBeenLastCalledWith({
        data: { network_route: 'global' },
      });
      expect(
        screen.queryByText('License change rejected'),
      ).not.toBeInTheDocument();
    });
    expect(globalBtn).toHaveAttribute('aria-pressed', 'true');
  });

  it('hides key mutation controls for env-managed licenses and drops the conflict banner once 409 resyncs to env', async () => {
    const envLicense = makeLicense({
      status: 'updates_expired',
      source: 'env',
      license_id: 'lic_env01',
      offline: true,
    });

    // A stale UI with the key drawer open that sends a write against an
    // env-managed server receives 409, resyncs to the server's read-only env
    // state, force-closes the drawer, hides Manage key, and does not leave a
    // duplicate red conflict alert stacked under the env-managed notice.
    const conflictClient = newQueryClient();
    const fileLicense = makeLicense({
      status: 'active',
      source: 'file',
      license_id: 'lic_file01',
    });
    conflictClient.setQueryData(
      queryKeys.health,
      makeHealth(['license_management'], fileLicense),
    );
    vi.mocked(getLicenseStatus)
      .mockResolvedValueOnce(fileLicense)
      .mockResolvedValueOnce(envLicense);
    vi.mocked(getSystemHealth).mockResolvedValue(
      makeHealth(['license_management'], envLicense),
    );
    vi.mocked(updateLicense).mockRejectedValue(
      new BackendApiError(409, 'Conflict', {
        message: 'License is managed by environment variable',
      }),
    );

    renderWithProviders(<LicensePanel />, { client: conflictClient });

    fireEvent.click(await screen.findByRole('button', { name: 'Manage key' }));
    const tokenInput = await screen.findByLabelText('License token');
    fireEvent.change(tokenInput, { target: { value: 'srec_new_token' } });
    fireEvent.click(screen.getByRole('button', { name: 'Replace license' }));

    await waitFor(() => {
      expect(getLicenseStatus).toHaveBeenCalledTimes(2);
      expect(getSystemHealth).toHaveBeenCalledTimes(1);
      expect(screen.queryByLabelText('License token')).not.toBeInTheDocument();
      expect(
        screen.queryByRole('button', { name: 'Manage key' }),
      ).not.toBeInTheDocument();
      expect(
        screen.getByText('Managed by environment variable'),
      ).toBeInTheDocument();
    });
    expect(
      screen.queryByText('License change rejected'),
    ).not.toBeInTheDocument();
    expect(toast.error).toHaveBeenCalledWith(
      'License is managed by environment variable',
    );
  });
});
