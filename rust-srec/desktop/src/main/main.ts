import { once } from 'node:events';
import fs from 'node:fs';
import path from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';

import {
  app,
  BaseWindow,
  dialog,
  powerMonitor,
  protocol,
  session,
  type MessageBoxOptions,
} from 'electron';

import type { CloseRequest, OpenTarget, ReleaseRequest } from '@bridge';

import { Backend } from './backend';
import { openFromHost, openPath, serveCommands } from './commands';
import { saveDownloads, savesRunning } from './downloads';
import { Hibernation } from './hibernation';
import { appImage, hostLaunch } from './host-launch';
import { HostProcess } from './host-process';
import type {
  ExitPrompt,
  HostEvent,
  HostNotification,
  TraySnapshot,
  UpdateNotice,
} from './host-protocol';
import { linksIn, registerLinks } from './links';
import { logProblem, startLog } from './log';
import { installAppMenu } from './menus';
import { showNotification } from './notifications';
import { dataDir, IDENTIFIER, logDir, pageRoot, shellDir } from './paths';
import { restrictPermissions } from './security';
import { setTextLocale, text } from './texts';
import { AppTray } from './tray';
import { MainWindow } from './window';

/** Ends the running app without questions. The Windows installer uses it. */
const QUIT = '--quit';

/** A panel that starts with the session is there by then. */
const TRAY_WAIT_MS = 10_000;

/** How long the backend may take to say whether something records. */
const ANSWER_LIMIT_MS = 5_000;

const backend = new Backend(
  (port, handlers) => new HostProcess(hostLaunch(port), handlers),
);
const window = new MainWindow({
  backendUrl: () => backend.connection?.backendUrl,
  onClose: closeWindow,
  onMinimize: () => {
    if (backend.settings.minimizeToTray && tray && !needsUser()) window.hide();
  },
  onAway: () => hibernation.update(),
  onBroken: () => void explainBrokenPage(),
});
const hibernation = new Hibernation({
  waiting: () =>
    window.away &&
    tray !== null &&
    backend.settings.hibernateInTray &&
    !quitting,
  free: () =>
    window.ready &&
    backend.state.phase === 'ready' &&
    !asking &&
    !savesRunning(),
  ask: (id) =>
    window.send('release-requested', { id } satisfies ReleaseRequest),
  release: () => window.release(),
});
/** `null` where the desktop shows no tray icons. */
let tray: AppTray | null = null;
/** The last one the backend sent, for a tray that does not exist yet. */
let traySnapshot: TraySnapshot | null = null;
/** Unknown on Linux until the backend process has asked the desktop. */
let trayArea = process.platform === 'linux' ? null : true;
let trayWanted = false;
/** What a click asked to see, until the page fetches it. */
let openTarget: OpenTarget | null = null;
/** The page is asking what the close button does. */
let closeAsked = false;
let asking = false;
let quitting = false;

/** Whether nothing records until the user has seen the page. */
function needsUser(): boolean {
  const { phase } = backend.state;
  return phase === 'failed' || phase === 'stopped';
}

function closeWindow(): void {
  const { closeToTray, closeChoiceMade, setupDone } = backend.settings;
  if (needsUser()) {
    void quit();
  } else if (!closeToTray || !setupDone) {
    void confirmAndQuit();
  } else if (
    closeChoiceMade ||
    closeAsked ||
    !window.ready ||
    backend.state.phase !== 'ready'
  ) {
    putAway();
  } else {
    closeAsked = true;
    window.send('close-requested', {
      activeRecordings: backend.activeRecordings,
      tray: tray !== null,
    } satisfies CloseRequest);
  }
}

function putAway(): void {
  if (tray) window.hide();
  // Hidden, nothing on the screen could bring it back.
  else window.minimize();
}

async function answerCloseRequest(keep: boolean | null): Promise<void> {
  closeAsked = false;
  if (keep === null) return;
  await backend.call('set_close_choice', { keep }).catch(report);
  if (keep) putAway();
  // The page has said what happens to running recordings.
  else await quit();
}

function ask(options: MessageBoxOptions): Promise<{ response: number }> {
  const parent = window.visibleWindow;
  return parent
    ? dialog.showMessageBox(parent, options)
    : dialog.showMessageBox(options);
}

