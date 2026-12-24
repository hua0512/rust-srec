import { fireEvent, screen, waitFor } from '@testing-library/react';

import { updateFilter } from '@/server/functions';
import { FilterDialog } from '../FilterDialog';
import { renderWithProviders } from '@/test/render';

vi.mock('@/server/functions', () => ({
  createFilter: vi.fn(),
  updateFilter: vi.fn(),
}));

// An emptied keyword filter still validates and lets every stream through, so
// losing the settings would be saved without a warning.
it.each([
  { picks: ['Keyword'] },
  { picks: ['Category', 'Time Based', 'Keyword'] },
])('keeps the entered keywords after picking $picks', async ({ picks }) => {
  vi.mocked(updateFilter).mockClear();
  const config = { include: ['ranked'], exclude: ['rerun'] };
  renderWithProviders(
    <FilterDialog
      streamerId="streamer-1"
      open
      onOpenChange={vi.fn()}
      filterToEdit={{
        id: 'filter-1',
        streamer_id: 'streamer-1',
        filter_type: 'KEYWORD',
        config,
      }}
    />,
  );

  for (const name of picks) {
    fireEvent.click(
      await screen.findByRole('radio', { name: new RegExp(`^${name}`) }),
    );
  }
  fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));

  await waitFor(() => expect(updateFilter).toHaveBeenCalledTimes(1));
  expect(vi.mocked(updateFilter).mock.calls[0][0].data.data).toEqual({
    filter_type: 'KEYWORD',
    config,
  });
});
