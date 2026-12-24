import { memo } from 'react';
import { SettingsCard } from '../settings-card';
import {
  FormControl,
  FormField,
  FormItem,
  FormMessage,
} from '@/components/ui/form';
import { Input } from '@/components/ui/input';
import { Separator } from '@/components/ui/separator';
import { InputWithUnit } from '@/components/ui/input-with-unit';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import {
  Activity,
  Database,
  Globe,
  Network,
  ShieldAlert,
  Timer,
} from 'lucide-react';
import { IconInput } from '@/components/ui/icon-input';
import { useQuery } from '@tanstack/react-query';
import { useWatch } from 'react-hook-form';
import { ProxyRouteField, isFfmpegEngine } from '../shared/proxy-route-picker';
import { FlagFormField } from '@/components/ui/flag-form-field';
import {
  CONFIG_DESCRIPTION,
  CONFIG_INPUT,
  ConfigFieldLabel,
  ConfigSectionHeading,
  FieldInfo,
} from '@/components/config/shared/config-field';
import { enginesQueryOptions } from '@/api/engines';

export const NetworkSystemCard = memo(() => {
  const { i18n } = useLingui();
  const allowPrivateTargetsLabel = i18n._(
    msg`Allow private stream proxy targets`,
  );
  const { data: engines } = useQuery(enginesQueryOptions);
  const defaultEngine = useWatch({ name: 'default_download_engine' }) as
    | string
    | undefined;

  return (
    <SettingsCard
      title={<Trans>Network & System</Trans>}
      description={<Trans>Monitoring intervals and the default proxy.</Trans>}
      icon={Network}
      iconColor="text-purple-500"
      iconBgColor="bg-purple-500/10"
    >
      <div className="space-y-6">
        <section className="space-y-4">
          <ConfigSectionHeading icon={Activity}>
            <Trans>Monitoring</Trans>
          </ConfigSectionHeading>

          {/* Three fields, so a three-up grid — a two-up left the last one beside an empty cell. */}
          <div className="grid grid-cols-1 gap-5 @md:grid-cols-2 @2xl:grid-cols-3">
            <FormField
              name="streamer_check_delay_ms"
              render={({ field }) => (
                <FormItem className="space-y-2">
                  <ConfigFieldLabel>
                    <Trans>Streamer Check</Trans>
                    <FieldInfo
                      icon={<Activity className="h-4 w-4" />}
                      title={<Trans>Streamer Check</Trans>}
                    >
                      <Trans>
                        Interval between checks to see if a streamer is
                        currently live. Slower intervals reduce API usage but
                        might delay recording starts.
                      </Trans>
                    </FieldInfo>
                  </ConfigFieldLabel>
                  <FormControl>
                    <InputWithUnit
                      unitType="duration"
                      value={(field.value ?? 0) / 1000}
                      onChange={(val) =>
                        field.onChange(
                          val !== null ? Math.round(val * 1000) : 0,
                        )
                      }
                      placeholder="0"
                    />
                  </FormControl>
                  <FormMessage />
                </FormItem>
              )}
            />

            <FormField
              name="offline_check_delay_ms"
              render={({ field }) => (
                <FormItem className="space-y-2">
                  <ConfigFieldLabel>
                    <Trans>Offline Check</Trans>
                    <FieldInfo
                      icon={<Timer className="h-4 w-4" />}
                      title={<Trans>Offline Check</Trans>}
                      theme="orange"
                    >
                      <Trans>
                        Delay between the re-checks used to confirm a streamer
                        has really gone offline.
                      </Trans>
                    </FieldInfo>
                  </ConfigFieldLabel>
                  <FormControl>
                    <InputWithUnit
                      unitType="duration"
                      value={(field.value ?? 0) / 1000}
                      onChange={(val) =>
                        field.onChange(
                          val !== null ? Math.round(val * 1000) : 0,
                        )
                      }
                      placeholder="0"
                    />
                  </FormControl>
                  <FormMessage />
                </FormItem>
              )}
            />

            <FormField
              name="offline_check_count"
              render={({ field }) => (
                <FormItem className="space-y-2">
                  <ConfigFieldLabel>
                    <Trans>Offline Detection Count</Trans>
                    <FieldInfo
                      icon={<Database className="h-4 w-4" />}
                      title={<Trans>Offline Detection</Trans>}
                      theme="slate"
                    >
                      <Trans>
                        Number of consecutive offline signals required to
                        confirm a streamer has gone offline. A recording that
                        ends cleanly counts as the first, and each later offline
                        check adds one. Higher values prevent "fake" offline
                        detection.
                      </Trans>
                    </FieldInfo>
                  </ConfigFieldLabel>
                  <FormControl>
                    <Input
                      className={CONFIG_INPUT}
                      type="number"
                      {...field}
                      onChange={(e) => field.onChange(Number(e.target.value))}
                    />
                  </FormControl>
                  <FormMessage />
                </FormItem>
              )}
            />
          </div>
        </section>

        <Separator />

        <section className="space-y-4">
          <ConfigSectionHeading icon={Network} accent="sky">
            <Trans>Proxy</Trans>
          </ConfigSectionHeading>

          <ProxyRouteField
            name="proxy_route"
            ffmpeg={isFfmpegEngine(defaultEngine, engines)}
            label={<Trans>Default proxy</Trans>}
          />
          <p className={CONFIG_DESCRIPTION}>
            <Trans>
              Used wherever a platform, template, streamer or account does not
              choose its own.
            </Trans>
          </p>

          <FlagFormField
            fieldName="stream_proxy_allow_private_targets"
            title={<Trans>Allow Private Stream Proxy Targets</Trans>}
            ariaLabel={allowPrivateTargetsLabel}
            description={
              <Trans>
                Let the player proxy sources on private or local networks.
              </Trans>
            }
            info={
              <FieldInfo
                icon={<ShieldAlert className="h-4 w-4" />}
                title={<Trans>Private Network Access</Trans>}
                theme="amber"
              >
                <Trans>
                  Covers LAN restreamers, cameras and tailnet addresses. Leave
                  this off unless you stream from local sources: it re-opens
                  requests to internal addresses for any signed-in user.
                </Trans>
              </FieldInfo>
            }
          />
        </section>

        <Separator />

        <section className="space-y-4">
          <ConfigSectionHeading icon={Globe} accent="emerald">
            <Trans>External Access</Trans>
          </ConfigSectionHeading>

          <FormField
            name="public_url"
            render={({ field }) => (
              <FormItem className="space-y-2">
                <ConfigFieldLabel>
                  <Trans>Public Web URL</Trans>
                  <FieldInfo
                    icon={<Globe className="h-4 w-4" />}
                    title={<Trans>Public Web URL</Trans>}
                  >
                    <Trans>
                      Used by Telegram buttons, Discord embeds, and Email
                      notifications to link directly to recordings, jobs, and
                      settings. Leave blank to fall back to
                      RUST_SREC_PUBLIC_URL. Telegram inline buttons require a
                      domain or non-loopback address.
                    </Trans>
                  </FieldInfo>
                </ConfigFieldLabel>
                <FormControl>
                  <IconInput
                    icon={Globe}
                    placeholder="https://srec.example.com"
                    className={CONFIG_INPUT}
                    {...field}
                    value={field.value ?? ''}
                  />
                </FormControl>
                <p className={CONFIG_DESCRIPTION}>
                  <Trans>Base URL where you reach this rust-srec Web UI.</Trans>
                </p>
                <FormMessage />
              </FormItem>
            )}
          />
        </section>
      </div>
    </SettingsCard>
  );
});

NetworkSystemCard.displayName = 'NetworkSystemCard';
