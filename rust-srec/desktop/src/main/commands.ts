import { app, dialog, ipcMain, shell, type BrowserWindow } from 'electron';

import type {
  DesktopCommand,
  DesktopInitialState,
  HostCommand,
  OpenCommand,
  OpenTarget,
  ShellCommand,
} from '@bridge';

import type { Backend } from './backend';
import { dataDir, logDir } from './paths';
import { isPage, openExternal } from './security';

const HOST_COMMANDS: Record<HostCommand, true> = {
  get_desktop_settings: true,
  update_desktop_settings: true,
  set_desktop_locale: true,
  set_login_start: true,
  finish_setup: true,
  set_recordings_folder: true,
  disk_usage: true,
  test_remote_backend_connection: true,
  desktop_auto_login: true,
  set_desktop_password: true,
  check_desktop_tools: true,
  check_for_updates: true,
  skip_update_version: true,
  set_desktop_notifications: true,
  peek_pending_license_deep_link: true,
  clear_pending_license_deep_link: true,
};

const OPEN_COMMANDS: Record<OpenCommand, true> = {
  open_directory_in_explorer: true,
  open_recordings_folder: true,
  open_recording_in_player: true,
  open_direct_download_in_player: true,
};

export interface CommandActions {
  frontendReady(): void;
  restart(): Promise<void>;
  switchToLocal(): Promise<void>;
  quit(): Promise<void>;
  /** `null` when the user wants to keep the window. */
  answerCloseRequest(keep: boolean | null): Promise<void>;
  answerReleaseRequest(id: number, idle: boolean): void;
  testNotification(): Promise<void>;
  takeOpenTarget(): OpenTarget | null;
  localeChanged(locale: string): void;
  dialogParent(): BrowserWindow | undefined;
}

type Args = Record<string, unknown>;

/**
 * What a call answers. Electron puts its own words before the message of an
 * error thrown in a handler, and the page shows the message to the user.
 */
export type Reply = { value: unknown } | { error: string };

function stringArg(args: Args, name: string): string {
  const value = args[name];
  if (typeof value !== 'string') throw new Error(`Missing '${name}'.`);
  return value;
}

/** Opens a file or folder with the program the user chose for it. */
export async function openPath(path: string): Promise<void> {
  const problem = await shell.openPath(path);
  if (problem) throw new Error(problem);
}

/** Opens what the backend process answers to `command`. */
export async function openFromHost(
  backend: Backend,
  command: OpenCommand,
  args?: Args,
): Promise<void> {
  const path = await backend.call(command, args);
  if (typeof path !== 'string') throw new Error('There is nothing to open.');
  await openPath(path);
}

async function pickPath(
  args: Args,
  parent: BrowserWindow | undefined,
): Promise<string | null> {
  const options: Electron.OpenDialogOptions = {
    properties:
      args['mode'] === 'directory'
        ? ['openDirectory', 'createDirectory']
        : ['openFile'],
  };
  if (typeof args['defaultPath'] === 'string') {
    options.defaultPath = args['defaultPath'];
  }
  const { canceled, filePaths } = parent
    ? await dialog.showOpenDialog(parent, options)
    : await dialog.showOpenDialog(options);
  return canceled ? null : (filePaths[0] ?? null);
}

/** Answers the page's calls. */
export function serveCommands(backend: Backend, actions: CommandActions): void {
  const shellCommands: Record<ShellCommand, (args: Args) => unknown> = {
    frontend_ready: () => actions.frontendReady(),
    restart_desktop: () => actions.restart(),
    quit_desktop: () => actions.quit(),
    answer_close_request: ({ keep }) =>
      actions.answerCloseRequest(typeof keep === 'boolean' ? keep : null),
    answer_release_request: ({ id, idle }) => {
      if (typeof id === 'number')
        actions.answerReleaseRequest(id, idle === true);
    },
    switch_to_local_backend: () => actions.switchToLocal(),
    take_open_target: () => actions.takeOpenTarget(),
    test_desktop_notifications: () => actions.testNotification(),
    open_desktop_recovery_location: ({ location }) =>
      openPath(location === 'logs' ? logDir() : dataDir()),
    pick_path: (args) => pickPath(args, actions.dialogParent()),
    reveal_item: (args) => shell.showItemInFolder(stringArg(args, 'path')),
    open_external: (args) => openExternal(stringArg(args, 'url')),
  };

  ipcMain.on('desktop:initial', (event) => {
    if (!isPage(event.senderFrame)) {
      // Without an answer, the caller stays blocked. With a debugger attached,
      // the empty document that a window starts with asks as well.
      event.returnValue = null;
      return;
    }
    const initial: DesktopInitialState = {
      ...(backend.connection ?? {
        backendUrl: null,
        backendMode: 'local',
        remoteUrl: null,
        locale: null,
        notifications: null,
        appVersion: app.getVersion(),
        previousVersion: null,
      }),
      setupDone: backend.settings.setupDone,
      backend: backend.state,
    };
    event.returnValue = initial;
  });

  const run = async (command: DesktopCommand, args: Args): Promise<unknown> => {
    if (Object.hasOwn(HOST_COMMANDS, command)) {
      const reply = await backend.call(command, args);
      if (command === 'set_desktop_locale' && typeof reply === 'string') {
        actions.localeChanged(reply);
      }
      return reply;
    }
    if (Object.hasOwn(OPEN_COMMANDS, command)) {
      await openFromHost(backend, command as OpenCommand, args);
      return null;
    }
    if (Object.hasOwn(shellCommands, command)) {
      return await shellCommands[command as ShellCommand](args);
    }
    throw new Error('Unknown command.');
  };

  ipcMain.handle(
    'desktop:invoke',
    async (event, command: DesktopCommand, args: Args = {}): Promise<Reply> => {
      if (!isPage(event.senderFrame)) throw new Error('Not allowed.');
      try {
        return { value: await run(command, args) };
      } catch (error) {
        return {
          error: error instanceof Error ? error.message : String(error),
        };
      }
    },
  );
}
