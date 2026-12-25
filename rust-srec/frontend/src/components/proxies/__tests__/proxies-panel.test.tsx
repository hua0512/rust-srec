import {
  act,
  fireEvent,
  screen,
  waitFor,
  within,
} from '@testing-library/react';
import {
  createProxy,
  deleteProxy,
  getProxy,
  getSystemProxy,
  listProxies,
  testProxy,
  updateProxy,
} from '@/server/functions/proxies';
import { ProxiesPanel } from '../proxies-panel';
import { backendError, savedProxy, socksProxy } from './proxy-test-utils';
import { renderWithProviders } from '@/test/render';

vi.mock('@tanstack/react-router', async () => ({
  Link: (await import('@/test/router')).MockLink,
}));
vi.mock('@/server/functions/proxies');
vi.mock('@/server/functions', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/server/functions')>()),
  listPlatformConfigs: vi.fn(async () => []),
}));

const office = savedProxy();

const noReferences = {
  global: false,
  platforms: [],
  templates: [],
  streamers: [],
  accounts: [],
  notification_channels: [],
  job_presets: [],
  pipelines: [],
};

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(listProxies).mockResolvedValue([office, socksProxy]);
  vi.mocked(getSystemProxy).mockResolvedValue({
    detected: true,
    url: 'http://127.0.0.1:3128',
    authenticated: false,
    no_proxy: null,
  });
  vi.mocked(getProxy).mockResolvedValue({
    proxy: office,
    references: noReferences,
  });
  vi.mocked(updateProxy).mockResolvedValue(office);
});

async function show() {
  renderWithProviders(<ProxiesPanel />);
  await screen.findByText('Office');
}

async function openMenuItem(proxy: string, item: string) {
  fireEvent.pointerDown(
    screen.getByRole('button', { name: `More actions for ${proxy}` }),
    { button: 0, ctrlKey: false },
  );
  fireEvent.click(await screen.findByRole('menuitem', { name: item }));
  // Dialogs open once the menu has closed and handed back focus, which Radix
  // does on a zero-delay timer after the menu unmounts.
  await waitFor(() =>
    expect(screen.queryByRole('menu')).not.toBeInTheDocument(),
  );
  await act(() => new Promise((resolve) => setTimeout(resolve, 0)));
}

it('an edit keeps the saved password unless a new one is typed', async () => {
  await show();
  await openMenuItem('Office', 'Edit');
  expect(
    screen.getByText('Leave empty to keep the current password.'),
  ).toBeInTheDocument();
  expect(screen.getByLabelText('Password')).toHaveValue('');
  fireEvent.change(screen.getByLabelText('Name'), {
    target: { value: 'Office 2' },
  });
  fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));
  await waitFor(() =>
    expect(updateProxy).toHaveBeenCalledWith({
      data: { id: office.id, expected_version: 3, name: 'Office 2' },
    }),
  );
});

it('an edit can remove the login', async () => {
  await show();
  await openMenuItem('Office', 'Edit');
  fireEvent.click(screen.getByRole('button', { name: 'Remove login' }));
  expect(
    screen.getByText('The saved login will be removed.'),
  ).toBeInTheDocument();
  expect(
    screen.queryByText('Leave empty to keep the current password.'),
  ).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));
  await waitFor(() =>
    expect(updateProxy).toHaveBeenCalledWith({
      data: { id: office.id, expected_version: 3, username: null },
    }),
  );
});

it('a login added to a proxy without one sends its password', async () => {
  await show();
  await openMenuItem('Tunnel', 'Edit');
  fireEvent.change(screen.getByLabelText('Username'), {
    target: { value: 'bob' },
  });
  fireEvent.change(screen.getByLabelText('Password'), {
    target: { value: 's3cret' },
  });
  fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));
  await waitFor(() =>
    expect(updateProxy).toHaveBeenCalledWith({
      data: {
        id: socksProxy.id,
        expected_version: 3,
        username: 'bob',
        password: 's3cret',
      },
    }),
  );
});

