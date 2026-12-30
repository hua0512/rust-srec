import { useId, useState } from 'react';
import { Trans } from '@lingui/react/macro';
import { t } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import type {
  CredentialSelection,
  CredentialUsage,
} from '@/api/schemas/credential-profiles';
import { USAGE_ALL } from '@/api/schemas/credential-profiles';
import {
  FormControl,
  FormDescription,
  FormItem,
  FormLabel,
} from '@/components/ui/form';
import {
  SegmentedChoice,
  type SegmentedOption,
} from '@/components/ui/segmented-choice';
import { SETTING_ROW_CLASS, SwitchCard } from '@/components/ui/switch-card';
import { cn } from '@/lib/utils';

const CHAT_ONLY = { extraction: false, media: false, danmu: true };

type Operation = keyof CredentialUsage;
type Choice = 'default' | 'all' | 'chat' | 'custom';

/** What `usage` amounts to on a platform that can only use `platform`. */
function effective(
  usage: CredentialUsage,
  platform: CredentialUsage,
): CredentialUsage {
  return {
    extraction: usage.extraction && platform.extraction,
    media: usage.media && platform.media,
    danmu: usage.danmu && platform.danmu,
  };
}

function isChatOnly(usage: CredentialUsage) {
  return usage.danmu && !usage.extraction && !usage.media;
}

function choiceOf(usage: CredentialUsage | undefined): Choice {
  if (!usage) return 'default';
  if (usage.extraction && usage.media && usage.danmu) return 'all';
  return isChatOnly(usage) ? 'chat' : 'custom';
}

/** Names the operations that really use the account, as the end of a phrase. */
export function usageText(
  usage: CredentialUsage,
  platform: CredentialUsage,
  i18n: ReturnType<typeof useLingui>['i18n'],
): string {
  const { extraction, media, danmu } = effective(usage, platform);
  if (extraction && media && danmu) return t(i18n)`everything`;
  if (!extraction && !media)
    return danmu
      ? t(i18n)`chat only`
      : t(i18n)({ context: 'credential usage', message: 'nothing' });
  if (!danmu && !media) return t(i18n)`live checks only`;
  if (!danmu && !extraction) return t(i18n)`recording only`;
  return new Intl.ListFormat(i18n.locale).format(
    [
      extraction && t(i18n)`live checks`,
      media && t(i18n)`recording`,
      danmu && t(i18n)`chat`,
    ].filter((name): name is string => !!name),
  );
}

/**
 * Chooses what the scope's account is used for, apart from which account that
 * is. Any choice but the first replaces the inherited usage as a whole.
 */
export function CredentialUsageEditor({
  selection,
  inheritedUsage,
  platformUsage,
  topLevel,
  onChange,
}: {
  selection: Exclude<CredentialSelection, { mode: 'none' }>;
  /** Omitted while no parent sets it, null while the parent is unknown. */
  inheritedUsage?: CredentialUsage | null;
  /** What the platform uses an account for by itself, and can at most. */
  platformUsage: CredentialUsage;
  /** The scope has nothing to inherit from, as for a platform. */
  topLevel: boolean;
  onChange: (selection: CredentialSelection) => void;
}) {
  const { i18n } = useLingui();
  const labelId = useId();
  const name = useId();
  const { usage, ...account } = selection;
  // Keeps the switches open when they happen to match another choice.
  const [customizing, setCustomizing] = useState(false);
  const choice = customizing && usage ? 'custom' : choiceOf(usage);
  const fallback =
    inheritedUsage === null ? undefined : (inheritedUsage ?? platformUsage);
  const current = usage ?? fallback;
  const apply = (next?: CredentialUsage) =>
    onChange(next ? { ...account, usage: next } : account);
  const changeChoice = (next: Choice) => {
    setCustomizing(next === 'custom');
    if (next === 'default') apply();
    else if (next === 'all') apply(USAGE_ALL);
    else if (next === 'chat') apply(CHAT_ONLY);
    // Starts from what happens now, so only the switches changed matter.
    else apply(current ?? platformUsage);
  };
  const inherited = fallback && usageText(fallback, platformUsage, i18n);
  const options: SegmentedOption<Choice>[] = [
    {
      value: 'default',
      label: topLevel ? <Trans>Default</Trans> : <Trans>Inherit</Trans>,
    },
    { value: 'all', label: <Trans>Everything</Trans> },
    // Still shown where it is set, so the row always has a choice marked.
    ...(platformUsage.danmu || choice === 'chat'
      ? [{ value: 'chat' as const, label: <Trans>Chat only</Trans> }]
      : []),
    { value: 'custom', label: <Trans>Custom</Trans> },
  ];
  const operations: {
    operation: Operation;
    label: string;
    description: string;
  }[] = [
    {
      operation: 'extraction',
      label: t(i18n)`Live checks`,
      description: t(
        i18n,
      )`Check whether the streamer is live and find the stream. Some streams and qualities need a login.`,
    },
    {
      operation: 'media',
      label: t(i18n)`Recording and playback`,
      description: t(i18n)`Download the video and play it in the browser.`,
    },
    {
      operation: 'danmu',
      label: t(i18n)({ context: 'credential usage', message: 'Chat' }),
      description: t(
        i18n,
      )`Collect chat. Some platforms send gifts only to signed-in viewers.`,
    },
  ];

  return (
    <div className="mt-4 max-w-2xl space-y-3">
      <FormItem className={cn(SETTING_ROW_CLASS, 'flex-wrap gap-y-3')}>
        <div className="min-w-0 grow basis-48 space-y-1">
          <FormLabel id={labelId}>
            <Trans>Use the account for</Trans>
          </FormLabel>
          <FormDescription className="text-xs leading-relaxed">
            {current && isChatOnly(effective(current, platformUsage)) ? (
              <Trans>
                Live checks and recording stay signed out. If the account cannot
                be used, the video still records.
              </Trans>
            ) : !inherited ? (
              <Trans>What the selected account signs in for.</Trans>
            ) : topLevel ? (
              <Trans>Default: {inherited}</Trans>
            ) : (
              <Trans>Inherited: {inherited}</Trans>
            )}
          </FormDescription>
        </div>
        <FormControl>
          <SegmentedChoice
            name={name}
            aria-labelledby={labelId}
            value={choice}
            options={options}
            onChange={changeChoice}
          />
        </FormControl>
      </FormItem>
      {choice === 'custom' &&
        usage &&
        operations.map(({ operation, label, description }) => {
          const usable = platformUsage[operation];
          return (
            <SwitchCard
              key={operation}
              label={label}
              description={
                usable ? (
                  description
                ) : (
                  <Trans>Never uses an account on this platform.</Trans>
                )
              }
              checked={usable && usage[operation]}
              disabled={!usable}
              onCheckedChange={(checked) => {
                setCustomizing(true);
                apply({ ...usage, [operation]: checked });
              }}
            />
          );
        })}
    </div>
  );
}
