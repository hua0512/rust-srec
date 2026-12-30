import { fireEvent, screen, waitFor } from '@testing-library/react';
import {
  PlatformConfigSchema,
  StreamerSchema,
  TemplateSchema,
} from '@/api/schemas';
import { PlatformEditor } from '@/components/config/platforms/platform-editor';
import { TemplateEditor } from '@/components/config/templates/template-editor';
import { StreamerEditor } from '@/components/streamers/streamer-editor';
import { chooseOption, renderWithProviders } from '@/test/render';
import { mockCredentialApi, profile } from './credential-test-utils';

vi.mock('@tanstack/react-router', async () => ({
  Link: (await import('@/test/router')).MockLink,
}));
vi.mock('@/hooks/use-go-back', () => ({ useGoBack: () => vi.fn() }));
vi.mock('@/components/shared/unsaved-changes-guard', () => ({
  UnsavedChangesGuard: () => null,
}));
vi.mock('@/server/functions/credential-profiles');
vi.mock('@/server/functions', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/server/functions')>()),
  listEngines: async () => [],
  listPlatformConfigs: async () => [platform],
  getPlatformConfig: async () => platform,
  listTemplates: async () => [template],
  extractMetadata: async () => ({ platform: 'Douyin', danmu_supported: true }),
}));

beforeEach(mockCredentialApi);

const all = { extraction: true, media: true, danmu: true };
const chat = { extraction: false, media: false, danmu: true };
const fixed = { mode: 'fixed', credential_id: profile.id };
const platform = PlatformConfigSchema.parse({
  id: 'platform-douyin',
  name: 'douyin',
  credential_selection: JSON.stringify({ ...fixed, usage: all }),
});
const template = TemplateSchema.parse({
  id: 'tpl-1',
  name: 'Chat',
  platform_overrides: JSON.stringify({
    huya: {
      credential_selection: {
        mode: 'fixed',
        credential_id: 'other',
        usage: all,
      },
    },
    douyin: { credential_selection: { mode: 'inherit', usage: chat } },
  }),
});

async function tab(name: string) {
  fireEvent.mouseDown(await screen.findByRole('tab', { name }), { button: 0 });
}

async function click(name: string) {
  fireEvent.click(await screen.findByRole('button', { name }));
}

it('keeps usage across account mode changes and clears it independently of pool settings', async () => {
  const onSubmit = vi.fn();
  renderWithProviders(
    <PlatformEditor
      platform={platform}
      isUpdating={false}
      onSubmit={onSubmit}
    />,
  );
  await tab('Network');
  await click('Change');
  expect(screen.getByRole('button', { name: 'All' })).toHaveAttribute(
    'aria-pressed',
    'true',
  );
  await click('Live chat only');
  expect(screen.getByText('Unsaved')).toBeInTheDocument();
  await chooseOption(
    screen.getByLabelText('Account selection'),
    'Round-robin pool',
  );
  await click('Save Changes');
  await waitFor(() => expect(onSubmit).toHaveBeenCalledOnce());
  const pool = onSubmit.mock.calls[0][0].credential_selection;
  expect(pool).toMatchObject({
    mode: 'pool',
    credential_ids: [profile.id],
    strategy: 'round_robin',
    usage: chat,
  });

  await click('Clear usage override');
  expect(screen.getByText('Platform behavior')).toBeInTheDocument();
  await click('Save Changes');
  await waitFor(() => expect(onSubmit).toHaveBeenCalledTimes(2));
  expect(onSubmit.mock.calls[1][0].credential_selection).toEqual({
    ...pool,
    usage: undefined,
  });

  await click('All');
  await chooseOption(
    screen.getByLabelText('Account selection'),
    'No authentication',
  );
  expect(
    screen.queryByRole('group', { name: 'Credential usage' }),
  ).not.toBeInTheDocument();
  await click('Save Changes');
  await waitFor(() => expect(onSubmit).toHaveBeenCalledTimes(3));
  expect(onSubmit.mock.calls[2][0].credential_selection).toStrictEqual({
    mode: 'none',
  });
});

it('edits a template usage group while inheriting the account and keeps other platforms intact', async () => {
  const onSubmit = vi.fn();
  renderWithProviders(
    <TemplateEditor
      template={template}
      initialPlatform="douyin"
      mode="edit"
      isSubmitting={false}
      onSubmit={onSubmit}
    />,
  );
  await tab('Accounts');
  await click('Change');
  expect(screen.getByText('Override · live chat only')).toBeInTheDocument();
  await click('Clear usage override');
  expect(
    screen.getByText('Inherited · Currently all operations'),
  ).toBeInTheDocument();
  await click('Custom');
  fireEvent.click(
    screen.getByRole('switch', { name: 'Recording and playback requests' }),
  );
  await click('Save Changes');
  await waitFor(() => expect(onSubmit).toHaveBeenCalledOnce());
  const overrides = onSubmit.mock.calls[0][0].platform_overrides;
  expect(overrides.douyin.credential_selection).toEqual({
    mode: 'inherit',
    usage: { ...all, media: false },
  });
  expect(overrides.huya.credential_selection).toEqual(
    template.platform_overrides.huya.credential_selection,
  );
});

it('previews the selected template and saves a streamer usage override without pinning an account', async () => {
  const onSubmit = vi.fn();
  const streamer = StreamerSchema.parse({
    id: 'streamer-a',
    name: 'Example',
    url: 'https://live.douyin.com/123',
    platform_config_id: platform.id,
    state: 'NOT_LIVE',
    priority: 'NORMAL',
    enabled: true,
    consecutive_error_count: 0,
    created_at: '',
    updated_at: '',
  });
  renderWithProviders(
    <StreamerEditor
      streamer={streamer}
      mode="edit"
      isSubmitting={false}
      onSubmit={onSubmit}
    />,
  );
  await chooseOption(screen.getByLabelText('Template'), 'Chat');
  await tab('Advanced');
  await tab('Network');
  await click('Change');
  expect(
    screen.getByText('Inherited · Currently live chat only'),
  ).toBeInTheDocument();
  await click('All');
  await chooseOption(
    screen.getByLabelText('Account selection'),
    'Fixed account',
  );
  await chooseOption(screen.getByLabelText('Account selection'), 'Inherit');
  await click('Save changes');
  await waitFor(() => expect(onSubmit).toHaveBeenCalledOnce());
  expect(onSubmit.mock.calls[0][0]).toMatchObject({
    template_id: template.id,
    streamer_specific_config: {
      credential_selection: { mode: 'inherit', usage: all },
    },
  });
});
