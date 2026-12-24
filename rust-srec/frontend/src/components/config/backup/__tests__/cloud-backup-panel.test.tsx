import { fireEvent, screen, waitFor } from '@testing-library/react';
import { toast } from 'sonner';

import { queryKeys } from '@/api/query-keys';
import type {
  CloudBackupItem,
  CloudBackupListResponse,
  CloudBackupStatus,
  ImportResult,
} from '@/api/schemas/cloud-backup';
import type { LicenseStatus } from '@/api/schemas/license';
import { BackendApiError } from '@/lib/api-error';
import { saveBlob } from '@/lib/save-file';
import {
  deleteCloudBackup,
  getCloudBackupStatus,
  listCloudBackups,
  restoreCloudBackup,
  setupCloudBackup,
} from '@/server/functions/cloudBackups';
import { newQueryClient, renderWithProviders } from '@/test/render';
import {
  RecoveryKeyDialog,
  extractRecoveryKeyFromText,
  formatRecoveryKeyFile,
} from '../cloud-backup-dialogs';
import { CloudBackupPanel } from '../cloud-backup-panel';

vi.mock('sonner', () => ({
  toast: { success: vi.fn(), error: vi.fn(), info: vi.fn() },
}));

vi.mock('@/lib/save-file', () => ({ saveBlob: vi.fn() }));

