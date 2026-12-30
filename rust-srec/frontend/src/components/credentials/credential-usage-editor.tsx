import { useId, useState } from 'react';
import { Trans } from '@lingui/react/macro';
import { t } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { KeyRound, Undo2 } from 'lucide-react';
import type {
  CredentialSelection,
  CredentialUsage,
} from '@/api/schemas/credential-profiles';
import {
  CONFIG_DESCRIPTION,
  ConfigFieldLabel,
} from '@/components/config/shared/config-field';
import { Button } from '@/components/ui/button';
import { SwitchCard } from '@/components/ui/switch-card';

const ALL = { extraction: true, media: true, danmu: true };
const CHAT_ONLY = { extraction: false, media: false, danmu: true };

function preset(usage: CredentialUsage | undefined) {
  if (!usage) return 'inherit';
  if (usage.extraction && usage.media && usage.danmu) return 'all';
  if (!usage.extraction && !usage.media && usage.danmu) return 'chat';
  return 'custom';
}

interface UsageProps {
  usage?: CredentialUsage;
  inheritedUsage?: CredentialUsage | null;
  topLevel: boolean;
}

export function UsageSummary({ usage, inheritedUsage, topLevel }: UsageProps) {
  const { i18n } = useLingui();
  const current = usage ?? inheritedUsage;
  if (current === null) return <Trans>Inherited usage unavailable</Trans>;
  if (!current)
    return topLevel ? (
      <Trans>Platform behavior</Trans>
    ) : (
      <Trans>Inherited · Platform behavior</Trans>
    );

  const kind = preset(current);
  const enabled = [
    current.extraction && t(i18n)`live checks and extraction`,
    current.media && t(i18n)`recording and playback`,
    current.danmu && t(i18n)`live chat`,
  ].filter((label): label is string => !!label);
  const summary =
    kind === 'all'
      ? t(i18n)`all operations`
      : kind === 'chat'
        ? t(i18n)`live chat only`
        : enabled.length
          ? new Intl.ListFormat(i18n.locale).format(enabled)
          : t(i18n)`no operations`;
  return usage ? (
    <Trans>Override · {summary}</Trans>
  ) : (
    <Trans>Inherited · Currently {summary}</Trans>
  );
}

export function CredentialUsageEditor({
  selection,
  inheritedUsage,
  topLevel,
  onChange,
}: Omit<UsageProps, 'usage'> & {
  selection: Exclude<CredentialSelection, { mode: 'none' }>;
  onChange: (selection: CredentialSelection) => void;
}) {
  const id = useId();
  const { usage, ...account } = selection;
  const selected = preset(usage);
  const [expanded, setExpanded] = useState(selected === 'custom');
  // A preset is only written on an explicit choice. Opening Custom alone
  // leaves provider-specific behavior intact.
  const draft = usage ?? inheritedUsage ?? ALL;
  const apply = (next?: CredentialUsage) => {
    setExpanded(false);
    onChange(next ? { ...account, usage: next } : account);
  };

  return (
    <div
      role="group"
      aria-labelledby={id}
      className="mt-4 max-w-2xl space-y-2 border-t border-border/50 pt-4"
    >
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
        <ConfigFieldLabel plain icon={KeyRound}>
          <span id={id}>
            <Trans>Credential usage</Trans>
          </span>
        </ConfigFieldLabel>
        <span className={CONFIG_DESCRIPTION} aria-live="polite">
          <UsageSummary
            usage={usage}
            inheritedUsage={inheritedUsage}
            topLevel={topLevel}
          />
        </span>
      </div>
      <p className={CONFIG_DESCRIPTION}>
        <Trans>
          Choose where to use credentials independently of the account
          selection. An override replaces all three settings.
        </Trans>
      </p>
      <div className="flex flex-wrap items-center gap-2">
        <Button
          type="button"
          size="sm"
          variant={selected === 'all' ? 'default' : 'outline'}
          aria-pressed={selected === 'all'}
          onClick={() => apply(ALL)}
        >
          <Trans context="credential usage">All</Trans>
        </Button>
        <Button
          type="button"
          size="sm"
          variant={selected === 'chat' ? 'default' : 'outline'}
          aria-pressed={selected === 'chat'}
          onClick={() => apply(CHAT_ONLY)}
        >
          <Trans>Live chat only</Trans>
        </Button>
        <Button
          type="button"
          size="sm"
          variant={selected === 'custom' ? 'default' : 'outline'}
          aria-expanded={expanded}
          onClick={() => setExpanded(!expanded)}
        >
          <Trans context="credential usage">Custom</Trans>
        </Button>
        {usage && (
          <Button
            type="button"
            size="sm"
            variant="ghost"
            className="text-muted-foreground"
            onClick={() => apply()}
          >
            <Undo2 className="size-3.5" />
            <Trans>Clear usage override</Trans>
          </Button>
        )}
      </div>
      {expanded && (
        <div className="space-y-2 pt-1">
          {(
            [
              [
                'extraction',
                <Trans key="extraction">
                  Live checks and stream extraction
                </Trans>,
              ],
              [
                'media',
                <Trans key="media">Recording and playback requests</Trans>,
              ],
              ['danmu', <Trans key="danmu">Live chat collection</Trans>],
            ] as const
          ).map(([key, label]) => (
            <SwitchCard
              key={key}
              label={label}
              checked={draft[key]}
              onCheckedChange={(checked) => {
                onChange({ ...account, usage: { ...draft, [key]: checked } });
              }}
            />
          ))}
        </div>
      )}
    </div>
  );
}
