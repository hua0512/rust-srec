import { fireEvent, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { PipelinePreviewResponse } from '@/api/schemas';
import { renderWithProviders } from '@/test/render';
import { PipelinePreviewDialog } from '../pipeline-preview-dialog';

const listSessionsMock = vi.fn();
const previewPipelineMock = vi.fn();

vi.mock('@/server/functions/sessions', () => ({
  listSessions: (...args: unknown[]) => listSessionsMock(...args),
}));

vi.mock('@/server/functions/pipeline', () => ({
  previewPipeline: (...args: unknown[]) => previewPipelineMock(...args),
}));

function makePreview(sessionId: string): PipelinePreviewResponse {
  return {
    streamer_id: 'streamer-1',
    streamer_name: 'Alice',
    session_id: sessionId,
    session_start_time: 1_764_277_440_000,
    session_title:
      sessionId === 'sess-latest' ? 'Evening Stream' : 'Morning Stream',
    segment_count: sessionId === 'sess-latest' ? 3 : 1,
    chat_count: 1,
    paired_count: 1,
    total_size_bytes: 524_288_000,
    record_danmu: true,
    danmu_unsupported: false,
    stages: [
      {
        stage: 'segment',
        configured: true,
        invocations: 2,
        disabled_reason: null,
        steps: [
          {
            id: 'remux',
            processor: 'remux',
            preset_name: 'remux_clean',
            run_count: 1,
            skip_count: 1,
            skips: [{ reason: 'wrong_kind', detail: 'chat', count: 1 }],
            destination: null,
            removes_local: true,
            uncertain: false,
          },
        ],
        issues: [],
        errors: [],
      },
      {
        stage: 'paired',
        configured: false,
        invocations: 0,
        disabled_reason: null,
        steps: [],
        issues: [],
        errors: [],
      },
      {
        stage: 'session',
        configured: false,
        invocations: 0,
        disabled_reason: null,
        steps: [],
        issues: [],
        errors: [],
      },
    ],
    kept_local: [{ kind: 'video', format: 'mp4', count: 1 }],
    uploaded: [],
    removed_local: [{ kind: 'video', format: 'flv', count: 1 }],
    missing_tools: [],
    has_uncertain_steps: false,
  };
}

const TWO_SESSIONS = {
  items: [
    {
      id: 'sess-latest',
      streamer_id: 'streamer-1',
      streamer_name: 'Alice',
      titles: [],
      events: [],
      title: 'Evening Stream',
      start_time: '2025-11-27T21:04:00Z',
      output_count: 4,
      total_size_bytes: 524_288_000,
    },
    {
      id: 'sess-earlier',
      streamer_id: 'streamer-1',
      streamer_name: 'Alice',
      titles: [],
      events: [],
      title: 'Morning Stream',
      start_time: '2025-11-26T09:00:00Z',
      output_count: 2,
      total_size_bytes: 128_000_000,
    },
  ],
  total: 2,
  limit: 20,
  offset: 0,
};

describe('PipelinePreviewDialog', () => {
  beforeEach(() => {
    listSessionsMock.mockReset();
    previewPipelineMock.mockReset();
  });

  it('gates queries when closed or while inherited draft stages are still loading, then re-queries when switching streams', async () => {
    listSessionsMock.mockResolvedValue(TWO_SESSIONS);
    previewPipelineMock.mockImplementation(
      async ({ data }: { data: { session_id: string } }) =>
        makePreview(data.session_id),
    );

    const stages = {
      segment: [
        {
          id: 'remux',
          step: { type: 'preset' as const, name: 'remux_clean' },
          depends_on: [],
        },
      ],
      paired: [],
      session: [],
    };

    // Closed dialog performs no background queries.
    const { rerender } = renderWithProviders(
      <PipelinePreviewDialog
        open={false}
        onOpenChange={() => {}}
        streamerId="streamer-1"
        stages={stages}
        draftReady={false}
      />,
    );
    expect(listSessionsMock).not.toHaveBeenCalled();
    expect(previewPipelineMock).not.toHaveBeenCalled();

    // Open while `draftReady` is false: loads sessions, shows loading state (not blank),
    // and holds off calling `previewPipeline`.
    rerender(
      <PipelinePreviewDialog
        open
        onOpenChange={() => {}}
        streamerId="streamer-1"
        stages={stages}
        draftReady={false}
      />,
    );
    expect(
      await screen.findByText(/Running dry-run simulation/i),
    ).toBeInTheDocument();
    expect(previewPipelineMock).not.toHaveBeenCalled();

    // Flipping `draftReady` to true triggers dry-run preview against the latest session.
    rerender(
      <PipelinePreviewDialog
        open
        onOpenChange={() => {}}
        streamerId="streamer-1"
        stages={stages}
        draftReady
      />,
    );
    await waitFor(() =>
      expect(previewPipelineMock).toHaveBeenCalledWith(
        expect.objectContaining({
          data: expect.objectContaining({
            streamer_id: 'streamer-1',
            session_id: 'sess-latest',
          }),
        }),
      ),
    );
    expect(await screen.findByText('3 video parts')).toBeInTheDocument();

    // Switching to an earlier stream in the selector re-runs preview for that session.
    fireEvent.click(
      screen.getByRole('combobox', {
        name: /Select a past stream to preview/i,
      }),
    );
    fireEvent.click(
      await screen.findByRole('option', { name: /Morning Stream/i }),
    );
    await waitFor(() =>
      expect(previewPipelineMock).toHaveBeenLastCalledWith(
        expect.objectContaining({
          data: expect.objectContaining({
            streamer_id: 'streamer-1',
            session_id: 'sess-earlier',
          }),
        }),
      ),
    );
    expect(await screen.findByText('1 video part')).toBeInTheDocument();
  });

  it('omits draft when falling back to saved config and skips preview when no past sessions exist', async () => {
    listSessionsMock.mockResolvedValue({
      items: [],
      total: 0,
      limit: 20,
      offset: 0,
    });

    const { rerender } = renderWithProviders(
      <PipelinePreviewDialog
        open
        onOpenChange={() => {}}
        streamerId="streamer-empty"
        stages={{ segment: [], paired: [], session: [] }}
      />,
    );

    expect(
      await screen.findByText(/No past streams recorded yet/i),
    ).toBeInTheDocument();
    expect(previewPipelineMock).not.toHaveBeenCalled();

    // With `useSavedConfig`, reopening for a streamer with sessions omits `draft` so the
    // backend resolves saved inheritance instead of simulating empty client-side stages.
    listSessionsMock.mockResolvedValue(TWO_SESSIONS);
    previewPipelineMock.mockResolvedValue(makePreview('sess-latest'));
    rerender(
      <PipelinePreviewDialog
        open
        onOpenChange={() => {}}
        streamerId="streamer-1"
        stages={{ segment: [], paired: [], session: [] }}
        useSavedConfig
      />,
    );

    await waitFor(() =>
      expect(previewPipelineMock).toHaveBeenCalledWith({
        data: {
          streamer_id: 'streamer-1',
          session_id: 'sess-latest',
        },
      }),
    );
  });
});
