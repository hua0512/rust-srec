/** Whether the app has a menu bar and a Dock instead of a tray and a taskbar. */
export function isMac(): boolean {
  return navigator.userAgent.includes('Macintosh');
}
