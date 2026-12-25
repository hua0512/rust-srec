import { useId, useState, type ReactNode } from 'react';
import { Link } from '@tanstack/react-router';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import {
  BellRing,
  Check,
  Clapperboard,
  FileText,
  Link2,
  Lock,
  MemoryStick,
  Moon,
  ShieldQuestionMark,
  type LucideIcon,
} from 'lucide-react';
import { toast } from 'sonner';

import { Button } from '@/components/ui/button';
import { Switch } from '@/components/ui/switch';
import { useDesktopTools } from '@/desktop/desktop-queries';
import {
  missingToolPath,
  openDesktopSystemFolder,
  shortToolVersion,
  type DesktopSettingsSnapshot,
  type DesktopToolStatus,
} from '@/desktop/desktop-settings';
import { isMac } from '@/desktop/platform';
import type { DesktopSettingsActions } from '@/hooks/use-desktop-settings';
import { errorMessage } from '@/lib/api-error';

import { DesktopList, DesktopRow } from './desktop-card';
import { StatePill, type Tone } from './icon-tile';
import { SetDesktopPasswordDialog } from './set-desktop-password-dialog';
import { VersionRow } from './version';

interface PreferenceProps {
  snapshot: DesktopSettingsSnapshot;
  actions: DesktopSettingsActions;
}

/** What Rust-Srec does by itself, and what it asks for first. */
export function BehaviorList({ snapshot, actions }: PreferenceProps) {
  const { change, isChanging } = actions;
  const [settingPassword, setSettingPassword] = useState(false);
  return (
    <DesktopList>
      {/* These guard what this computer records and who may open it. */}
      {snapshot.activeBackendMode === 'local' ? (
        <>
          <SwitchRow
            icon={Moon}
            tone="amber"
            title={<Trans>Stay awake while recording</Trans>}
            description={<Trans>The screen can still turn off</Trans>}
            checked={snapshot.preventSleepWhileRecording}
            disabled={isChanging('preventSleepWhileRecording')}
            onChange={(preventSleepWhileRecording) =>
              change({ preventSleepWhileRecording })
            }
          />
          <SwitchRow
            icon={ShieldQuestionMark}
            tone="red"
            title={<Trans>Ask before quitting</Trans>}
            description={<Trans>Only while something records</Trans>}
            checked={snapshot.confirmExitWhileRecording}
            disabled={isChanging('confirmExitWhileRecording')}
            onChange={(confirmExitWhileRecording) =>
              change({ confirmExitWhileRecording })
            }
          />
          <SwitchRow
            icon={Lock}
            tone="blue"
            title={<Trans>Ask for the password</Trans>}
            description={<Trans>Each time the app opens</Trans>}
            checked={snapshot.requireLogin}
            disabled={isChanging('requireLogin')}
            onChange={(requireLogin) => {
              // The shell refuses while the account still has its initial
              // password.
              if (requireLogin && snapshot.passwordSetupRequired) {
                setSettingPassword(true);
              } else {
                change({ requireLogin });
              }
            }}
          />
          <SetDesktopPasswordDialog
            open={settingPassword}
            onOpenChange={setSettingPassword}
            username={snapshot.localUsername}
            onSubmit={actions.setPasswordAndRequireLogin}
          />
        </>
      ) : (
        <VersionRow snapshot={snapshot} check={actions.updateCheck} />
      )}
      <SwitchRow
        icon={MemoryStick}
        tone="primary"
        title={
          isMac() ? (
            <Trans>Save memory in the menu bar</Trans>
          ) : (
            <Trans>Save memory in the tray</Trans>
          )
        }
        description={
          <Trans>
            Unloads the hidden window after 5 minutes; recording goes on
          </Trans>
        }
        checked={snapshot.hibernateInTray}
        disabled={isChanging('hibernateInTray')}
        onChange={(hibernateInTray) => change({ hibernateInTray })}
      />
      <SwitchRow
        icon={BellRing}
        tone="green"
        title={<Trans>Look for updates</Trans>}
        description={<Trans>Tells you, but installs nothing by itself</Trans>}
        checked={snapshot.checkUpdatesOnStartup}
        disabled={isChanging('checkUpdatesOnStartup')}
        onChange={(checkUpdatesOnStartup) => change({ checkUpdatesOnStartup })}
      />
    </DesktopList>
  );
}