/** The page cannot say what is wrong with itself. */
async function explainBrokenPage(): Promise<void> {
  if (asking || quitting) return;
  asking = true;
  let response: number;
  try {
    do {
      ({ response } = await ask({
        type: 'error',
        message: text('brokenTitle'),
        detail: text('brokenMessage'),
        buttons: [text('loadAgain'), text('openLogs'), text('quit')],
        defaultId: 0,
        cancelId: 0,
        noLink: true,
      }));
      if (response === 1) await openPath(logDir()).catch(report);
    } while (response === 1);
  } finally {
    asking = false;
  }
  if (response === 2) await confirmAndQuit();
  else window.reload();
}

/**
 * Some systems, such as Ubuntu since 24.04, let only installed packages use
 * Chromium's sandbox. The launcher of the AppImage then switches it off.
 */
async function explainMissingSandbox(): Promise<void> {
  if (!appImage() || !process.argv.includes('--no-sandbox')) return;
  const shown = path.join(shellDir(), 'sandbox-notice-shown');
  if (fs.existsSync(shown)) return;
  fs.writeFileSync(shown, '');
  logProblem("Running without Chromium's sandbox.");
  await ask({
    type: 'info',
    message: text('sandboxTitle'),
    detail: text('sandboxMessage'),
    buttons: [text('ok')],
    noLink: true,
  });
}

/** Asks before running recordings are stopped, if the user wants to be asked. */
async function confirmed(action: 'quit' | 'restart'): Promise<boolean> {
  if (asking || quitting) return false;
  if (!backend.running) return true;
  asking = true;
  try {
    const prompt = (await Promise.race([
      backend.call('exit_prompt', { action }),
      sleep(ANSWER_LIMIT_MS, null, { ref: false }).then(() => {
        throw new Error('The backend did not answer.');
      }),
    ])) as ExitPrompt | null;
    if (!prompt) return true;
    const { response } = await ask({
      type: 'warning',
      message: prompt.title,
      detail: prompt.message,
      buttons: [prompt.confirm, prompt.cancel],
      defaultId: 1,
      cancelId: 1,
      noLink: true,
    });
    return response === 0;
  } catch (error) {
    // A backend that does not answer has nothing left to lose.
    logProblem('Could not ask about running recordings:', error);
    return true;
  } finally {
    asking = false;
  }
}

/** Ends the app once the backend has finished its recordings. */
async function quit(): Promise<void> {
  if (quitting) return;
  quitting = true;
  hibernation.update();
  await backend.close();
  session.defaultSession.flushStorageData();
  tray?.destroy();
  app.exit(0);
}

async function confirmAndQuit(): Promise<void> {
  if (await confirmed('quit')) await quit();
}

function openAt(target: OpenTarget): void {
  if (target.streamerId || target.sessionId) {
    openTarget = target;
    window.forgetRoute();
  }
  window.open();
  window.send('open-target');
}

function notify(notification: HostNotification): void {
  showNotification(notification, openAt, () => {
    if (process.platform === 'linux' || !backend.running) return;
    const { title, body } = notification;
    backend.call('show_system_notification', { title, body }).catch(report);
  });
}

function onHostEvent(event: HostEvent): void {
  switch (event.event) {
    case 'listening':
      setTextLocale(event.payload.locale);
      hibernation.update();
      break;
    case 'tray':
      traySnapshot = event.payload;
      tray?.update(event.payload);
      break;
    case 'tray-area':
      if (event.payload.shown === trayArea) break;
      trayArea = event.payload.shown;
      placeTray();
      break;
    case 'notify':
      notify(event.payload);
      break;
    case 'settings-updated':
      hibernation.update();
      window.send(event.event, event.payload);
      break;
    case 'notifications-updated':
      window.send(event.event, event.payload);
      break;
    case 'update-available':
      showUpdate(event.payload);
      break;
    case 'license-link':
      window.open();
      window.send(event.event);
      break;
  }
}

function showUpdate({ info, notification }: UpdateNotice): void {
  if (info) window.send('update-available', info);
  // The page shows an update itself, but not that there is none.
  if (notification && !(info && window.visible)) notify(notification);
}

