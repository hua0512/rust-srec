import { fireEvent, screen, waitFor } from '@testing-library/react';
import { toast } from 'sonner';

import { EngineConfigSchema } from '@/api/schemas';
import { createEngine, updateEngine } from '@/server/functions';
import { renderWithProviders } from '@/test/render';
import { EngineEditor } from '../engine-editor';

vi.mock('sonner', () => ({ toast: { error: vi.fn() } }));
vi.mock('@tanstack/react-router', async () => ({
  Link: (await import('@/test/router')).MockLink,
}));
vi.mock('@/hooks/use-go-back', () => ({ useGoBack: () => vi.fn() }));
vi.mock('@/components/shared/unsaved-changes-guard', () => ({
  UnsavedChangesGuard: () => null,
}));
vi.mock('@/server/functions', () => ({
  createEngine: vi.fn(),
  updateEngine: vi.fn(),
}));

const ENGINE = EngineConfigSchema.parse({
  id: 'engine-1',
  name: 'Main',
  engine_type: 'FFMPEG',
  config: {},
});

it.each([
  ['create', undefined, createEngine, 'Create'],
  ['update', ENGINE, updateEngine, 'Save Changes'],
])(
  'shows why the server refused to %s an engine',
  async (_, engine, request, submit) => {
    vi.mocked(request).mockRejectedValue(new Error('Name is already in use'));
    vi.mocked(toast.error).mockClear();
    const onSuccess = vi.fn();
    renderWithProviders(<EngineEditor engine={engine} onSuccess={onSuccess} />);

    fireEvent.change(screen.getByLabelText('Engine Name'), {
      target: { value: 'Backup' },
    });
    fireEvent.click(screen.getByRole('button', { name: submit }));

    await waitFor(() =>
      expect(toast.error).toHaveBeenCalledWith('Name is already in use'),
    );
    expect(onSuccess).not.toHaveBeenCalled();
  },
);
