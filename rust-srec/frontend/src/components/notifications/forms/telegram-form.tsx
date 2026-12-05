import { useEffect, useState } from 'react';
import {
  FormControl,
  FormDescription,
  FormField,
  FormItem,
  FormMessage,
} from '@/components/ui/form';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import {
  BellOff,
  ChevronDown,
  ChevronRight,
  Hash,
  KeyRound,
  LayoutTemplate,
  MessageSquareMore,
} from 'lucide-react';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { useFormContext, useWatch } from 'react-hook-form';
import { IconInput } from '@/components/ui/icon-input';
import { SwitchCard } from '@/components/ui/switch-card';
import {
  ChannelEnabledField,
  MinPriorityField,
  ChannelLocaleField,
} from './channel-delivery-fields';
import {
  CONFIG_DESCRIPTION,
  CONFIG_INPUT,
  CONFIG_SELECT_CONTENT,
  CONFIG_SELECT_TRIGGER,
  ConfigFieldLabel,
} from '@/components/config/shared/config-field';
import {
  PRIORITY_CRITICAL,
  PRIORITY_HIGH,
  PRIORITY_NORMAL,
} from '@/lib/priority';

const TOPIC_INPUT_PLACEHOLDER = '12345';

export function TelegramForm() {
  const { i18n } = useLingui();
  const form = useFormContext();
  const threadId = useWatch({
    control: form.control,
    name: 'settings.message_thread_id',
  });
  const topicRoutes = useWatch({
    control: form.control,
    name: 'settings.topic_routes',
  }) as
    | {
        stream?: unknown;
        download?: unknown;
        pipeline?: unknown;
        system?: unknown;
      }
    | undefined;

  const topicValues = [
    threadId,
    topicRoutes?.stream,
    topicRoutes?.download,
    topicRoutes?.pipeline,
    topicRoutes?.system,
  ];
  const activeTopicCount = topicValues.filter(
    (v) => v !== undefined && v !== null && String(v).trim() !== '',
  ).length;
  const topicSignature = topicValues
    .map((v) => (v == null ? '' : String(v)))
    .join('|');

  const settingsErrors = (
    form.formState.errors as { settings?: Record<string, unknown> }
  ).settings;
  const hasTopicErrors = Boolean(
    settingsErrors?.message_thread_id || settingsErrors?.topic_routes,
  );
  const submitCount = form.formState.submitCount;
  const isDirty = form.formState.isDirty;

  const [topicsOpen, setTopicsOpen] = useState(() => activeTopicCount > 0);

  // Re-expand whenever validation fails on any topic field (including repeated submit attempts).
  useEffect(() => {
    if (hasTopicErrors) {
      setTopicsOpen(true);
    }
  }, [hasTopicErrors, submitCount]);

  // Expand automatically when a pristine existing channel with saved topic IDs loads into the form.
  useEffect(() => {
    if (!isDirty && activeTopicCount > 0) {
      setTopicsOpen(true);
    }
  }, [isDirty, activeTopicCount, topicSignature]);

  return (
    <div className="space-y-4">
      <FormField
        control={form.control}
        name="settings.bot_token"
        render={({ field }) => (
          <FormItem className="space-y-2">
            <ConfigFieldLabel>
              <Trans>Bot Token</Trans>
            </ConfigFieldLabel>
            <FormControl>
              <IconInput
                icon={KeyRound}
                type="password"
                autoComplete="new-password"
                placeholder="123456:ABC-DEF..."
                className={CONFIG_INPUT}
                {...field}
              />
            </FormControl>
            <FormMessage />
          </FormItem>
        )}
      />
      <FormField
        control={form.control}
        name="settings.chat_id"
        render={({ field }) => (
          <FormItem className="space-y-2">
            <ConfigFieldLabel>
              <Trans>Chat ID</Trans>
            </ConfigFieldLabel>
            <FormControl>
              <IconInput
                icon={Hash}
                placeholder="-1001234567890"
                className={CONFIG_INPUT}
                {...field}
              />
            </FormControl>
            <FormMessage />
          </FormItem>
        )}
      />

      <div className="grid items-start gap-4 pt-1 sm:grid-cols-2">
        <FormField
          control={form.control}
          name="settings.style"
          render={({ field }) => (
            <FormItem className="space-y-2">
              <ConfigFieldLabel>
                <LayoutTemplate className="h-3.5 w-3.5 text-muted-foreground" />
                <Trans>Message style</Trans>
              </ConfigFieldLabel>
              <Select
                onValueChange={(value) => {
                  field.onChange(value);
                  form.setValue(
                    'settings.parse_mode',
                    value === 'plain' ? '' : 'HTML',
                    { shouldDirty: true },
                  );
                }}
                value={field.value ?? 'card'}
              >
                <FormControl>
                  <SelectTrigger className={CONFIG_SELECT_TRIGGER}>
                    <SelectValue
                      placeholder={i18n._(msg`Select message style`)}
                    />
                  </SelectTrigger>
                </FormControl>
                <SelectContent className={CONFIG_SELECT_CONTENT}>
                  <SelectItem value="card">
                    <Trans>Card (rich layout)</Trans>
                  </SelectItem>
                  <SelectItem value="compact">
                    <Trans>Compact</Trans>
                  </SelectItem>
                  <SelectItem value="plain">
                    <Trans>Plain text</Trans>
                  </SelectItem>
                </SelectContent>
              </Select>
              <FormDescription className={CONFIG_DESCRIPTION}>
                <Trans>
                  Formatted styles use Telegram entities so titles stay literal.
                </Trans>
              </FormDescription>
              <FormMessage />
            </FormItem>
          )}
        />
        <MinPriorityField />
      </div>

      <div className="grid items-start gap-4 sm:grid-cols-2">
        <FormField
          control={form.control}
          name="settings.silent_below_priority"
          render={({ field }) => (
            <FormItem className="space-y-2">
              <ConfigFieldLabel>
                <BellOff className="h-3.5 w-3.5 text-muted-foreground" />
                <Trans>Silent delivery</Trans>
              </ConfigFieldLabel>
              <Select
                onValueChange={(val) =>
                  field.onChange(val === 'none' ? 'none' : Number(val))
                }
                value={
                  field.value === 'none' || field.value === null
                    ? 'none'
                    : String(field.value ?? PRIORITY_NORMAL)
                }
              >
                <FormControl>
                  <SelectTrigger className={CONFIG_SELECT_TRIGGER}>
                    <SelectValue />
                  </SelectTrigger>
                </FormControl>
                <SelectContent className={CONFIG_SELECT_CONTENT}>
                  <SelectItem value="none">
                    <Trans>Never silent (always alert)</Trans>
                  </SelectItem>
                  <SelectItem value={String(PRIORITY_NORMAL)}>
                    <Trans>Silence Low priority</Trans>
                  </SelectItem>
                  <SelectItem value={String(PRIORITY_HIGH)}>
                    <Trans>Silence Low &amp; Normal</Trans>
                  </SelectItem>
                  <SelectItem value={String(PRIORITY_CRITICAL)}>
                    <Trans>Only alert on Critical</Trans>
                  </SelectItem>
                </SelectContent>
              </Select>
              <FormDescription className={CONFIG_DESCRIPTION}>
                <Trans>
                  Deliver quieter events without sound or vibration.
                </Trans>
              </FormDescription>
              <FormMessage />
            </FormItem>
          )}
        />
        <ChannelLocaleField />
      </div>

      <div className="grid gap-3 pt-1 sm:grid-cols-2">
        <FormField
          control={form.control}
          name="settings.session_live_card"
          render={({ field }) => (
            <SwitchCard
              label={<Trans>Live session card</Trans>}
              description={
                <Trans>
                  Edit one message per stream session as recording progresses.
                </Trans>
              }
              checked={field.value ?? true}
              onCheckedChange={field.onChange}
            />
          )}
        />
        <FormField
          control={form.control}
          name="settings.send_cover_photo"
          render={({ field }) => (
            <SwitchCard
              label={<Trans>Live cover photo</Trans>}
              description={
                <Trans>
                  Attach stream cover art on live alerts, with text fallback.
                </Trans>
              }
              checked={field.value ?? true}
              onCheckedChange={field.onChange}
            />
          )}
        />
        <FormField
          control={form.control}
          name="settings.show_action_buttons"
          render={({ field }) => (
            <SwitchCard
              label={<Trans>Action buttons</Trans>}
              description={
                <Trans>
                  Add stream room and Web UI quick-open links below cards.
                </Trans>
              }
              checked={field.value ?? true}
              onCheckedChange={field.onChange}
            />
          )}
        />
        <FormField
          control={form.control}
          name="settings.disable_link_preview"
          render={({ field }) => (
            <SwitchCard
              label={<Trans>Disable link previews</Trans>}
              description={
                <Trans>
                  Hide web page preview cards in text notifications.
                </Trans>
              }
              checked={field.value ?? true}
              onCheckedChange={field.onChange}
            />
          )}
        />
      </div>

      {/* Collapsible Forum Topic Routing */}
      <div className="rounded-xl border bg-muted/20">
        <button
          type="button"
          aria-expanded={topicsOpen}
          onClick={() => setTopicsOpen((open) => !open)}
          className="flex w-full items-center justify-between px-4 py-3 text-left text-sm font-medium transition-colors hover:bg-muted/40"
        >
          <span className="flex items-center gap-2">
            <MessageSquareMore className="h-4 w-4 text-muted-foreground" />
            <Trans>Forum topic routing (optional)</Trans>
            {activeTopicCount > 0 && (
              <span className="rounded-full bg-primary/15 px-2 py-0.5 text-[11px] font-medium text-primary">
                {activeTopicCount}
              </span>
            )}
          </span>
          {topicsOpen ? (
            <ChevronDown className="h-4 w-4 text-muted-foreground" />
          ) : (
            <ChevronRight className="h-4 w-4 text-muted-foreground" />
          )}
        </button>

        <div hidden={!topicsOpen} className="space-y-4 border-t px-4 py-4">
          <FormField
            control={form.control}
            name="settings.message_thread_id"
            render={({ field }) => (
              <FormItem className="space-y-1.5">
                <ConfigFieldLabel>
                  <Trans>Default topic ID</Trans>
                </ConfigFieldLabel>
                <FormControl>
                  <IconInput
                    icon={Hash}
                    inputMode="numeric"
                    placeholder={TOPIC_INPUT_PLACEHOLDER}
                    className={CONFIG_INPUT}
                    value={field.value ?? ''}
                    onChange={(e) => field.onChange(e.target.value)}
                  />
                </FormControl>
                <FormDescription className={CONFIG_DESCRIPTION}>
                  <Trans>
                    Fallback topic thread ID in a Telegram Forum supergroup.
                  </Trans>
                </FormDescription>
                <FormMessage />
              </FormItem>
            )}
          />

          <div className="grid gap-3 sm:grid-cols-2">
            <TopicRouteInput
              name="settings.topic_routes.stream"
              label={<Trans>Stream topic ID</Trans>}
            />
            <TopicRouteInput
              name="settings.topic_routes.download"
              label={<Trans>Recording topic ID</Trans>}
            />
            <TopicRouteInput
              name="settings.topic_routes.pipeline"
              label={<Trans>Pipeline topic ID</Trans>}
            />
            <TopicRouteInput
              name="settings.topic_routes.system"
              label={<Trans>System &amp; alerts topic ID</Trans>}
            />
          </div>
        </div>
      </div>

      <ChannelEnabledField />
    </div>
  );
}

function TopicRouteInput({
  name,
  label,
}: {
  name: string;
  label: React.ReactNode;
}) {
  const form = useFormContext();
  return (
    <FormField
      control={form.control}
      name={name}
      render={({ field }) => (
        <FormItem className="space-y-1.5">
          <ConfigFieldLabel>{label}</ConfigFieldLabel>
          <FormControl>
            <IconInput
              icon={Hash}
              inputMode="numeric"
              placeholder={TOPIC_INPUT_PLACEHOLDER}
              className={CONFIG_INPUT}
              value={field.value ?? ''}
              onChange={(e) => field.onChange(e.target.value)}
            />
          </FormControl>
          <FormMessage />
        </FormItem>
      )}
    />
  );
}
