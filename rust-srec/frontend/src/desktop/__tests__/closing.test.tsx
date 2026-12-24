import { act, screen, within } from '@testing-library/react';
import type { ComponentProps } from 'react';

import { WindowCard } from '@/components/config/desktop/window-card';
import { stubDesktopBridge } from '@/test/desktop-bridge';
import { newQueryClient, renderWithProviders, testI18n } from '@/test/render';

import type { CloseRequest } from '../bridge-types';
import { CloseChoiceDialog } from '../close-choice-dialog';
import { DesktopApp } from '../desktop-app';

vi.mock('@/utils/desktop', () => ({ isDesktopBuild: () => true }));
vi.mock('@tanstack/react-router', async (original) => ({
  ...(await original<typeof import('@tanstack/react-router')>()),
  RouterProvider: () => {
    throw new Error('broken page');
  },
}));

const request = (tray = true): CloseRequest => ({ activeRecordings: 1, tray });

describe('the question before closing', () => {
  beforeEach(() => {
    // jsdom has no modal dialogs.
    HTMLDialogElement.prototype.showModal = function (this: HTMLDialogElement) {
      this.open = true;
    };
  });
  afterEach(() => {
    Reflect.deleteProperty(HTMLDialogElement.prototype, 'showModal');
    vi.unstubAllGlobals();
  });

  it('marks its choice without changing the one in the settings behind it', () => {
    const shell = stubDesktopBridge();
    const settings = {
      loginStart: 'nothing',
      closeToTray: true,
      minimizeToTray: true,
      activeBackendMode: 'local',
    } as ComponentProps<typeof WindowCard>['snapshot'];
    const actions = {
      isChanging: () => false,
      loginStart: { isPending: false },
    } as unknown as ComponentProps<typeof WindowCard>['actions'];
    renderWithProviders(
      <>
        <WindowCard snapshot={settings} actions={actions} />
        <CloseChoiceDialog />
      </>,
    );
    act(() => shell.emit('close-requested', request()));

    const dialog = screen.getByRole('dialog');
    const inDialog = within(dialog).getByRole('radio', {
      name: /Keep recording/,
    });
    expect(inDialog).toBeChecked();
    for (const choice of screen.getAllByRole('radio', {
      name: /Keep recording/,
    }))
      expect(choice).toBeChecked();
    expect(dialog).toHaveTextContent('Rust-Srec stays in the tray');

    // Desktops without a tray.
    act(() => (dialog as HTMLDialogElement).removeAttribute('open'));
    act(() => shell.emit('close-requested', request(false)));
    expect(dialog).toHaveTextContent('Rust-Srec stays minimized');
  });

  it('is still asked after the pages crashed', () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    const shell = stubDesktopBridge();
    const router = {
      options: { context: { queryClient: newQueryClient() } },
      subscribe: () => () => {},
    } as unknown as ComponentProps<typeof DesktopApp>['router'];
    renderWithProviders(<DesktopApp i18n={testI18n()} router={router} />);

    expect(
      screen.getByRole('heading', { name: 'The window stopped working.' }),
    ).toBeVisible();
    expect(shell.invoke).toHaveBeenCalledWith('frontend_ready', undefined);
    act(() => shell.emit('close-requested', request()));
    expect(screen.getByRole('dialog')).toBeVisible();
  });
});
