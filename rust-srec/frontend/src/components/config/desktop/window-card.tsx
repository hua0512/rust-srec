import { useId, type ReactNode } from 'react';
import { Trans } from '@lingui/react/macro';

import type {
  DesktopSettingsSnapshot,
  LoginStart,
} from '@/desktop/desktop-settings';
import { isMac } from '@/desktop/platform';
import { PictureChoice, WindowPicture } from '@/desktop/window-picture';
import type { DesktopSettingsActions } from '@/hooks/use-desktop-settings';

import { DesktopCard } from './desktop-card';

/** What happens at sign-in and to the window, as pictures. */
export function WindowCard({
  snapshot,
  actions: { change, isChanging, loginStart },
}: {
  snapshot: DesktopSettingsSnapshot;
  actions: DesktopSettingsActions;
}) {
  const mac = isMac();
  const tray = mac ? (
    <Trans>To the menu bar</Trans>
  ) : (
    <Trans>To the tray</Trans>
  );
  const remote = snapshot.activeBackendMode === 'remote';
  return (
    <DesktopCard className="grid gap-x-8 gap-y-6 p-5 @3xl:grid-cols-[3fr_2fr_2fr]">
      <Choices<LoginStart>
        legend={<Trans>When I sign in</Trans>}
        value={snapshot.loginStart}
        disabled={loginStart.isPending}
        onChoose={(start) => loginStart.mutate(start)}
        choices={[
          {
            value: 'nothing',
            picture: <WindowPicture />,
            label: <Trans>Do nothing</Trans>,
          },
          {
            value: 'tray',
            picture: <WindowPicture tray />,
            label: mac ? (
              <Trans>Start in the menu bar</Trans>
            ) : (
              <Trans>Start in the tray</Trans>
            ),
          },
          {
            value: 'window',
            picture: <WindowPicture window="open" tray />,
            label: <Trans>Open the window</Trans>,
          },
        ]}
      />
      <Choices
        legend={<Trans>When I close the window</Trans>}
        value={snapshot.closeToTray}
        disabled={isChanging('closeToTray')}
        onChoose={(closeToTray) => change({ closeToTray })}
        choices={[
          {
            value: true,
            picture: <WindowPicture window="leaving" tray />,
            label: remote ? (
              <Trans>Keep it open</Trans>
            ) : (
              <Trans>Keep recording</Trans>
            ),
          },
          {
            value: false,
            picture: <WindowPicture />,
            label: <Trans>Quit</Trans>,
          },
        ]}
      />
      <Choices
        legend={<Trans>When I minimize</Trans>}
        value={snapshot.minimizeToTray}
        disabled={isChanging('minimizeToTray')}
        onChoose={(minimizeToTray) => change({ minimizeToTray })}
        choices={[
          {
            value: false,
            picture: <WindowPicture window="leaving" taskbar />,
            label: mac ? (
              <Trans>To the Dock</Trans>
            ) : (
              <Trans>To the taskbar</Trans>
            ),
          },
          {
            value: true,
            picture: <WindowPicture window="leaving" tray />,
            label: tray,
          },
        ]}
      />
    </DesktopCard>
  );
}

function Choices<T extends string | boolean>({
  legend,
  value,
  disabled,
  onChoose,
  choices,
}: {
  legend: ReactNode;
  value: T;
  disabled: boolean;
  onChoose: (value: T) => void;
  choices: { value: T; picture: ReactNode; label: ReactNode }[];
}) {
  const name = useId();
  return (
    <fieldset className="min-w-0">
      <legend className="mb-3 text-sm font-semibold">{legend}</legend>
      <div className="flex gap-3">
        {choices.map((choice) => (
          <PictureChoice
            key={String(choice.value)}
            name={name}
            checked={choice.value === value}
            disabled={disabled}
            onChoose={() => onChoose(choice.value)}
            picture={choice.picture}
            className="max-w-34 flex-1"
          >
            <span className="mt-2 block text-center text-[0.8rem] leading-tight">
              {choice.label}
            </span>
          </PictureChoice>
        ))}
      </div>
    </fieldset>
  );
}
