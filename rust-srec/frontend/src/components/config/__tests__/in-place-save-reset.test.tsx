import type { ReactElement } from 'react';
import { fireEvent, screen, waitFor } from '@testing-library/react';
import type { z } from 'zod';

import { queryKeys } from '@/api/query-keys';
import {
  EngineConfigSchema,
  PlatformConfigSchema,
  TemplateSchema,
} from '@/api/schemas';
import { EngineEditor } from '@/components/config/engines/engine-editor';
import { PlatformEditor } from '@/components/config/platforms/platform-editor';
import { TemplateEditor } from '@/components/config/templates/template-editor';
import { newQueryClient, renderWithProviders } from '@/test/render';

const updateEngineMock = vi.fn();

vi.mock('@tanstack/react-router', async () => ({
  Link: (await import('@/test/router')).MockLink,
}));

vi.mock('@/hooks/use-go-back', () => ({
  useGoBack: () => vi.fn(),
}));

vi.mock('@/components/shared/unsaved-changes-guard', () => ({
  UnsavedChangesGuard: ({ when }: { when: boolean }) => (
    <div data-testid="unsaved-guard" data-when={String(when)} />
  ),
}));

vi.mock('@/server/functions', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/server/functions')>();
  return {
    ...actual,
    listEngines: vi.fn(async () => []),
    listPlatformConfigs: vi.fn(async () => [
      PlatformConfigSchema.parse({ id: 'platform-bigo', name: 'bigo' }),
    ]),
    listPlatformAccounts: vi.fn(async () => []),
    getBigoNotificationStatus: vi.fn(async () => ({
      platform_id: 'platform-bigo',
      state: 'disabled',
      reason: 'notifications_off',
      message: null,
      subscribed: 0,
      total: 0,
      streamers: [],
      missed_pushes: 0,
      last_missed_at: null,
      down_since: null,
    })),
    updateEngine: (...args: unknown[]) => updateEngineMock(...args),
  };
});

function isGuardActive() {
  return screen.getByTestId('unsaved-guard').getAttribute('data-when');
}

