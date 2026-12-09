import { isDesktopBuild } from '@/utils/desktop';
import { isTauriRuntime } from '@/utils/tauri';

export const LICENSE_DEEP_LINK_EVENT = 'rust-srec://license-deep-link-received';

/**
 * Reads a pending license token queued by a `rust-srec://license?token=...`
 * deep link without clearing it, so transient auth or network errors do not
 * discard the token before the user sees the confirmation prompt.
 */
export async function peekPendingLicenseDeepLink(): Promise<string | null> {
  if (!isDesktopBuild() || !isTauriRuntime()) {
    return null;
  }
  const { invoke } = await import('@tauri-apps/api/core');
  const token = await invoke<string | null>('peek_pending_license_deep_link');
  if (typeof token !== 'string') {
    return null;
  }
  const trimmed = token.trim();
  return trimmed.length > 0 ? trimmed : null;
}

/**
 * Clears the queued license token in the desktop shell only if it still
 * matches `token`, leaving any newer deep-link token intact.
 */
export async function clearPendingLicenseDeepLink(
  token: string,
): Promise<boolean> {
  if (!isDesktopBuild() || !isTauriRuntime()) {
    return false;
  }
  const { invoke } = await import('@tauri-apps/api/core');
  return invoke<boolean>('clear_pending_license_deep_link', { token });
}

/**
 * Subscribe to notifications that a new license activation deep link arrived.
 * The event itself carries no secret payload; callers retrieve the token via
 * `peekPendingLicenseDeepLink`.
 */
export async function listenLicenseDeepLinkReceived(
  handler: () => void,
): Promise<() => void> {
  if (!isDesktopBuild() || !isTauriRuntime()) {
    return () => {};
  }
  const { listen } = await import('@tauri-apps/api/event');
  return listen(LICENSE_DEEP_LINK_EVENT, () => {
    handler();
  });
}

/**
 * Redact a license token for display in confirmation dialogs so the full secret
 * is never exposed on screen or in screenshots.
 */
export function maskLicenseToken(token: string): string {
  const trimmed = token.trim();
  if (trimmed.length >= 20) {
    return `${trimmed.slice(0, 8)}…${trimmed.slice(-6)}`;
  }
  return '••••••••';
}