function SwitchRow({
  checked,
  disabled,
  onChange,
  ...row
}: {
  icon: LucideIcon;
  tone: Tone;
  title: ReactNode;
  description: ReactNode;
  checked: boolean;
  disabled: boolean;
  onChange: (checked: boolean) => void;
}) {
  const id = useId();
  return (
    <DesktopRow {...row} titleFor={id} descriptionId={`${id}-description`}>
      <Switch
        id={id}
        aria-describedby={`${id}-description`}
        checked={checked}
        disabled={disabled}
        onCheckedChange={onChange}
      />
    </DesktopRow>
  );
}

/** The programs Rust-Srec starts, and its own files. */
export function FilesList({ local }: { local: boolean }) {
  const { i18n } = useLingui();
  const open = (location: 'data' | 'logs') =>
    void openDesktopSystemFolder(location).catch((error: unknown) =>
      toast.error(errorMessage(error, i18n._(msg`Failed to open folder`))),
    );
  return (
    <DesktopList>
      {local && <ToolRows />}
      <DesktopRow
        icon={FileText}
        tone="primary"
        title={<Trans>App data and logs</Trans>}
        description={<Trans>For backups and bug reports</Trans>}
      >
        <Button
          variant="outline"
          size="sm"
          aria-label={i18n._(msg`Open the data folder`)}
          onClick={() => open('data')}
        >
          <Trans>Data</Trans>
        </Button>
        <Button
          variant="outline"
          size="sm"
          aria-label={i18n._(msg`Open the logs folder`)}
          onClick={() => open('logs')}
        >
          <Trans>Logs</Trans>
        </Button>
      </DesktopRow>
    </DesktopList>
  );
}

function ToolRows() {
  const { i18n } = useLingui();
  const { data: tools, error, isPending } = useDesktopTools();
  if (isPending || error) {
    return (
      <DesktopRow
        icon={Clapperboard}
        tone="green"
        title={<Trans>FFmpeg and Streamlink</Trans>}
        description={
          error ? (
            <span role="alert" className="text-destructive">
              {errorMessage(
                error,
                i18n._(msg`Unable to inspect local tool binaries.`),
              )}
            </span>
          ) : (
            <Trans>Checking installed tools…</Trans>
          )
        }
      />
    );
  }
  return tools
    .filter(
      // It comes with FFmpeg, so it is worth a row only when it does not work.
      (tool) => tool.id !== 'ffprobe' || tool.status !== 'available',
    )
    .map((tool) => <ToolRow key={tool.id} tool={tool} />);
}

function ToolRow({ tool }: { tool: DesktopToolStatus }) {
  const version = shortToolVersion(tool);
  const optional = tool.id === 'streamlink';
  const missingPath = missingToolPath(tool);
  let description: ReactNode;
  if (tool.status === 'error' || tool.status === 'outdated') {
    description = tool.detail;
  } else if (missingPath) {
    description = <Trans>Not found at {missingPath}</Trans>;
  } else if (optional) {
    description = version ? (
      <Trans>{version}, for engines that record with it</Trans>
    ) : (
      <Trans>Only needed if you record with it</Trans>
    );
  } else {
    description = version ? (
      <Trans>{version}, used for conversion and thumbnails</Trans>
    ) : (
      <Trans>Needed for conversion and thumbnails</Trans>
    );
  }
  return (
    <DesktopRow
      icon={optional ? Link2 : Clapperboard}
      tone={tool.status === 'available' ? 'green' : 'amber'}
      title={tool.name}
      description={description}
    >
      {tool.status === 'available' ? (
        <StatePill tone="green" icon={Check}>
          <Trans>Ready</Trans>
        </StatePill>
      ) : (
        <Button asChild variant="outline" size="sm">
          <Link to="/config/engines">
            <Trans>Set up</Trans>
          </Link>
        </Button>
      )}
    </DesktopRow>
  );
}
