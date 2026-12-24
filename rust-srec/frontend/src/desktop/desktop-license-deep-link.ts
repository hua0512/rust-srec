import { invokeDesktop, isDesktopRuntime } from './bridge';

/**
 * Reads a pending license token queued by a `rust-srec://license?token=...`
 * deep link without clearing it, so transient auth or network errors do not
 * discard the token before the user sees the confirmation prompt.
 */
export async function peekPendingLicenseDeepLink(): Promise<string | null> {
  if (!isDesktopRuntime()) return null;
  const token = await invokeDesktop('peek_pending_license_deep_link');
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
  if (!isDesktopRuntime()) return false;
  return (
    (await invokeDesktop('clear_pending_license_deep_link', { token })) === true
  );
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
