import { useEffect, useRef } from 'react';
import {
  useMutation,
  useMutationState,
  useQuery,
  useQueryClient,
  type QueryClient,
} from '@tanstack/react-query';
import { useRouter } from '@tanstack/react-router';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { toast } from 'sonner';

import { queryKeys } from '@/api/query-keys';
import type { DesktopBackendMode } from '@/desktop/bridge-types';
import { endDesktopBackendSession } from '@/desktop/desktop-backend-switch';
import {
  desktopSettingsQueryOptions,
  recordingsDiskQueryOptions,
} from '@/desktop/desktop-queries';
import {
  checkForDesktopUpdates,
  DesktopSettingsSchema,
  onDesktopSettingsUpdated,
  onDesktopUpdateAvailable,
  restartDesktopApp,
  setDesktopPassword,
  setLoginStart,
  setRecordingsFolder,
  skipDesktopUpdateVersion,
  updateDesktopSettings,
  type DesktopSettings,
  type DesktopSettingsSnapshot,
  type LoginStart,
} from '@/desktop/desktop-settings';
import { errorMessage } from '@/lib/api-error';
import { clearDesktopAutoLoginSessionFn } from '@/server/functions/auth';

const SETTINGS_KEY = desktopSettingsQueryOptions.queryKey;
const CHANGE_KEY = ['desktop', 'settings', 'change'] as const;
// `update_desktop_settings` replaces the whole settings file and the shell runs
// commands concurrently, so every settings write shares this scope, which
// makes TanStack Query run them one at a time. Each write is then built from
// the shell's reply to the one before it.
const WRITE_SCOPE = { id: 'desktop-settings' };

type SettingsChange = Partial<DesktopSettings>;

/**
 * The settings as the shell last reported them, without optimistic values.
 * Writes are built from this rather than from the query cache, which may hold
 * changes whose own write is still queued or about to fail. It lives outside
 * the hook because a write can settle after the page was left and opened
 * again, and the page that is open then must see its outcome.
 */
const confirmedSettings: { current: DesktopSettings | null } = {
  current: null,
};

/** Changes that are queued or in flight, oldest first. */
function pendingChanges(
  queryClient: QueryClient,
  except?: SettingsChange,
): SettingsChange[] {
  return queryClient
    .getMutationCache()
    .findAll({ mutationKey: CHANGE_KEY, status: 'pending' })
    .map((mutation) => mutation.state.variables as SettingsChange)
    .filter((change) => change !== except);
}

