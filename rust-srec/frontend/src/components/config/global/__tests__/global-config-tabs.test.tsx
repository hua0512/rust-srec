import { fireEvent, screen, waitFor } from '@testing-library/react';
import type { z } from 'zod';

import { enginesQueryOptions } from '@/api/engines';
import { proxiesQueryOptions, systemProxyQueryOptions } from '@/api/proxies';
import { GlobalConfigFormSchema } from '@/api/schemas';
import { GlobalConfigForm } from '@/routes/_authed/_dashboard/config/global.lazy';
import { newQueryClient, renderWithProviders } from '@/test/render';

const updateGlobalConfigMock = vi.fn();

vi.mock('@tanstack/react-router', async () => ({
  Link: (await import('@/test/router')).MockLink,
  createLazyFileRoute: () => (opts: unknown) => opts,
}));

vi.mock('@/components/shared/unsaved-changes-guard', () => ({
  UnsavedChangesGuard: ({ when }: { when: boolean }) => (
    <div data-testid="unsaved-guard" data-when={String(when)} />
  ),
}));

vi.mock('@/components/config/global/pipeline-config-card', () => ({
  PipelineConfigCard: ({ initialStage }: { initialStage?: string }) => (
    <div data-testid="pipeline-config-card" data-stage={initialStage ?? ''} />
  ),
}));

vi.mock('@/server/functions', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/server/functions')>();
  return {
    ...actual,
    listEngines: vi.fn(async () => []),
    listProxies: vi.fn(async () => []),
    getSystemProxy: vi.fn(async () => ({ detected: false })),
    updateGlobalConfig: (...args: unknown[]) => updateGlobalConfigMock(...args),
  };
});

function makeGlobalConfig(): z.infer<typeof GlobalConfigFormSchema> {
  return GlobalConfigFormSchema.parse({
    output_folder: '/app/output/{streamer}',
    output_filename_template: '%Y%m%d-{title}',
    output_file_format: 'flv',
    min_segment_size_bytes: 1_048_576,
    max_download_duration_secs: 0,
    max_part_size_bytes: 8_589_934_592,
    record_danmu: true,
    max_concurrent_downloads: 6,
    max_concurrent_uploads: 3,
    streamer_check_delay_ms: 60_000,
    danmu_statistics: null,
    proxy_route: { kind: 'direct' },
    offline_check_delay_ms: 10_000,
    offline_check_count: 3,
    default_download_engine: 'default-mesio',
    default_extractor: null,
    max_concurrent_cpu_jobs: 0,
    max_concurrent_io_jobs: 0,
    job_history_retention_days: 30,
    notification_event_log_retention_days: 30,
    output_retention_days: 0,
    output_retention_delete_files: false,
    log_filter_directive: 'info',
    auto_thumbnail: false,
    pipeline_cpu_job_timeout_secs: 3600,
    pipeline_io_job_timeout_secs: 1800,
    pipeline_execute_timeout_secs: 3600,
    queue_freshness_threshold_ms: 60_000,
    gpu_health_probe_interval_secs: 30,
    stream_proxy_allow_private_targets: false,
    public_url: '',
    pipeline: null,
    session_complete_pipeline: null,
    paired_segment_pipeline: null,
  });
}

function makeClient() {
  const client = newQueryClient();
  client.setQueryData(enginesQueryOptions.queryKey, []);
  client.setQueryData(proxiesQueryOptions.queryKey, []);
  client.setQueryData(systemProxyQueryOptions.queryKey, {
    detected: false,
    url: null,
    authenticated: false,
    no_proxy: null,
  });
  return client;
}

function selectTab(name: string) {
  const tab = screen.getByRole('tab', { name });
  fireEvent.mouseDown(tab, { button: 0, ctrlKey: false });
  return tab;
}

function isGuardActive() {
  return screen.getByTestId('unsaved-guard').getAttribute('data-when');
}

describe('GlobalConfigForm tabbed interface', () => {
  beforeEach(() => {
    updateGlobalConfigMock.mockReset();
  });

  it('preserves edits across tab switches and discards back to saved defaults', async () => {
    const config = makeGlobalConfig();
    renderWithProviders(<GlobalConfigForm config={config} />, {
      client: makeClient(),
    });

    expect(isGuardActive()).toBe('false');
    expect(
      screen.getByText('/app/output/demo_streamer/20260418-Evening Stream.flv'),
    ).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: 'mp4' }));
    expect(isGuardActive()).toBe('true');
    expect(
      screen.getByText('/app/output/demo_streamer/20260418-Evening Stream.mp4'),
    ).toBeInTheDocument();

    selectTab('Execution');
    const maxDownloads = screen.getByLabelText(
      'Max Downloads',
    ) as HTMLInputElement;
    fireEvent.change(maxDownloads, { target: { value: '12' } });

    selectTab('Recording');
    expect(screen.getByRole('button', { name: 'mp4' })).toHaveAttribute(
      'aria-pressed',
      'true',
    );

    selectTab('Execution');
    expect(
      (screen.getByLabelText('Max Downloads') as HTMLInputElement).value,
    ).toBe('12');

    fireEvent.click(screen.getByRole('button', { name: 'Discard' }));

    await waitFor(() => expect(isGuardActive()).toBe('false'));
    expect(
      (screen.getByLabelText('Max Downloads') as HTMLInputElement).value,
    ).toBe('6');

    selectTab('Recording');
    expect(screen.getByRole('button', { name: 'flv' })).toHaveAttribute(
      'aria-pressed',
      'true',
    );
  });

  it('marks an invalid tab and switches to it when validation fails on submit', async () => {
    const config = makeGlobalConfig();
    renderWithProviders(<GlobalConfigForm config={config} />, {
      client: makeClient(),
    });

    const networkTab = selectTab('Network');
    const streamerCheck = screen.getByLabelText(
      'Streamer Check',
    ) as HTMLInputElement;
    fireEvent.change(streamerCheck, { target: { value: '0' } });

    selectTab('Recording');
    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));

    await waitFor(() => {
      expect(networkTab).toHaveAttribute('aria-invalid', 'true');
      expect(networkTab).toHaveAttribute('data-state', 'active');
    });
    expect(updateGlobalConfigMock).not.toHaveBeenCalled();
  });

  it('opens directly on Post-processing when initialStage is provided', async () => {
    const config = makeGlobalConfig();
    renderWithProviders(
      <GlobalConfigForm config={config} initialStage="session" />,
      { client: makeClient() },
    );

    const pipelineTab = screen.getByRole('tab', { name: 'Post-processing' });
    expect(pipelineTab).toHaveAttribute('data-state', 'active');

    const card = await screen.findByTestId('pipeline-config-card');
    expect(card).toHaveAttribute('data-stage', 'session');
  });
});
