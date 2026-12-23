import { fireEvent, screen, waitFor } from '@testing-library/react';

import { createFilter } from '@/server/functions';
import { FilterDialog } from '../FilterDialog';
import { renderWithProviders } from '@/test/render';

vi.mock('@/server/functions', () => ({
  createFilter: vi.fn(),
  updateFilter: vi.fn(),
}));

it('creates a category filter from a name that contains a comma', async () => {
  renderWithProviders(
    <FilterDialog streamerId="streamer-1" open onOpenChange={vi.fn()} />,
  );
  fireEvent.click(await screen.findByRole('radio', { name: /Category/ }));
  const input = screen.getByLabelText('Categories');

  fireEvent.change(input, { target: { value: 'Papers' } });
  // False would mean the input consumed the comma to add "Papers".
  expect(fireEvent.keyDown(input, { key: ',' })).toBe(true);
  fireEvent.change(input, { target: { value: 'Papers, Please' } });
  fireEvent.keyDown(input, { key: 'Enter' });
  fireEvent.click(screen.getByRole('button', { name: 'Create filter' }));

  await waitFor(() => expect(createFilter).toHaveBeenCalledTimes(1));
  expect(vi.mocked(createFilter).mock.calls[0][0]).toEqual({
    data: {
      streamerId: 'streamer-1',
      data: {
        filter_type: 'CATEGORY',
        config: { categories: ['Papers, Please'] },
      },
    },
  });
});
