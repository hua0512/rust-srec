import { fireEvent, screen, waitFor } from '@testing-library/react';

import { extractMetadata, parseUrlMetadata } from '@/server/functions';
import { renderWithProviders } from '@/test/render';
import { StreamerEditor } from '../streamer-editor';

vi.mock('@/hooks/use-go-back', () => ({ useGoBack: () => vi.fn() }));
vi.mock('@/components/shared/unsaved-changes-guard', () => ({
  UnsavedChangesGuard: () => null,
}));
vi.mock('@/components/shared/bigo-notifications', () => ({
  BigoPollingNotice: () => null,
}));
vi.mock('@/server/functions', () => ({
  extractMetadata: vi.fn(),
  parseUrlMetadata: vi.fn(),
  listTemplates: async () => [],
  listEngines: async () => [],
}));

const URL_ON_TWITCH = 'https://www.twitch.tv/aurora';

function renderForm() {
  const onSubmit = vi.fn();
  renderWithProviders(
    <StreamerEditor mode="create" onSubmit={onSubmit} isSubmitting={false} />,
  );
  return onSubmit;
}

const field = (name: 'URL' | 'Name') => screen.getByLabelText(name);
const type = (name: 'URL' | 'Name', value: string) =>
  fireEvent.change(field(name), { target: { value } });
const add = () =>
  fireEvent.click(screen.getByRole('button', { name: 'Add streamer' }));

beforeEach(() => {
  vi.mocked(extractMetadata).mockResolvedValue({
    platform: 'Twitch',
    valid_platform_configs: [],
    danmu_supported: true,
  });
});

it('adds a streamer from a link alone, once their name is found', async () => {
  let find!: (metadata: Awaited<ReturnType<typeof parseUrlMetadata>>) => void;
  vi.mocked(parseUrlMetadata).mockReturnValue(
    new Promise((resolve) => {
      find = resolve;
    }),
  );
  const onSubmit = renderForm();
  type('URL', URL_ON_TWITCH);
  add();
  await waitFor(() => expect(parseUrlMetadata).toHaveBeenCalled());
  expect(onSubmit).not.toHaveBeenCalled();

  find({ success: true, is_live: false, artist: 'Aurora' });

  await waitFor(() => expect(onSubmit).toHaveBeenCalledOnce());
  expect(onSubmit.mock.calls[0][0]).toMatchObject({
    url: URL_ON_TWITCH,
    name: 'Aurora',
  });
});

it('keeps a name the user typed', async () => {
  vi.mocked(parseUrlMetadata).mockResolvedValue({
    success: true,
    is_live: false,
    artist: 'Aurora',
  });
  const onSubmit = renderForm();
  type('Name', 'My favorite');
  type('URL', URL_ON_TWITCH);
  add();

  await waitFor(() => expect(onSubmit).toHaveBeenCalledOnce());
  expect(onSubmit.mock.calls[0][0]).toMatchObject({ name: 'My favorite' });
});

it('asks for a name when the platform gives none', async () => {
  vi.mocked(parseUrlMetadata).mockResolvedValue({
    success: true,
    is_live: false,
  });
  const onSubmit = renderForm();
  type('URL', URL_ON_TWITCH);
  add();

  expect(await screen.findByText('Name is required')).toBeInTheDocument();
  expect(field('Name')).toHaveFocus();
  expect(onSubmit).not.toHaveBeenCalled();
});