/** The settings of the desktop app, and everything that changes them. */
export function useDesktopSettings() {
  const { i18n } = useLingui();
  const queryClient = useQueryClient();
  const router = useRouter();

  const query = useQuery({
    ...desktopSettingsQueryOptions,
    queryFn: async (context) => {
      const loaded = await desktopSettingsQueryOptions.queryFn!(context);
      confirmedSettings.current = DesktopSettingsSchema.parse(loaded);
      return loaded;
    },
  });

  const patchSnapshot = (patch: Partial<DesktopSettingsSnapshot>) =>
    queryClient.setQueryData(SETTINGS_KEY, (prev) =>
      prev ? { ...prev, ...patch } : prev,
    );
  /**
   * Puts the shell's settings in the cache with the values of changes that are
   * not written yet laid over them, so a reply or event for one write does not
   * take back what the user changed after it.
   */
  const applyConfirmed = (
    confirmed: DesktopSettings,
    except?: SettingsChange,
  ) => {
    confirmedSettings.current = confirmed;
    patchSnapshot(
      Object.assign(
        { ...confirmed },
        ...pendingChanges(queryClient, except),
      ) as DesktopSettings,
    );
  };
  // Writes are built from the snapshot, which may be stale (for example a
  // backup restored since the page loaded makes the shell refuse the
  // `requireLogin: true` every write carries), so a failed write of any
  // setting fetches it again.
  const refetch = () =>
    void queryClient.invalidateQueries({ queryKey: SETTINGS_KEY, exact: true });
  const write = (change: SettingsChange) => {
    const confirmed = confirmedSettings.current;
    if (!confirmed) {
      return Promise.reject(new Error('Desktop settings have not loaded yet.'));
    }
    return updateDesktopSettings({ ...confirmed, ...change });
  };

  const applyConfirmedRef = useRef(applyConfirmed);
  const refetchRef = useRef(refetch);
  useEffect(() => {
    applyConfirmedRef.current = applyConfirmed;
    refetchRef.current = refetch;
  });
  useEffect(
    () =>
      onDesktopSettingsUpdated((updated) => applyConfirmedRef.current(updated)),
    [],
  );
  // The app looks for updates by itself as well.
  useEffect(() => onDesktopUpdateAvailable(() => refetchRef.current()), []);

  const change = useMutation({
    mutationKey: CHANGE_KEY,
    scope: WRITE_SCOPE,
    mutationFn: write,
    onMutate: async (change) => {
      await queryClient.cancelQueries({ queryKey: SETTINGS_KEY });
      patchSnapshot(change);
    },
    onSuccess: (updated, change) => {
      applyConfirmed(updated);
      if (change.requireLogin && updated.requireLogin) void signOut();
    },
    onError: (error, change) => {
      // Back to what the shell holds, keeping the values of later changes.
      if (confirmedSettings.current) {
        applyConfirmed(confirmedSettings.current, change);
      }
      refetch();
      toast.error(
        errorMessage(error, i18n._(msg`Failed to update desktop setting`)),
      );
    },
  });
  const changing = useMutationState({
    filters: { mutationKey: CHANGE_KEY, status: 'pending' },
    select: (mutation) => mutation.state.variables as SettingsChange,
  });

  /** The password is asked for from now on, starting with this session. */
  const signOut = async () => {
    try {
      if (!(await clearDesktopAutoLoginSessionFn())) return;
      queryClient.clear();
      toast.info(
        i18n._(msg`Password sign-in enabled. Please sign in to continue.`),
      );
      await router.invalidate();
      void router.navigate({ to: '/login', replace: true });
    } catch (error) {
      toast.error(
        errorMessage(
          error,
          i18n._(
            msg`Password sign-in is on, but this session could not be signed out.`,
          ),
        ),
      );
    }
  };

  const backend = useMutation({
    scope: WRITE_SCOPE,
    mutationFn: write,
    onSuccess: (updated) => applyConfirmed(updated),
    onError: refetch,
  });

  const skipVersion = useMutation({
    scope: WRITE_SCOPE,
    mutationFn: skipDesktopUpdateVersion,
    onSuccess: (updated) => applyConfirmed(updated),
    onError: (error) => {
      refetch();
      toast.error(
        errorMessage(
          error,
          i18n._(msg`Failed to update skipped version preference.`),
        ),
      );
    },
  });

  const loginStart = useMutation({
    mutationFn: setLoginStart,
    onMutate: async (start: LoginStart) => {
      await queryClient.cancelQueries({ queryKey: SETTINGS_KEY });
      const previous = queryClient.getQueryData(SETTINGS_KEY)?.loginStart;
      patchSnapshot({ loginStart: start });
      return { previous };
    },
    onSuccess: (start) => patchSnapshot({ loginStart: start }),
    onError: (error, _start, context) => {
      if (context?.previous) patchSnapshot({ loginStart: context.previous });
      toast.error(
        errorMessage(
          error,
          i18n._(msg`Failed to update launch at login setting`),
        ),
      );
    },
  });

  const folder = useMutation({
    mutationFn: setRecordingsFolder,
    onSuccess: async (outputDir) => {
      patchSnapshot({ outputDir });
      await Promise.all([
        queryClient.invalidateQueries(recordingsDiskQueryOptions),
        // The same folder is part of the recording settings.
        queryClient.invalidateQueries({ queryKey: queryKeys.config.global() }),
      ]);
    },
    onError: (error) =>
      toast.error(
        errorMessage(error, i18n._(msg`This folder cannot be used.`)),
      ),
  });

  const updateCheck = useMutation({
    mutationFn: checkForDesktopUpdates,
    onSuccess: (info) =>
      patchSnapshot({ updateCheck: { checkedAt: Date.now(), info } }),
  });

  /**
   * Restarts into the saved backend. Leaving a remote server signs out of it
   * first. Local switches need no sign-out: the stored session is tagged with
   * its backend and is dropped on the next start, even if the user cancels
   * this restart to keep a recording running.
   */
  const restart = async () => {
    if (query.data?.activeBackendMode === 'remote') {
      await endDesktopBackendSession();
      queryClient.clear();
    }
    await restartDesktopApp();
  };

  /** Saves which backend to use and restarts into it. */
  const chooseBackend = async (
    backendMode: DesktopBackendMode,
    remoteUrl: string | null,
  ) => {
    await backend.mutateAsync({ backendMode, remoteUrl });
    await restart();
  };

  /**
   * Setting the password signs this session out (the backend revokes every
   * session of the account), and the `requireLogin` write then sends the user
   * to the sign-in page. A failed write keeps the setting off.
   */
  const setPasswordAndRequireLogin = async (password: string) => {
    try {
      await setDesktopPassword(password);
    } catch (error) {
      toast.error(errorMessage(error, i18n._(msg`Failed to set the password`)));
      // The account may have a password by now (set elsewhere, or restored
      // from a backup), which only a fresh snapshot shows.
      refetch();
      return false;
    }
    patchSnapshot({ passwordSetupRequired: false });
    change.mutate({ requireLogin: true });
    return true;
  };

  return {
    query,
    change: change.mutate,
    isChanging: (key: keyof DesktopSettings) =>
      changing.some((change) => key in change),
    loginStart,
    folder,
    updateCheck,
    skipVersion,
    restart,
    chooseBackend,
    setPasswordAndRequireLogin,
  };
}

export type DesktopSettingsActions = Omit<
  ReturnType<typeof useDesktopSettings>,
  'query'
>;
