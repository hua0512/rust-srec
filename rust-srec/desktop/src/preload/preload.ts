import { contextBridge, ipcRenderer, type IpcRendererEvent } from 'electron';

import type {
  BackendState,
  DesktopBridge,
  DesktopEvent,
  DesktopInitialState,
} from '@bridge';

import type { Reply } from '../main/commands';

type Listener = (
  electronEvent: IpcRendererEvent,
  event: DesktopEvent,
  payload: unknown,
) => void;

let backendState: BackendState;
const trackState: Listener = (_, event, payload) => {
  if (event === 'backend-state') backendState = payload as BackendState;
};
// Before the state is read, so no change in between is lost.
ipcRenderer.on('desktop:event', trackState);

// The page reads the backend's address while its modules load, before any
// asynchronous call could answer.
const initial = ipcRenderer.sendSync(
  'desktop:initial',
) as DesktopInitialState | null;

// `null` for a document that is not the app's page, which gets no bridge.
if (initial) {
  backendState = initial.backend;

  const bridge: DesktopBridge = {
    initial,
    backendState: () => backendState,
    invoke: async (command, args) => {
      const reply = (await ipcRenderer.invoke(
        'desktop:invoke',
        command,
        args,
      )) as Reply;
      if ('error' in reply) throw new Error(reply.error);
      return reply.value;
    },
    on: (event, handler) => {
      const listener: Listener = (_, name, payload) => {
        if (name === event) handler(payload);
      };
      ipcRenderer.on('desktop:event', listener);
      return () => ipcRenderer.off('desktop:event', listener);
    },
  };

  contextBridge.exposeInMainWorld('rustSrecDesktop', bridge);
}