vi.mock('@/server/functions/cloudBackups', () => ({
  getCloudBackupStatus: vi.fn(),
  updateCloudBackupSettings: vi.fn(),
  setupCloudBackup: vi.fn(),
  rotateCloudBackupPassphrase: vi.fn(),
  listCloudBackups: vi.fn(),
  createCloudBackup: vi.fn(),
  restoreCloudBackup: vi.fn(),
  deleteCloudBackup: vi.fn(),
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
    status: 'active',
    plan: 'premium',
    features: ['config_sync'],
    updates_until: 1_800_000_000,
    expires_at: 1_810_000_000,
    refreshed_at: null,
    source: 'file',
    license_id: 'lic_test',
    network_route: 'auto',
    offline: false,
    ...overrides,
  };
}

function makeStatus(
  overrides: Partial<CloudBackupStatus> = {},
): CloudBackupStatus {
  return {
    configured: true,
    auto_backup_enabled: true,
    install_label: 'Home NAS',
    last_backup_at: 1_764_830_000,
    last_backup_id: 'bk_01jf8k4m',
    last_backup_error: null,
    offline: false,
    ...overrides,
  };
}

function makeBackup(overrides: Partial<CloudBackupItem> = {}): CloudBackupItem {
  return {
    id: 'bk_01jf8k4m',
    size_bytes: 368_640,
    app_version: '0.9.0',
    install_label: 'Home NAS',
    created_at: 1_764_830_000,
    ...overrides,
  };
}

function makeList(
  backups: CloudBackupItem[] = [makeBackup()],
  overrides: Partial<CloudBackupListResponse> = {},
): CloudBackupListResponse {
  return {
    backups,
    quota: {
      count: backups.length,
      max_versions: 30,
      total_bytes: backups.reduce((sum, item) => sum + item.size_bytes, 0),
      max_total_bytes: 50 * 1024 * 1024,
      max_backup_bytes: 10 * 1024 * 1024,
    },
    read_only: false,
    retention_until: null,
    ...overrides,
  };
}

function makeImportResult(): ImportResult {
  return {
    success: true,
    message: 'Restored',
    stats: {
      templates_created: 1,
      templates_updated: 0,
      templates_deleted: 0,
      streamers_created: 2,
      streamers_updated: 0,
      streamers_deleted: 0,
      engines_created: 0,
      engines_updated: 0,
      engines_deleted: 0,
      platforms_updated: 1,
      channels_created: 0,
      channels_updated: 0,
      channels_deleted: 0,
    },
  };
}

describe('CloudBackupPanel', () => {
  beforeEach(() => {
    vi.mocked(getCloudBackupStatus).mockReset();
    vi.mocked(setupCloudBackup).mockReset();
    vi.mocked(listCloudBackups).mockReset();
    vi.mocked(restoreCloudBackup).mockReset();
    vi.mocked(deleteCloudBackup).mockReset();
    vi.mocked(toast.success).mockReset();
    vi.mocked(toast.error).mockReset();
  });

  it('stays completely hidden without calling cloud backup endpoints on servers without capability', () => {
    const client = newQueryClient();
    client.setQueryData(queryKeys.health, makeHealth([]));

    const { container } = renderWithProviders(<CloudBackupPanel />, { client });

    expect(container).toBeEmptyDOMElement();
    expect(getCloudBackupStatus).not.toHaveBeenCalled();
    expect(listCloudBackups).not.toHaveBeenCalled();
  });

  it('stays hidden when updates_expired probe returns 403 FEATURE_NOT_ENABLED', async () => {
    const client = newQueryClient();
    client.setQueryData(
      queryKeys.health,
      makeHealth(
        ['license_management'],
        makeLicense({ status: 'updates_expired', features: [] }),
      ),
    );
    vi.mocked(getCloudBackupStatus).mockRejectedValue(
      new BackendApiError(403, 'Forbidden', {
        code: 'FEATURE_NOT_ENABLED',
        message: 'config_sync not included',
      }),
    );

    const { container } = renderWithProviders(<CloudBackupPanel />, { client });

    await waitFor(() => {
      expect(getCloudBackupStatus).toHaveBeenCalledTimes(1);
    });
    await waitFor(() => {
      expect(container).toBeEmptyDOMElement();
    });
    expect(listCloudBackups).not.toHaveBeenCalled();
  });

  it('skips remote backup list fetch and hides write actions when offline mode is active', async () => {
    const client = newQueryClient();
    client.setQueryData(
      queryKeys.health,
      makeHealth(['license_management', 'config_sync'], makeLicense()),
    );
    vi.mocked(getCloudBackupStatus).mockResolvedValue(
      makeStatus({ offline: true }),
    );

    renderWithProviders(<CloudBackupPanel />, { client });

    expect(
      await screen.findByText('Cloud backups paused in offline mode'),
    ).toBeInTheDocument();
    expect(listCloudBackups).not.toHaveBeenCalled();
    expect(
      screen.queryByRole('button', { name: 'Back up now' }),
    ).not.toBeInTheDocument();
  });

  it('handles 409 key-exists conflict with explicit overwrite confirmation and gates one-time recovery key dismissal', async () => {
    const client = newQueryClient();
    client.setQueryData(
      queryKeys.health,
      makeHealth(['license_management', 'config_sync'], makeLicense()),
    );
    vi.mocked(getCloudBackupStatus).mockResolvedValue(
      makeStatus({ configured: false, install_label: '' }),
    );
    vi.mocked(listCloudBackups).mockResolvedValue(makeList([]));
    vi.mocked(setupCloudBackup)
      .mockRejectedValueOnce(
        new BackendApiError(409, 'Conflict', {
          code: 'CONFLICT',
          message: 'No writable state directory configured',
        }),
      )
      .mockRejectedValueOnce(
        new BackendApiError(409, 'Conflict', {
          code: 'KEY_ALREADY_EXISTS',
          message: 'A cloud backup key already exists for this account',
        }),
      )
      .mockResolvedValueOnce({
        configured: true,
        recovery_key: 'SRK1-TEST-RECOVERY-KEY-1234',
        auto_backup_enabled: true,
        install_label: 'Home NAS',
      });

    renderWithProviders(<CloudBackupPanel />, { client });

    const passInput = await screen.findByLabelText('Sync passphrase');
    const confirmInput = screen.getByLabelText('Confirm sync passphrase');
    const labelInput = screen.getByLabelText('Device label (optional)');
    const submitBtn = screen.getByRole('button', {
      name: 'Create encryption key',
    });

    expect(submitBtn).toBeDisabled();
    fireEvent.change(passInput, { target: { value: 'correct-horse-battery' } });
    fireEvent.change(confirmInput, {
      target: { value: 'correct-horse-battery' },
    });
    fireEvent.change(labelInput, { target: { value: '  Home NAS  ' } });
    expect(submitBtn).toBeEnabled();

    // A non-KEY_ALREADY_EXISTS 409 surfaces its error toast without showing the overwrite prompt.
    fireEvent.click(submitBtn);
    await waitFor(() => {
      expect(toast.error).toHaveBeenCalledWith(
        'No writable state directory configured',
      );
    });
    expect(
      screen.queryByText('An encryption key already exists for this account'),
    ).not.toBeInTheDocument();

    // A KEY_ALREADY_EXISTS 409 opens the explicit unlock-or-overwrite conflict prompt.
    fireEvent.click(submitBtn);

    expect(
      await screen.findByText(
        'An encryption key already exists for this account',
      ),
    ).toBeInTheDocument();
    expect(setupCloudBackup).toHaveBeenCalledWith({
      data: {
        mode: 'create',
        passphrase: 'correct-horse-battery',
        force_overwrite: false,
        auto_backup_enabled: true,
        install_label: 'Home NAS',
      },
    });

    fireEvent.click(
      screen.getByRole('button', { name: 'Overwrite existing key…' }),
    );
    fireEvent.click(
      await screen.findByRole('button', { name: 'Overwrite key' }),
    );

    await waitFor(() => {
      expect(setupCloudBackup).toHaveBeenLastCalledWith({
        data: {
          mode: 'create',
          passphrase: 'correct-horse-battery',
          force_overwrite: true,
          auto_backup_enabled: true,
          install_label: 'Home NAS',
        },
      });
    });

    expect(
      await screen.findByTestId('cloud-backup-recovery-key'),
    ).toHaveTextContent('SRK1-TEST-RECOVERY-KEY-1234');

    const doneBtn = screen.getByRole('button', { name: 'Done' });
    expect(doneBtn).toBeDisabled();

    fireEvent.click(
      screen.getByRole('checkbox', {
        name: /I have saved this recovery key in a safe place/i,
      }),
    );
    expect(doneBtn).toBeEnabled();
    fireEvent.click(doneBtn);

    await waitFor(() => {
      expect(
        screen.queryByTestId('cloud-backup-recovery-key'),
      ).not.toBeInTheDocument();
    });
  });

  it('keeps a half-filled setup form when a status refetch fails', async () => {
    const client = newQueryClient();
    client.setQueryData(
      queryKeys.health,
      makeHealth(['license_management', 'config_sync'], makeLicense()),
    );
    vi.mocked(getCloudBackupStatus).mockResolvedValueOnce(
      makeStatus({ configured: false, install_label: '' }),
    );
    vi.mocked(listCloudBackups).mockResolvedValue(makeList([]));
    renderWithProviders(<CloudBackupPanel />, { client });
    const passphrase = await screen.findByLabelText('Sync passphrase');
    fireEvent.change(passphrase, {
      target: { value: 'correct-horse-battery' },
    });

    vi.mocked(getCloudBackupStatus).mockRejectedValue(new Error('offline'));
    const queryKey = queryKeys.cloudBackups.status();
    await client.invalidateQueries({ queryKey });
    await waitFor(() =>
      expect(client.getQueryState(queryKey)?.status).toBe('error'),
    );

    expect(screen.getByLabelText('Sync passphrase')).toHaveValue(
      'correct-horse-battery',
    );
  });

  it('defaults to unlock when existing cloud snapshots are detected and omits new_passphrase unless opted in', async () => {
    const client = newQueryClient();
    client.setQueryData(
      queryKeys.health,
      makeHealth(['license_management', 'config_sync'], makeLicense()),
    );
    vi.mocked(getCloudBackupStatus).mockResolvedValue(
      makeStatus({ configured: false, install_label: '' }),
    );
    vi.mocked(listCloudBackups).mockResolvedValue(
      makeList([makeBackup({ id: 'bk_existing_1' })]),
    );
    vi.mocked(setupCloudBackup).mockResolvedValue({
      configured: true,
      recovery_key: null,
      auto_backup_enabled: true,
      install_label: '',
    });

    renderWithProviders(<CloudBackupPanel />, { client });

    // Existing snapshot triggers the Unlock path automatically.
    expect(
      await screen.findByText('Unlock existing cloud backups'),
    ).toBeInTheDocument();
    // Restore stays disabled until this device is unlocked.
    expect(screen.getByRole('button', { name: 'Restore' })).toBeDisabled();

    fireEvent.click(screen.getByRole('button', { name: 'Recovery key' }));
    fireEvent.change(screen.getByLabelText('Recovery key'), {
      target: { value: '  SRK1-ABCDEF1234  ' },
    });
    fireEvent.click(
      screen.getByRole('button', { name: 'Unlock cloud backups' }),
    );

    await waitFor(() => {
      expect(setupCloudBackup).toHaveBeenCalledWith({
        data: {
          mode: 'unlock_recovery_key',
          recovery_key: 'SRK1-ABCDEF1234',
          auto_backup_enabled: true,
        },
      });
    });
    const sentPayload = vi.mocked(setupCloudBackup).mock.calls[0][0].data;
    expect(sentPayload).not.toHaveProperty('new_passphrase');
  });

  it('enters read-only recovery mode when updates_expired and hides write actions while keeping restore available', async () => {
    const client = newQueryClient();
    client.setQueryData(
      queryKeys.health,
      makeHealth(
        ['license_management'],
        makeLicense({ status: 'updates_expired', features: [] }),
      ),
    );
    vi.mocked(getCloudBackupStatus).mockResolvedValue(
      makeStatus({ configured: true }),
    );
    vi.mocked(listCloudBackups).mockResolvedValue(
      makeList([makeBackup()], {
        read_only: true,
        retention_until: 1_790_000_000,
      }),
    );

    renderWithProviders(<CloudBackupPanel />, { client });

    expect(
      await screen.findByText('Read-only recovery window'),
    ).toBeInTheDocument();
    expect(
      screen.queryByRole('button', { name: 'Back up now' }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole('button', { name: 'Settings' }),
    ).not.toBeInTheDocument();
    expect(
      screen.getByRole('switch', { name: 'Daily automatic backups' }),
    ).toBeDisabled();
    expect(
      await screen.findByRole('button', { name: 'Restore' }),
    ).toBeEnabled();
  });

  it('restores with safe cross-device defaults and invalidates configuration queries on success', async () => {
    const client = newQueryClient();
    client.setQueryData(
      queryKeys.health,
      makeHealth(['license_management', 'config_sync'], makeLicense()),
    );
    vi.mocked(getCloudBackupStatus).mockResolvedValue(makeStatus());
    vi.mocked(listCloudBackups).mockResolvedValue(
      makeList([makeBackup({ id: 'bk_restore_target' })]),
    );
    vi.mocked(restoreCloudBackup).mockResolvedValue(makeImportResult());
    const invalidateSpy = vi.spyOn(client, 'invalidateQueries');

    renderWithProviders(<CloudBackupPanel />, { client });

    fireEvent.click(await screen.findByRole('button', { name: 'Restore' }));

    expect(await screen.findByText('Restore Cloud Backup')).toBeInTheDocument();
    expect(
      screen.getByRole('checkbox', { name: /Keep current output folder/i }),
    ).toBeChecked();
    expect(
      screen.getByRole('checkbox', { name: /Restore user accounts/i }),
    ).not.toBeChecked();

    fireEvent.click(screen.getByRole('button', { name: 'Confirm Restore' }));

    await waitFor(() => {
      expect(restoreCloudBackup).toHaveBeenCalledWith({
        data: {
          id: 'bk_restore_target',
          mode: 'merge',
          include_users: false,
          preserve_output_folder: true,
        },
      });
    });

    expect(await screen.findByText('Restore Successful')).toBeInTheDocument();
    expect(invalidateSpy).toHaveBeenCalledWith({
      queryKey: queryKeys.config.all,
    });
    expect(invalidateSpy).toHaveBeenCalledWith({
      queryKey: queryKeys.streamers.all,
    });
  });

  it('clears a stale device filter and refetches remaining snapshots when the last snapshot for that device is deleted', async () => {
    const client = newQueryClient();
    client.setQueryData(
      queryKeys.health,
      makeHealth(['license_management', 'config_sync'], makeLicense()),
    );
    const nasBackup = makeBackup({
      id: 'bk_nas_1',
      install_label: 'Home NAS',
      created_at: 1_764_830_000,
    });
    const macBackup = makeBackup({
      id: 'bk_mac_1',
      install_label: 'MacBook Pro',
      created_at: 1_764_700_000,
    });
    vi.mocked(getCloudBackupStatus).mockResolvedValue(makeStatus());
    vi.mocked(listCloudBackups)
      .mockResolvedValueOnce(makeList([nasBackup, macBackup]))
      .mockResolvedValueOnce(makeList([nasBackup]));
    vi.mocked(deleteCloudBackup).mockResolvedValue({
      deleted: true,
      id: 'bk_mac_1',
    });

    renderWithProviders(<CloudBackupPanel />, { client });

    fireEvent.click(
      await screen.findByRole('button', { name: 'MacBook Pro · 1' }),
    );
    expect(screen.queryByText('bk_nas_1')).not.toBeInTheDocument();
    expect(screen.getByText('bk_mac_1')).toBeInTheDocument();

    fireEvent.click(
      screen.getByRole('button', { name: 'Delete cloud backup' }),
    );
    expect(deleteCloudBackup).not.toHaveBeenCalled();

    fireEvent.click(await screen.findByRole('button', { name: 'Delete' }));

    await waitFor(() => {
      expect(deleteCloudBackup).toHaveBeenCalledWith({
        data: { id: 'bk_mac_1' },
      });
    });

    // After refetch returns only Home NAS, the stale MacBook Pro filter resets
    // automatically so the user is not stranded on an empty filtered list.
    expect(await screen.findByText('bk_nas_1')).toBeInTheDocument();
    expect(screen.queryByText('bk_mac_1')).not.toBeInTheDocument();
    expect(
      screen.queryByRole('button', { name: /MacBook Pro/ }),
    ).not.toBeInTheDocument();
  });

  it('claims a recovery key is on disk only when that is known', async () => {
    renderWithProviders(
      <RecoveryKeyDialog recoveryKey="SRK1-ABCD-1234" onClose={vi.fn()} />,
    );
    const download = () =>
      fireEvent.click(screen.getByRole('button', { name: 'Download .txt' }));

    vi.mocked(saveBlob).mockRejectedValueOnce(new Error('disk full'));
    download();
    await waitFor(() => expect(toast.error).toHaveBeenCalledOnce());

    // A browser takes the file over without saying what became of it.
    vi.mocked(saveBlob).mockResolvedValueOnce(null);
    download();
    await waitFor(() => expect(toast.info).toHaveBeenCalledOnce());
    expect(toast.success).not.toHaveBeenCalled();

    vi.mocked(saveBlob).mockResolvedValueOnce('/home/me/Downloads/key.txt');
    download();
    await screen.findByRole('button', { name: 'Downloaded' });
  });

  it('round-trips recovery key .txt files and rejects prose containing the SRK1 prefix', () => {
    const sampleKey =
      'SRK1-AABBCCDD-11223344-55667788-99AABBCC-DDEEFF00-12345678-9ABCDEF0-11223344-CAFEBABE';
    const fileText = formatRecoveryKeyFile(
      sampleKey,
      new Date('2026-12-05T10:00:00.000Z'),
    );
    expect(extractRecoveryKeyFromText(fileText)).toBe(sampleKey);
    expect(
      extractRecoveryKeyFromText(sampleKey.toLowerCase().replaceAll('-', ' ')),
    ).toBe(sampleKey.toLowerCase().replaceAll('-', ' '));
    expect(
      extractRecoveryKeyFromText(
        'SRK1 is the prefix for cloud backup recovery keys.',
      ),
    ).toBeNull();
  });
});