it('a new proxy is saved with a normalised address and its login', async () => {
  vi.mocked(createProxy).mockResolvedValue(savedProxy({ id: 'new' }));
  await show();
  fireEvent.click(screen.getByRole('button', { name: 'Add proxy' }));
  fireEvent.change(await screen.findByLabelText('Name'), {
    target: { value: 'Lab' },
  });
  fireEvent.change(screen.getByLabelText('Address'), {
    target: { value: 'user:pw@10.0.0.9:3128' },
  });
  expect(
    screen.getByText(
      'Put the login in the username and password fields instead.',
    ),
  ).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Add proxy' })).toBeDisabled();
  fireEvent.change(screen.getByLabelText('Address'), {
    target: { value: '10.0.0.9:3128' },
  });
  fireEvent.change(screen.getByLabelText('Username'), {
    target: { value: 'user' },
  });
  fireEvent.change(screen.getByLabelText('Password'), {
    target: { value: 'pw' },
  });
  fireEvent.click(screen.getByRole('button', { name: 'Add proxy' }));
  await waitFor(() =>
    expect(createProxy).toHaveBeenCalledWith({
      data: {
        name: 'Lab',
        url: 'http://10.0.0.9:3128',
        username: 'user',
        password: 'pw',
      },
    }),
  );
});

it('says which proxy already has the name', async () => {
  vi.mocked(updateProxy).mockRejectedValue(
    backendError(409, {
      code: 'PROXY_NAME_TAKEN',
      message: 'Another proxy already has this name',
      details: { name: 'Tunnel' },
    }),
  );
  await show();
  await openMenuItem('Office', 'Edit');
  fireEvent.change(screen.getByLabelText('Name'), {
    target: { value: 'Tunnel' },
  });
  fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));
  expect(
    await screen.findByText('Another proxy is already named “Tunnel”.'),
  ).toBeInTheDocument();
});

it('tests an edited proxy with the stored password', async () => {
  vi.mocked(testProxy).mockResolvedValue({
    ok: false,
    status: null,
    latency_ms: 10_000,
    error: 'timeout',
  });
  await show();
  await openMenuItem('Office', 'Edit');
  fireEvent.change(screen.getByLabelText('Address'), {
    target: { value: 'https://proxy.example:8443' },
  });
  fireEvent.click(screen.getByRole('button', { name: 'Test' }));
  expect(
    await screen.findByText(/No answer within 10 seconds/),
  ).toBeInTheDocument();
  expect(testProxy).toHaveBeenCalledWith({
    data: {
      proxy_id: office.id,
      url: 'https://proxy.example:8443',
      platform: 'bilibili',
    },
  });
});

it('lists what still uses a proxy when the backend refuses to delete it', async () => {
  vi.mocked(deleteProxy).mockRejectedValue(
    backendError(409, {
      code: 'PROXY_REFERENCED',
      message: 'The proxy is still in use',
      details: {
        references: {
          ...noReferences,
          templates: [{ id: 't1', name: 'Night shift', being_removed: true }],
          accounts: [
            {
              id: 'a1',
              label: 'Main account',
              platform_id: 'p1',
              platform_name: 'bilibili',
            },
          ],
        },
      },
    }),
  );
  await show();
  await openMenuItem('Office', 'Delete');
  fireEvent.click(await screen.findByRole('button', { name: 'Delete' }));
  await waitFor(() =>
    expect(deleteProxy).toHaveBeenCalledWith({
      data: { id: office.id, expected_version: 3 },
    }),
  );
  const dialog = await screen.findByRole('dialog', {
    name: 'This proxy is in use',
  });
  expect(within(dialog).getByText('Night shift')).toBeInTheDocument();
  expect(within(dialog).getByText('(being removed)')).toBeInTheDocument();
  expect(within(dialog).getByText('Main account')).toBeInTheDocument();
});

it('shows where a proxy in use is used instead of offering to delete it', async () => {
  vi.mocked(getProxy).mockResolvedValue({
    proxy: socksProxy,
    references: {
      ...noReferences,
      platforms: [{ id: 'p1', name: 'bilibili' }],
    },
  });
  await show();
  await openMenuItem('Tunnel', 'Delete');
  const dialog = await screen.findByRole('dialog', {
    name: 'This proxy is in use',
  });
  expect(within(dialog).getByText('Bilibili')).toBeInTheDocument();
  await act(async () => {});
  expect(deleteProxy).not.toHaveBeenCalled();
});
