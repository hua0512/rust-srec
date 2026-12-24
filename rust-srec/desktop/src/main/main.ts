import { once } from 'node:events';

import {
  app,
  dialog,
  powerMonitor,
  protocol,
  session,
  type MessageBoxOptions,
} from 'electron';

import { Backend } from './backend';
import { openFromHost, openPath, serveCommands } from './commands';
import { saveDownloads } from './downloads';
import { hostLaunch } from './host-launch';
import { HostProcess } from './host-process';
import type {
  ExitPrompt,
  HostEvent,
  HostNotification,
  TraySnapshot,
} from './host-protocol';
import { installAppMenu } from './menus';
import { showNotification } from './notifications';
import { dataDir, logDir, pageRoot, shellDir } from './paths';
import { restrictPermissions } from './security';
import { setTextLocale, text } from './texts';
import { AppTray } from './tray';
import { MainWindow } from './window';

const LINK_SCHEME = 'rust-srec:';

const backend = new Backend(
  (port, handlers) => new HostProcess(hostLaunch(port), handlers),
);
const window = new MainWindow({
  backendUrl: () => backend.connection?.backendUrl,
  onClose: closeWindow,
  onMinimize: () => {
    if (backend.settings.minimizeToTray && !needsUser()) window.hide();
  },
});
let tray: AppTray | null = null;
/** The last one the backend sent, for a tray that does not exist yet. */
let traySnapshot: TraySnapshot | null = null;
let asking = false;
let quitting = false;

/** Whether nothing records until the user has seen the page. */
function needsUser(): boolean {
  const { phase } = backend.state;
  return phase === 'failed' || phase === 'stopped';
}

function closeWindow(): void {
  if (needsUser()) void quit();
  else if (backend.settings.closeToTray) window.hide();
  else void confirmAndQuit();
}

/** Asks before running recordings are stopped, if the user wants to be asked. */
async function confirmed(action: 'quit' | 'restart'): Promise<boolean> {
  if (asking || quitting) return false;
  if (!backend.running) return true;
  asking = true;
  try {
    const prompt = (await backend.call('exit_prompt', {
      action,
    })) as ExitPrompt | null;
    if (!prompt) return true;
    const options: MessageBoxOptions = {
      type: 'warning',
      message: prompt.title,
      detail: prompt.message,
      buttons: [prompt.confirm, prompt.cancel],
      defaultId: 1,
      cancelId: 1,
      noLink: true,
    };
    const parent = window.visibleWindow;
    const { response } = parent
      ? await dialog.showMessageBox(parent, options)
      : await dialog.showMessageBox(options);
    return response === 0;
  } catch (error) {
    // A backend that does not answer has nothing left to lose.
    console.warn('Could not ask about running recordings:', error);
    return true;
  } finally {
    asking = false;
  }
}

/** Ends the app once the backend has finished its recordings. */
async function quit(): Promise<void> {
  if (quitting) return;
  quitting = true;
  await backend.close();
  session.defaultSession.flushStorageData();
  tray?.destroy();
  app.exit(0);
}

async function confirmAndQuit(): Promise<void> {
  if (await confirmed('quit')) await quit();
}

function notify(notification: HostNotification): void {
  showNotification(notification, (target) => {
    window.open();
    if (target.streamerId || target.sessionId) {
      window.send('open-target', target);
    }
  });
}

function onHostEvent(event: HostEvent): void {
  switch (event.event) {
    case 'listening':
      setTextLocale(event.payload.locale);
      break;
    case 'tray':
      traySnapshot = event.payload;
      tray?.update(event.payload);
      break;
    case 'notify':
      notify(event.payload);
      break;
    case 'settings-updated':
    case 'notifications-updated':
      window.send(event.event, event.payload);
      break;
    case 'update-available':
      if (event.payload.info) window.send(event.event, event.payload.info);
      if (event.payload.notification && !window.visible) {
        notify(event.payload.notification);
      }
      break;
    case 'license-link':
      window.open();
      window.send(event.event);
      break;
  }
}

/** Hands links such as `rust-srec://license?token=...` to the backend. */
function openLinks(args: string[]): void {
  const urls = args.filter((arg) => arg.startsWith(LINK_SCHEME));
  if (urls.length === 0) return;
  backend.call('open_deep_links', { urls }).catch((error: unknown) => {
    console.warn('Could not open a link:', error);
  });
}

function createTray(): AppTray {
  const report = (error: unknown) => console.warn(error);
  const created = new AppTray({
    toggleWindow: () => window.toggle(),
    openWindow: () => window.open(),
    openRecordings: () =>
      void openFromHost(backend, 'open_recordings_folder').catch(report),
    openLogs: () => void openPath(logDir()).catch(report),
    openData: () => void openPath(dataDir()).catch(report),
    checkUpdates: () =>
      void backend.call('check_for_updates_from_tray').catch(report),
    quit: () => void confirmAndQuit(),
  });
  if (traySnapshot) created.update(traySnapshot);
  return created;
}

async function run(): Promise<void> {
  backend.on('host', onHostEvent);
  backend.on('state', (state) => {
    window.send('backend-state', state);
    if (state.phase === 'failed') window.open();
  });
  backend.on('moved', () => window.reload());
  backend.on('gaveUp', () => {
    notify({
      title: text('stoppedTitle'),
      body: text('stoppedBody'),
      streamerId: null,
      sessionId: null,
    });
  });

  app.on('second-instance', (_event, args) => {
    window.open();
    openLinks(args);
  });
  app.on('open-url', (event, url) => {
    event.preventDefault();
    openLinks([url]);
  });
  app.on('activate', () => window.open());
  app.on('window-all-closed', () => {
    // The app goes on in the tray.
  });
  app.on('before-quit', (event) => {
    event.preventDefault();
    void quit();
  });

  const listening = Promise.race([
    once(backend, 'moved'),
    once(backend, 'gaveUp'),
  ]);
  backend.start();
  await app.whenReady();

  // The typings leave the event out.
  powerMonitor.on('shutdown', (event?: Electron.Event) => {
    event?.preventDefault();
    void quit();
  });
  protocol.registerSource('app', {
    routes: [
      {
        match: { host: 'rust-srec' },
        source: { type: 'directory', root: pageRoot() },
      },
    ],
  });
  restrictPermissions();
  saveDownloads(session.defaultSession, (save) =>
    window.send('file-save', save),
  );
  serveCommands(backend, {
    frontendReady: () => window.pageReady(),
    restart: async () => {
      if (await confirmed('restart')) await backend.restart();
    },
    switchToLocal: async () => {
      if (!(await confirmed('restart'))) return;
      await backend.call('switch_to_local_backend');
      await backend.restart();
    },
    quit: confirmAndQuit,
    testNotification: async () =>
      notify(
        (await backend.call('test_desktop_notifications')) as HostNotification,
      ),
    localeChanged: setTextLocale,
    dialogParent: () => window.visibleWindow,
  });
  installAppMenu(() => void confirmAndQuit());

  await listening;
  const minimized =
    backend.settings.startMinimized || process.argv.includes('--minimized');
  if (!minimized || needsUser()) window.open();
  tray = createTray();
  openLinks(process.argv);
}

protocol.registerSchemesAsPrivileged([
  {
    scheme: 'app',
    privileges: {
      standard: true,
      secure: true,
      supportFetchAPI: true,
      stream: true,
      codeCache: true,
    },
  },
]);
app.enableSandbox();
app.setPath('userData', shellDir());

if (app.requestSingleInstanceLock()) {
  void run();
} else {
  // The running app opens its window and gets the link, if there is one.
  app.exit(0);
}
