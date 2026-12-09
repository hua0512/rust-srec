import { fireEvent, screen, waitFor } from '@testing-library/react';
import { toast } from 'sonner';

import { queryKeys } from '@/api/query-keys';
import type { LicenseStatus } from '@/api/schemas/license';
import {
  clearPendingLicenseDeepLink,
  listenLicenseDeepLinkReceived,
  peekPendingLicenseDeepLink,
} from '@/desktop/desktop-license-deep-link';
import { BackendApiError } from '@/lib/api-error';
import { getLicenseStatus, updateLicense } from '@/server/functions/license';
import { getSystemHealth } from '@/server/functions/system';
import { newQueryClient, renderWithProviders } from '@/test/render';
import { isDesktopBuild } from '@/utils/desktop';
import { isTauriRuntime } from '@/utils/tauri';

import { DesktopLicenseDeepLinkListener } from '../desktop-license-deep-link-listener';

vi.mock('sonner', () => ({
  toast: { success: vi.fn(), error: vi.fn(), info: vi.fn() },
}));

vi.mock('@/utils/desktop', () => ({
  isDesktopBuild: vi.fn(() => true),
}));

vi.mock('@/utils/tauri', () => ({
  isTauriRuntime: vi.fn(() => true),
}));

vi.mock('@/desktop/desktop-license-deep-link', async (importOriginal) => {
  const actual =
    await importOriginal<
      typeof import('@/desktop/desktop-license-deep-link')
    >();
  return {
    ...actual,
    peekPendingLicenseDeepLink: vi.fn(),
    clearPendingLicenseDeepLink: vi.fn(),
    listenLicenseDeepLinkReceived: vi.fn(),
  };
});

vi.mock('@/server/functions/license', () => ({
  getLicenseStatus: vi.fn(),
  updateLicense: vi.fn(),
}));

vi.mock('@/server/functions/system', () => ({
  getSystemHealth: vi.fn(),
}));