async function checkForUpdates(): Promise<void> {
  const notice = await backend.call('check_for_updates_from_tray');
  // The window may be behind others.
  if (window.visible) window.open();
  showUpdate(notice as UpdateNotice);
}

/** Hands links such as `rust-srec://license?token=...` to the backend. */
function openLinks(args: string[]): void {
  const urls = linksIn(args);
  if (urls.length === 0) return;
  backend.call('open_deep_links', { urls }).catch((error: unknown) => {
    logProblem('Could not open a link:', error);
  });
}

function report(error: unknown): void {
  logProblem('Could not do that:', error);
}

/**
 * Called again when the desktop starts or stops showing tray icons: one that
 * was made too early does not move into a tray that appears later.
 */
function placeTray(): void {
  if (!trayWanted || trayArea === null) return;
  tray?.destroy();
  // Without a tray area, most X11 desktops still show icons in the older way,
  // which nothing here can ask about.
  const { WAYLAND_DISPLAY, XDG_CURRENT_DESKTOP } = process.env;
  const olderIcons =
    !WAYLAND_DISPLAY && !XDG_CURRENT_DESKTOP?.split(':').includes('GNOME');
  tray = trayArea || olderIcons ? createTray() : null;
  hibernation.update();
}

function createTray(): AppTray {
  const created = new AppTray({
    toggleWindow: () => window.toggle(),
    openWindow: () => window.open(),
    openStreamer: (id) => openAt({ streamerId: id, sessionId: null }),
    openRecordings: () =>
      void openFromHost(backend, 'open_recordings_folder').catch(report),
    openLogs: () => void openPath(logDir()).catch(report),
    openData: () => void openPath(dataDir()).catch(report),
    checkUpdates: () => void checkForUpdates().catch(report),
    quit: () => void confirmAndQuit(),
  });
  if (traySnapshot) created.update(traySnapshot);
  return created;
}

/**
 * Windows tells only windows that the session ends, and the page's window may
 * not exist. It waits for an app that asks for time only while that shows a
 * window. It ends one without a window at once for asking, but otherwise gives
 * it a few seconds.
 */
function watchSessionEnd(): void {
  const listener = new BaseWindow({ show: false, skipTaskbar: true });
  listener.on('query-session-end', (event) => {
    if (traySnapshot?.recording && window.visible) event.preventDefault();
    void quit();
  });
}

async function run(): Promise<void> {
  startLog(logDir());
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
    if (args.includes(QUIT)) {
      void quit();
      return;
    }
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

  registerLinks();
  if (process.platform === 'win32') watchSessionEnd();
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
    frontendReady: () => {
      closeAsked = false;
      window.pageReady();
      explainMissingSandbox().catch(report);
    },
    restart: async () => {
      if (await confirmed('restart')) await backend.restart();
    },
    switchToLocal: async () => {
      if (!(await confirmed('restart'))) return;
      await backend.call('switch_to_local_backend');
      await backend.restart();
    },
    quit: confirmAndQuit,
    answerCloseRequest,
    answerReleaseRequest: (id, idle) => hibernation.answer(id, idle),
    testNotification: async () =>
      notify(
        (await backend.call('test_desktop_notifications')) as HostNotification,
      ),
    takeOpenTarget: () => {
      const target = openTarget;
      openTarget = null;
      return target;
    },
    localeChanged: setTextLocale,
    dialogParent: () => window.visibleWindow,
  });
  installAppMenu(() => void confirmAndQuit());

  await listening;
  const inTray =
    process.argv.includes('--minimized') && backend.settings.setupDone;
  if (!inTray || needsUser()) window.open();
  trayWanted = true;
  placeTray();
  if (inTray) {
    setTimeout(() => {
      // Otherwise nothing on the screen would say that the app runs.
      if (!tray && !quitting) window.openMinimized();
    }, TRAY_WAIT_MS);
  }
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
// The same as in the shortcuts, or Windows does not show the notifications.
if (process.platform === 'win32') app.setAppUserModelId(IDENTIFIER);

// Otherwise the running app gets the arguments: a link, or that it should end.
if (app.requestSingleInstanceLock() && !process.argv.includes(QUIT)) {
  void run();
} else {
  app.exit(0);
}
