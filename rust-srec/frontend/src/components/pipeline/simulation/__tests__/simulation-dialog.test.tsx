import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { PreviewPipelineRequest } from '@/api/schemas';
import { renderWithProviders } from '@/test/render';
import { makeSimulation, simulatedFile } from '@/test/simulation';
import { SimulationDialog } from '../simulation-dialog';

const listSessionsMock = vi.fn();
const previewPipelineMock = vi.fn();

vi.mock('@/server/functions/sessions', () => ({
  listSessions: (...args: unknown[]) => listSessionsMock(...args),
}));

vi.mock('@/server/functions/pipeline', () => ({
  previewPipeline: (...args: unknown[]) => previewPipelineMock(...args),
}));

const session = (id: string, title: string, streamer_id: string | null) => ({
  id,
  streamer_id,
  streamer_name: 'Alice',
  title,
  start_time: '2026-11-27T21:04:00Z',
});

const STAGES = {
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

const FILES = [
  simulatedFile('part1.flv', 'video', { role: 'original' }),
  simulatedFile('part1.mp4', 'video', { role: 'converted' }),
];

function simulate({ data }: { data: PreviewPipelineRequest }) {
  const failed = data.fail?.step_id === 'remux';
  return Promise.resolve(
    makeSimulation(
      FILES,
      {
        segment: [
          {
            id: 'remux',
            failure: failed ? { reason: 'assumed' } : undefined,
            files: failed
              ? { received: [0] }
              : { received: [0], written: [1], removed: [0], handed_on: [1] },
          },
          {
            id: 'upload',
            processor: 'rclone',
            depends_on: ['remux'],
            stopped: failed,
            run_count: failed ? 0 : 1,
            files: failed ? {} : { received: [1], handed_on: [1] },
          },
        ],
      },
      { segment_count: data.sample?.parts ?? 1 },
    ),
  );
}

const lastRequest = () =>
  previewPipelineMock.mock.lastCall?.[0].data as PreviewPipelineRequest;

async function chooseStream(option: RegExp) {
  fireEvent.click(screen.getByRole('combobox', { name: 'Stream to simulate' }));
  fireEvent.click(await screen.findByRole('option', { name: option }));
}

describe('SimulationDialog', () => {
  beforeEach(() => {
    listSessionsMock.mockReset();
    previewPipelineMock.mockReset();
    previewPipelineMock.mockImplementation(simulate);
    listSessionsMock.mockResolvedValue({
      items: [
        session('latest', 'Evening stream', 'streamer-1'),
        session('earlier', 'Morning stream', 'streamer-1'),
      ],
    });
  });

  it('waits for inherited stages, then uses the last recording of a streamer', async () => {
    const props = {
      open: true,
      onOpenChange: () => {},
      streamerId: 'streamer-1',
      stages: STAGES,
    };
    const { rerender } = renderWithProviders(
      <SimulationDialog {...props} draftReady={false} />,
    );
    await screen.findByText('Simulating…');
    await waitFor(() => expect(listSessionsMock).toHaveBeenCalled());
    expect(previewPipelineMock).not.toHaveBeenCalled();

    rerender(<SimulationDialog {...props} draftReady />);
    expect(await screen.findByText('1 video part')).toBeInTheDocument();
    expect(lastRequest()).toMatchObject({
      streamer_id: 'streamer-1',
      session_id: 'latest',
      draft: { segment_pipeline: { steps: STAGES.segment } },
    });

    await chooseStream(/Morning stream/);
    await waitFor(() => expect(lastRequest().session_id).toBe('earlier'));

    await chooseStream(/3 parts without chat/);
    expect(await screen.findByText('3 video parts')).toBeInTheDocument();
    expect(lastRequest()).toMatchObject({
      streamer_id: 'streamer-1',
      sample: { parts: 3, chat: false },
    });
    expect(lastRequest().session_id).toBeUndefined();
  });

  it('starts with a sample for settings of many streamers and offers what they recorded', async () => {
    listSessionsMock.mockResolvedValue({
      items: [
        session('deleted', 'Deleted streamer', null),
        session('latest', 'Evening stream', 'streamer-1'),
      ],
    });
    renderWithProviders(
      <SimulationDialog open onOpenChange={() => {}} stages={STAGES} />,
    );
    await screen.findByText('3 video parts');
    expect(lastRequest()).toMatchObject({ sample: { parts: 3, chat: true } });
    expect(lastRequest().streamer_id).toBeUndefined();

    // The settings of a deleted streamer are gone, so nothing can be simulated with them.
    fireEvent.click(
      screen.getByRole('combobox', { name: 'Stream to simulate' }),
    );
    fireEvent.click(await screen.findByRole('option', { name: /Alice/ }));
    await waitFor(() =>
      expect(lastRequest()).toMatchObject({
        streamer_id: 'streamer-1',
        session_id: 'latest',
        draft: { segment_pipeline: { steps: STAGES.segment } },
      }),
    );
  });

  it('leaves the stages to the backend when they could not be loaded', async () => {
    renderWithProviders(
      <SimulationDialog
        open
        onOpenChange={() => {}}
        streamerId="streamer-1"
        stages={{ segment: [], paired: [], session: [] }}
        useSavedConfig
      />,
    );
    await screen.findByText('1 video part');
    expect(lastRequest().draft).toBeUndefined();
  });

  it('opens a step to its files and simulates its failure', async () => {
    renderWithProviders(
      <SimulationDialog
        open
        onOpenChange={() => {}}
        streamerId="streamer-1"
        stages={STAGES}
      />,
    );
    const stage = await screen.findByRole('region', {
      name: 'While recording · every part',
    });
    fireEvent.click(within(stage).getByRole('button', { name: /^Convert/ }));
    expect(within(stage).getAllByText('part1.flv')).toHaveLength(2);
    expect(within(stage).getAllByText('part1.mp4')).toHaveLength(2);

    fireEvent.click(
      within(stage).getByRole('button', { name: 'What if this step fails?' }),
    );
    expect(
      await screen.findByText('1 step after it is stopped.'),
    ).toBeInTheDocument();
    expect(lastRequest().fail).toEqual({ stage: 'segment', step_id: 'remux' });
    expect(within(stage).getByText('Fails')).toBeInTheDocument();
    expect(within(stage).getByText('Stopped')).toBeInTheDocument();

    fireEvent.click(
      screen.getByRole('button', { name: 'Back to the normal run' }),
    );
    await waitFor(() =>
      expect(within(stage).queryByText('Fails')).not.toBeInTheDocument(),
    );
  });

  it('says why a step would fail by itself instead of offering its failure', async () => {
    previewPipelineMock.mockResolvedValue(
      makeSimulation(FILES, {
        segment: [
          {
            id: 'burn',
            processor: 'ass_burnin',
            failure: { reason: 'no_matching_subtitle', file: 'part1.flv' },
            files: { received: [0] },
          },
        ],
      }),
    );
    renderWithProviders(
      <SimulationDialog
        open
        onOpenChange={() => {}}
        streamerId="streamer-1"
        stages={STAGES}
      />,
    );
    expect(await screen.findByText('1 step would fail')).toBeInTheDocument();
    expect(
      screen.getByText('It finds no subtitles for part1.flv.'),
    ).toBeInTheDocument();

    const stage = screen.getByRole('region', {
      name: 'While recording · every part',
    });
    fireEvent.click(within(stage).getByRole('button', { name: /Fails/ }));
    expect(within(stage).getByText('part1.flv')).toBeInTheDocument();
    expect(
      within(stage).queryByRole('button', { name: 'What if this step fails?' }),
    ).not.toBeInTheDocument();
  });
});