function makeHealth(capabilities: string[]) {
  return {
    status: 'healthy',
    version: '0.9.0',
    uptime_secs: 60,
    cpu_usage: 0,
    memory_usage: 0,
    components: [],
    capabilities,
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

describe('DesktopLicenseDeepLinkListener', () => {
  let emitDeepLink: (() => void) | null = null;
  let queuedToken: string | null = null;

  beforeEach(() => {
    emitDeepLink = null;
    queuedToken = null;
    vi.mocked(isDesktopBuild).mockReturnValue(true);
    vi.mocked(isTauriRuntime).mockReturnValue(true);
    vi.mocked(peekPendingLicenseDeepLink).mockReset();
    vi.mocked(peekPendingLicenseDeepLink).mockImplementation(
      async () => queuedToken,
    );
    vi.mocked(clearPendingLicenseDeepLink).mockReset();
    vi.mocked(clearPendingLicenseDeepLink).mockImplementation(async (token) => {
      if (queuedToken === token) {
        queuedToken = null;
        return true;
      }
      return false;
    });
    vi.mocked(listenLicenseDeepLinkReceived).mockReset();
    vi.mocked(listenLicenseDeepLinkReceived).mockImplementation(
      async (handler) => {
        emitDeepLink = handler;
        return () => {
          emitDeepLink = null;
        };
      },
    );
    vi.mocked(getLicenseStatus).mockReset();
    vi.mocked(updateLicense).mockReset();
    vi.mocked(getSystemHealth).mockReset();
    vi.mocked(toast.success).mockReset();
    vi.mocked(toast.error).mockReset();
    vi.mocked(toast.info).mockReset();
    delete (globalThis as Record<string, unknown>).__RUST_SREC_BACKEND_MODE__;
    delete (globalThis as Record<string, unknown>).__RUST_SREC_REMOTE_URL__;
  });

  it('requires explicit confirmation before replacing an existing license and invalidates health on confirm', async () => {
    const incomingToken = 'rsl1.eyJsaWMiOiJsaWNfbmV3In0.signature_value_123456';
    const installed = makeLicense({
      status: 'active',
      source: 'file',
      license_id: 'lic_existing',
      plan: 'premium',
    });
    const replaced = makeLicense({
      status: 'active',
      source: 'file',
      license_id: 'lic_new',
      plan: 'premium',
      features: ['douyin_batch_detection'],
    });

    queuedToken = incomingToken;
    vi.mocked(getSystemHealth).mockResolvedValue(
      makeHealth(['license_management']),
    );
    vi.mocked(getLicenseStatus).mockResolvedValueOnce(installed);
    vi.mocked(updateLicense).mockResolvedValueOnce(replaced);

    const client = newQueryClient();
    const invalidateSpy = vi.spyOn(client, 'invalidateQueries');

    renderWithProviders(<DesktopLicenseDeepLinkListener />, { client });

    // Dialog opens showing existing license and redacted token without mutating.
    expect(
      await screen.findByText('Replace existing license?'),
    ).toBeInTheDocument();
    expect(screen.getByText('lic_existing')).toBeInTheDocument();
    expect(screen.queryByText(incomingToken)).not.toBeInTheDocument();
    expect(updateLicense).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole('button', { name: 'Replace license' }));

    await waitFor(() => {
      expect(updateLicense).toHaveBeenCalledWith({
        data: { token: incomingToken },
      });
    });

    await waitFor(() => {
      expect(
        screen.queryByText('Replace existing license?'),
      ).not.toBeInTheDocument();
    });
    expect(queuedToken).toBeNull();
    expect(client.getQueryData(queryKeys.license)).toEqual(replaced);
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: queryKeys.health });
    expect(toast.success).toHaveBeenCalled();
  });

  it('discards the pending token without calling updateLicense when canceled', async () => {
    const incomingToken = 'rsl1.eyJsaWMiOiJsaWNfY2FuY2VsIn0.signature_999999';
    vi.mocked(getSystemHealth).mockResolvedValue(
      makeHealth(['license_management']),
    );
    vi.mocked(getLicenseStatus).mockResolvedValueOnce(makeLicense());

    renderWithProviders(<DesktopLicenseDeepLinkListener />);

    await waitFor(() => expect(emitDeepLink).not.toBeNull());
    queuedToken = incomingToken;
    emitDeepLink?.();

    expect(await screen.findByText('Activate license?')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));

    await waitFor(() => {
      expect(screen.queryByText('Activate license?')).not.toBeInTheDocument();
    });
    expect(queuedToken).toBeNull();
    expect(updateLicense).not.toHaveBeenCalled();
  });

  it('rejects deep links when license_management is absent or license is env-managed', async () => {
    const tokenA = 'rsl1.eyJsaWMiOiJsaWNfb3NzIn0.signature_111111';
    const tokenB = 'rsl1.eyJsaWMiOiJsaWNfZW52In0.signature_222222';

    queuedToken = tokenA;
    vi.mocked(getSystemHealth)
      .mockResolvedValueOnce(makeHealth([]))
      .mockResolvedValueOnce(makeHealth(['license_management']));
    vi.mocked(getLicenseStatus).mockResolvedValueOnce(
      makeLicense({ status: 'active', source: 'env', license_id: 'lic_env' }),
    );

    const client = newQueryClient();
    renderWithProviders(<DesktopLicenseDeepLinkListener />, { client });

    await waitFor(() => {
      expect(toast.info).toHaveBeenCalled();
    });
    expect(queuedToken).toBeNull();
    expect(getLicenseStatus).not.toHaveBeenCalled();
    expect(updateLicense).not.toHaveBeenCalled();

    // Clear health cache so second deep link observes updated capabilities.
    client.removeQueries({ queryKey: queryKeys.health });
    await waitFor(() => expect(emitDeepLink).not.toBeNull());
    queuedToken = tokenB;
    emitDeepLink?.();

    await waitFor(() => {
      expect(toast.error).toHaveBeenCalled();
    });
    expect(queuedToken).toBeNull();
    expect(
      screen.queryByText('Replace existing license?'),
    ).not.toBeInTheDocument();
    expect(updateLicense).not.toHaveBeenCalled();
  });

  it('defers an overlapping deep link during in-flight activation and re-prompts as Replace after completion', async () => {
    const tokenA = 'rsl1.eyJsaWMiOiJsaWNfZmlyc3QifQ.signature_AAAAAA';
    const tokenB = 'rsl1.eyJsaWMiOiJsaWNfc2Vjb25kIn0.signature_BBBBBB';
    const activatedA = makeLicense({
      status: 'active',
      source: 'file',
      license_id: 'lic_first',
      plan: 'premium',
    });

    let resolveFirstMutation!: (status: LicenseStatus) => void;
    vi.mocked(updateLicense).mockImplementationOnce(
      () =>
        new Promise<LicenseStatus>((resolve) => {
          resolveFirstMutation = resolve;
        }),
    );

    queuedToken = tokenA;
    vi.mocked(getSystemHealth).mockResolvedValue(
      makeHealth(['license_management']),
    );
    vi.mocked(getLicenseStatus)
      .mockResolvedValueOnce(makeLicense())
      .mockResolvedValueOnce(activatedA);

    renderWithProviders(<DesktopLicenseDeepLinkListener />);

    expect(await screen.findByText('Activate license?')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Activate license' }));

    await waitFor(() => {
      expect(updateLicense).toHaveBeenCalledWith({ data: { token: tokenA } });
    });

    // While tokenA is still saving, tokenB arrives via deep link.
    queuedToken = tokenB;
    emitDeepLink?.();

    // Must not swap or trigger a premature second status check while saving.
    expect(getLicenseStatus).toHaveBeenCalledTimes(1);

    // Finish tokenA activation -> clears only tokenA (leaving tokenB), then
    // re-inspects tokenB against the freshly installed lic_first!
    resolveFirstMutation(activatedA);

    expect(
      await screen.findByText('Replace existing license?'),
    ).toBeInTheDocument();
    expect(screen.getByText('lic_first')).toBeInTheDocument();
    expect(queuedToken).toBe(tokenB);
  });

  it('preserves pending token on transient status failure and displays remote server + handles 409 conflict', async () => {
    const token = 'rsl1.eyJsaWMiOiJsaWNfcmVtb3RlIn0.signature_CCCCCC';
    (globalThis as Record<string, unknown>).__RUST_SREC_BACKEND_MODE__ =
      'remote';
    (globalThis as Record<string, unknown>).__RUST_SREC_REMOTE_URL__ =
      'https://srec.example.com';

    queuedToken = token;
    vi.mocked(getSystemHealth).mockResolvedValue(
      makeHealth(['license_management']),
    );
    vi.mocked(getLicenseStatus)
      .mockRejectedValueOnce(new Error('401 unauthorized'))
      .mockResolvedValueOnce(makeLicense());
    vi.mocked(updateLicense).mockRejectedValueOnce(
      new BackendApiError(409, 'Conflict', {
        error: 'Managed by RUST_SREC_LICENSE',
      }),
    );

    const client = newQueryClient();
    const invalidateSpy = vi.spyOn(client, 'invalidateQueries');

    renderWithProviders(<DesktopLicenseDeepLinkListener />, { client });

    // Transient getLicenseStatus error MUST NOT clear queuedToken from Rust.
    await waitFor(() => {
      expect(toast.error).toHaveBeenCalled();
    });
    expect(clearPendingLicenseDeepLink).not.toHaveBeenCalled();
    expect(queuedToken).toBe(token);

    // Re-triggering (e.g. after re-login) succeeds and displays remote server.
    emitDeepLink?.();
    expect(await screen.findByText('Activate license?')).toBeInTheDocument();
    expect(screen.getByText('https://srec.example.com')).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: 'Activate license' }));

    await waitFor(() => {
      expect(invalidateSpy).toHaveBeenCalledWith({
        queryKey: queryKeys.license,
      });
      expect(invalidateSpy).toHaveBeenCalledWith({
        queryKey: queryKeys.health,
      });
    });
    expect(queuedToken).toBeNull();
  });
});
