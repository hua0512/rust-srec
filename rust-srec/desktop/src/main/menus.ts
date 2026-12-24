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
 * zooming and full screen work there as well.
 */
export function installAppMenu(quit: () => void): void {
  const mac = process.platform === 'darwin';
  const template: MenuItemConstructorOptions[] = [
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
        {
          label: `Quit ${app.name}`,
          accelerator: 'CmdOrCtrl+Q',
          click: quit,
        },
      ],
    },
    { role: 'fileMenu', visible: mac, submenu: [{ role: 'close' }] },
    { role: 'editMenu' },
    {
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
    },
    { role: 'windowMenu' },
  ];
  Menu.setApplicationMenu(
    Menu.buildFromTemplate(mac ? template : template.slice(3, 4)),
  );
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