describe('config editors reset dirty state after saving in place', () => {
  beforeEach(() => {
    updateEngineMock.mockReset();
  });

  it('clears the unsaved-changes guard on PlatformEditor even when the saved config matches the loaded one', async () => {
    const platform = PlatformConfigSchema.parse({
      id: 'platform-twitch',
      name: 'twitch',
      streamer_check_delay_ms: 5000,
    });
    const client = newQueryClient();
    client.setQueryData(queryKeys.engines.list(), []);

    renderWithProviders(
      <PlatformEditor
        platform={platform}
        onSubmit={(_values, onSaved) => {
          // Simulate a save whose response is unchanged (so the `platform` prop
          // reference never changes under React Query structural sharing).
          onSaved?.(platform);
        }}
        isUpdating={false}
      />,
      { client },
    );

    expect(isGuardActive()).toBe('false');

    fireEvent.mouseDown(screen.getByRole('tab', { name: 'Network' }), {
      button: 0,
      ctrlKey: false,
    });

    const streamerCheck = screen.getByLabelText(
      'Streamer Check',
    ) as HTMLInputElement;
    fireEvent.change(streamerCheck, {
      target: { value: '10' },
    });
    expect(isGuardActive()).toBe('true');

    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));
    await waitFor(() => {
      expect(isGuardActive()).toBe('false');
      expect(streamerCheck.value).toBe('5');
    });
  });

  it.each([
    [
      'bigo',
      '{"native_stream":true}',
      /Record the original stream/,
      /Batch Detection/,
    ],
    ['douyin', null, /Force Origin Quality/, null],
  ] as const)(
    'clears the unsaved-changes guard on PlatformEditor (%s) after saving and undoing on the Specific tab',
    async (name, rawSpecific, primarySwitch, conditionalSwitch) => {
      const platform = PlatformConfigSchema.parse({
        id: `platform-${name}`,
        name,
        platform_specific_config: rawSpecific,
      });
      const client = newQueryClient();
      client.setQueryData(queryKeys.engines.list(), []);

      let savedCount = 0;
      renderWithProviders(
        <PlatformEditor
          platform={platform}
          onSubmit={(values, onSaved) => {
            savedCount += 1;
            // Round-trip through JSON to mirror the backend response, which omits `undefined` keys.
            const saved = PlatformConfigSchema.parse({
              ...platform,
              ...values,
              platform_specific_config:
                values.platform_specific_config != null
                  ? JSON.stringify(values.platform_specific_config)
                  : null,
            });
            onSaved?.(saved);
          }}
          isUpdating={false}
        />,
        { client },
      );

      expect(isGuardActive()).toBe('false');

      const toggle = screen.getByRole('switch', { name: primarySwitch });
      fireEvent.click(toggle);
      if (conditionalSwitch) {
        // Turning Batch Detection on also mounts the conditional Notification Account field.
        fireEvent.click(
          screen.getByRole('switch', { name: conditionalSwitch }),
        );
      }
      expect(isGuardActive()).toBe('true');

      fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));
      await waitFor(() => {
        expect(savedCount).toBe(1);
        expect(isGuardActive()).toBe('false');
      });

      // Toggling a saved option and toggling it back returns the form to clean.
      fireEvent.click(toggle);
      expect(isGuardActive()).toBe('true');
      fireEvent.click(toggle);
      expect(isGuardActive()).toBe('false');
    },
  );

  it('saves, clears, and validates Bigo safety check interval without leaving stale dirty state', async () => {
    const platform = PlatformConfigSchema.parse({
      id: 'platform-bigo',
      name: 'bigo',
      platform_specific_config: JSON.stringify({
        batch_detection: true,
        notification_account: 'account-1',
      }),
    });
    const client = newQueryClient();
    client.setQueryData(queryKeys.engines.list(), []);

    const submitted: Array<Record<string, unknown> | null | undefined> = [];
    renderWithProviders(
      <PlatformEditor
        platform={platform}
        onSubmit={(values, onSaved) => {
          submitted.push(
            values.platform_specific_config as
              | Record<string, unknown>
              | null
              | undefined,
          );
          onSaved?.(
            PlatformConfigSchema.parse({
              ...platform,
              ...values,
              platform_specific_config:
                values.platform_specific_config != null
                  ? JSON.stringify(values.platform_specific_config)
                  : null,
            }),
          );
        }}
        isUpdating={false}
      />,
      { client },
    );

    expect(isGuardActive()).toBe('false');
    const safetyInput = screen.getByLabelText(
      'Safety Check Interval',
    ) as HTMLInputElement;

    // Values beyond 24 h (86,400 s) fail Zod validation and block submission.
    fireEvent.change(safetyInput, { target: { value: '90000' } });
    expect(isGuardActive()).toBe('true');
    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));
    await waitFor(() => {
      expect(safetyInput).toHaveAttribute('aria-invalid', 'true');
    });
    expect(submitted).toHaveLength(0);

    // Saving a valid value persists seconds and clears the dirty guard.
    fireEvent.change(safetyInput, { target: { value: '300' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));
    await waitFor(() => {
      expect(submitted).toHaveLength(1);
      expect(isGuardActive()).toBe('false');
    });
    expect(submitted[0]?.notification_safety_check_secs).toBe(300);

    // Clearing back to default stays blank across saves and clears the dirty guard.
    fireEvent.change(safetyInput, { target: { value: '' } });
    expect(isGuardActive()).toBe('true');
    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));
    await waitFor(() => {
      expect(submitted).toHaveLength(2);
      expect(isGuardActive()).toBe('false');
    });
    expect(submitted[1]?.notification_safety_check_secs).toBeNull();
    expect(safetyInput.value).toBe('');
  });

  it('keeps an untouched platform_specific_config null when saving another tab', async () => {
    const platform = PlatformConfigSchema.parse({
      id: 'platform-bigo',
      name: 'bigo',
      platform_specific_config: null,
    });
    const client = newQueryClient();
    client.setQueryData(queryKeys.engines.list(), []);

    let submittedSpecific: unknown = 'not-submitted';
    renderWithProviders(
      <PlatformEditor
        platform={platform}
        onSubmit={(values, onSaved) => {
          submittedSpecific = values.platform_specific_config;
          onSaved?.(
            PlatformConfigSchema.parse({
              ...platform,
              ...values,
            }),
          );
        }}
        isUpdating={false}
      />,
      { client },
    );

    fireEvent.mouseDown(screen.getByRole('tab', { name: 'Network' }), {
      button: 0,
      ctrlKey: false,
    });
    fireEvent.change(screen.getByLabelText('Streamer Check'), {
      target: { value: '10' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));

    await waitFor(() => {
      expect(submittedSpecific).toBeNull();
      expect(isGuardActive()).toBe('false');
    });
  });

  it('clears the unsaved-changes guard on TemplateEditor with an expanded platform override', async () => {
    const template = TemplateSchema.parse({
      id: 'tpl-1',
      name: 'Default',
      platform_overrides: JSON.stringify({
        bigo: { platform_specific_config: { native_stream: false } },
        huya: {},
      }),
    });
    const client = newQueryClient();
    client.setQueryData(queryKeys.engines.list(), []);

    let submittedOverrides: Record<string, Record<string, unknown>> | undefined;
    renderWithProviders(
      <TemplateEditor
        template={template}
        mode="edit"
        onSubmit={(values, onSaved) => {
          submittedOverrides = values.platform_overrides as
            | Record<string, Record<string, unknown>>
            | undefined;
          const saved = TemplateSchema.parse({
            ...template,
            ...values,
            platform_overrides:
              values.platform_overrides != null
                ? JSON.stringify(values.platform_overrides)
                : null,
          });
          onSaved?.(saved);
        }}
        isSubmitting={false}
      />,
      { client },
    );

    fireEvent.mouseDown(screen.getByRole('tab', { name: 'Platforms' }), {
      button: 0,
      ctrlKey: false,
    });
    const triggers = await screen.findAllByRole('button', {
      name: /Platform Override Settings/,
    });
    fireEvent.click(triggers[0]);
    expect(isGuardActive()).toBe('false');

    fireEvent.click(screen.getAllByRole('radio', { name: 'On' })[0]);
    expect(isGuardActive()).toBe('true');

    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));
    await waitFor(() => {
      expect(submittedOverrides).toBeDefined();
      expect(isGuardActive()).toBe('false');
    });
    expect(submittedOverrides?.huya?.platform_specific_config).toBeUndefined();
  });

  it('clears the unsaved-changes guard on TemplateEditor even when the saved template matches the loaded one', async () => {
    const template = TemplateSchema.parse({
      id: 'tpl-1',
      name: 'Default',
      created_at: '2026-01-01T00:00:00Z',
      updated_at: '2026-01-01T00:00:00Z',
    });
    const client = newQueryClient();
    client.setQueryData(queryKeys.engines.list(), []);

    renderWithProviders(
      <TemplateEditor
        template={template}
        mode="edit"
        onSubmit={(_values, onSaved) => {
          onSaved?.(template);
        }}
        isSubmitting={false}
      />,
      { client },
    );

    expect(isGuardActive()).toBe('false');

    const nameInput = screen.getByLabelText(
      'Template Name',
    ) as HTMLInputElement;
    fireEvent.change(nameInput, {
      target: { value: 'Renamed' },
    });
    expect(isGuardActive()).toBe('true');

    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));
    await waitFor(() => expect(isGuardActive()).toBe('false'));
    expect(nameInput.value).toBe('Default');
  });

  it('resets EngineEditor from the saved response and refreshes the cached engine detail', async () => {
    const engine: z.infer<typeof EngineConfigSchema> = EngineConfigSchema.parse(
      {
        id: 'eng-1',
        name: 'Primary FFmpeg',
        engine_type: 'FFMPEG',
        config: { binary_path: 'ffmpeg' },
      },
    );
    const saved: z.infer<typeof EngineConfigSchema> = {
      ...engine,
      name: 'Updated FFmpeg',
    };
    updateEngineMock.mockResolvedValueOnce(saved);

    const onSuccess = vi.fn();
    const client = newQueryClient();
    client.setQueryData(queryKeys.engines.detail(engine.id), engine);

    renderWithProviders(
      <EngineEditor engine={engine} onSuccess={onSuccess} />,
      {
        client,
      },
    );

    expect(isGuardActive()).toBe('false');

    const nameInput = screen.getByLabelText('Engine Name') as HTMLInputElement;
    fireEvent.change(nameInput, {
      target: { value: '  Updated FFmpeg  ' },
    });
    expect(isGuardActive()).toBe('true');

    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));

    await waitFor(() => expect(onSuccess).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(isGuardActive()).toBe('false'));
    expect(nameInput.value).toBe('Updated FFmpeg');
    expect(client.getQueryData(queryKeys.engines.detail(engine.id))).toEqual(
      saved,
    );
  });
});

