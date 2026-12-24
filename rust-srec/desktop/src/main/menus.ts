import {
  app,
  clipboard,
  Menu,
  type ContextMenuParams,
  type MenuItemConstructorOptions,
  type WebContents,
} from 'electron';

import { openExternal } from './security';
import { text } from './texts';

/**
 * The menu bar of macOS. The other systems show none, but its shortcuts for
 * zooming and full screen work there as well, and on Linux the one to quit.
 */
export function installAppMenu(quit: () => void): void {
  const mac = process.platform === 'darwin';
  const quitItem: MenuItemConstructorOptions = {
    label: `Quit ${app.name}`,
    accelerator: 'CmdOrCtrl+Q',
    click: quit,
  };
  const viewMenu: MenuItemConstructorOptions = {
    role: 'viewMenu',
    submenu: [
      ...(app.isPackaged
        ? []
        : ([
            { role: 'reload' },
            { role: 'toggleDevTools' },
          ] satisfies MenuItemConstructorOptions[])),
      { role: 'resetZoom' },
      { role: 'zoomIn' },
      { role: 'zoomOut' },
      { type: 'separator' },
      { role: 'togglefullscreen' },
    ],
  };
  const template: MenuItemConstructorOptions[] = mac
    ? [
        {
          label: app.name,
          submenu: [
            { role: 'about' },
            { type: 'separator' },
            { role: 'services' },
            { type: 'separator' },
            { role: 'hide' },
            { role: 'hideOthers' },
            { type: 'separator' },
            quitItem,
          ],
        },
        { role: 'fileMenu', submenu: [{ role: 'close' }] },
        { role: 'editMenu' },
        viewMenu,
        { role: 'windowMenu' },
      ]
    : [viewMenu];
  if (process.platform === 'linux') {
    template.push({ label: app.name, submenu: [quitItem] });
  }
  Menu.setApplicationMenu(Menu.buildFromTemplate(template));
}

/** The items for a right click, or none where the page has nothing to offer. */
export function contextMenuItems(
  params: Pick<
    ContextMenuParams,
    'editFlags' | 'isEditable' | 'linkURL' | 'selectionText'
  >,
): MenuItemConstructorOptions[] {
  const { editFlags, isEditable, linkURL, selectionText } = params;
  if (isEditable) {
    return [
      { role: 'cut', label: text('cut'), enabled: editFlags.canCut },
      { role: 'copy', label: text('copy'), enabled: editFlags.canCopy },
      { role: 'paste', label: text('paste'), enabled: editFlags.canPaste },
      { type: 'separator' },
      {
        role: 'selectAll',
        label: text('selectAll'),
        enabled: editFlags.canSelectAll,
      },
    ];
  }
  const items: MenuItemConstructorOptions[] = [];
  if (/^https?:/.test(linkURL)) {
    items.push(
      { label: text('openLink'), click: () => void openExternal(linkURL) },
      {
        label: text('copyLink'),
        click: () => void clipboard.writeText(linkURL),
      },
    );
  }
  if (selectionText.trim() !== '') {
    items.push({ role: 'copy', label: text('copy') });
  }
  return items;
}

export function showContextMenus(contents: WebContents): void {
  contents.on('context-menu', (_event, params) => {
    const items = contextMenuItems(params);
    if (items.length > 0) Menu.buildFromTemplate(items).popup();
  });
}
