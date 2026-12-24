import { useEffect, useRef } from 'react';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { toast } from 'sonner';

import {
  onDesktopUpdateAvailable,
  openDesktopExternalUrl,
  skipDesktopUpdateVersion,
} from '@/desktop/desktop-settings';

const UPDATE_TOAST_DURATION_MS = 12_000;

export function DesktopUpdateListener() {
  const { i18n } = useLingui();
  const i18nRef = useRef(i18n);
  i18nRef.current = i18n;

  useEffect(() => {
    return onDesktopUpdateAvailable((info) => {
      if (!info.updateAvailable) return;

      const currentI18n = i18nRef.current;
      const isUncovered = info.coveredByLicense === false;
      const showToast = isUncovered ? toast.warning : toast.info;

      showToast(
        currentI18n._(msg`Rust-Srec v${info.latestVersion} is available`),
        {
          id: `desktop-update-${info.latestVersion}`,
          duration: UPDATE_TOAST_DURATION_MS,
          description: isUncovered
            ? currentI18n._(
                msg`You are running v${info.currentVersion}. This release was published after your included update period; renew before installing.`,
              )
            : currentI18n._(msg`You are running v${info.currentVersion}.`),
          action: {
            label: isUncovered
              ? currentI18n._(msg`View release`)
              : currentI18n._(msg`Download`),
            onClick: () => {
              void openDesktopExternalUrl(info.releaseUrl).catch((error) => {
                console.error('[desktop] failed to open release URL:', error);
                toast.error(
                  currentI18n._(msg`Failed to open the release page.`),
                );
              });
            },
          },
          cancel: {
            label: currentI18n._(msg`Skip`),
            onClick: () => {
              void skipDesktopUpdateVersion(info.latestVersion).catch(
                (error) => {
                  console.error(
                    '[desktop] failed to skip update version:',
                    error,
                  );
                  toast.error(
                    currentI18n._(msg`Failed to skip this update version.`),
                  );
                },
              );
            },
          },
        },
      );
    });
  }, []);

  return null;
}