describe('config editors keep unsaved edits when the stored record changes', () => {
  function editStreamerCheck() {
    fireEvent.mouseDown(screen.getByRole('tab', { name: 'Network' }), {
      button: 0,
      ctrlKey: false,
    });
    const field = screen.getByLabelText<HTMLInputElement>('Streamer Check');
    fireEvent.change(field, { target: { value: '10' } });
    return field;
  }

  function renderEditor(editor: ReactElement) {
    const client = newQueryClient();
    client.setQueryData(queryKeys.engines.list(), []);
    return renderWithProviders(editor, { client });
  }

  it('merges a refetched platform, such as the one after a QR login', async () => {
    const onSubmit = vi.fn();
    const editor = (selection: unknown) => (
      <PlatformEditor
        platform={PlatformConfigSchema.parse({
          id: 'platform-bigo',
          name: 'bigo',
          credential_selection: selection,
        })}
        onSubmit={onSubmit}
        isUpdating={false}
      />
    );
    const { rerender } = renderEditor(editor({ mode: 'inherit' }));
    const field = editStreamerCheck();

    const signedIn = { mode: 'fixed', credential_id: 'account-1' };
    rerender(editor(signedIn));

    expect(field.value).toBe('10');
    expect(isGuardActive()).toBe('true');
    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));
    await waitFor(() => expect(onSubmit).toHaveBeenCalled());
    expect(onSubmit.mock.calls[0][0]).toMatchObject({
      streamer_check_delay_ms: 10_000,
      credential_selection: signedIn,
    });
  });

  it('merges a refetched template', async () => {
    const onSubmit = vi.fn();
    const editor = (folder: string) => (
      <TemplateEditor
        template={TemplateSchema.parse({
          id: 'tpl-1',
          name: 'Default',
          output_folder: folder,
        })}
        mode="edit"
        onSubmit={onSubmit}
        isSubmitting={false}
      />
    );
    const { rerender } = renderEditor(editor('/old'));
    editStreamerCheck();
    rerender(editor('/new'));

    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));
    await waitFor(() => expect(onSubmit).toHaveBeenCalled());
    expect(onSubmit.mock.calls[0][0]).toMatchObject({
      streamer_check_delay_ms: 10_000,
      output_folder: '/new',
    });
  });
});

describe('config editors surface validation errors across tabs', () => {
  it('marks the Network tab invalid when a monitoring override fails validation from another tab', async () => {
    const platform = PlatformConfigSchema.parse({
      id: 'platform-twitch',
      name: 'twitch',
    });
    const onSubmit = vi.fn();
    const client = newQueryClient();
    client.setQueryData(queryKeys.engines.list(), []);

    renderWithProviders(
      <PlatformEditor
        platform={platform}
        onSubmit={onSubmit}
        isUpdating={false}
      />,
      { client },
    );

    const networkTab = screen.getByRole('tab', { name: 'Network' });
    fireEvent.mouseDown(networkTab, { button: 0, ctrlKey: false });

    const streamerCheck = screen.getByLabelText(
      'Streamer Check',
    ) as HTMLInputElement;
    fireEvent.change(streamerCheck, { target: { value: '0.5' } });

    // Switch away before saving so the field error itself is unmounted.
    fireEvent.mouseDown(screen.getByRole('tab', { name: 'Specific' }), {
      button: 0,
      ctrlKey: false,
    });
    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));

    await waitFor(() => {
      expect(networkTab).toHaveAttribute('aria-invalid', 'true');
    });
    expect(onSubmit).not.toHaveBeenCalled();
  });
});
