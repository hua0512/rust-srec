import { useCallback, useEffect, useMemo, useState } from 'react';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import { toast } from 'sonner';
import { useForm } from 'react-hook-form';
import { zodResolver } from '@hookform/resolvers/zod';
import { z } from 'zod';
import { errorMessage } from '@/lib/api-error';
import { normalizeStreamerUrl } from '@/lib/url';
import {
  CreateStreamerSchema,
  StreamerFormSchema,
  StreamerFormValues,
} from '@/api/schemas';
import { parseUrlMetadata, getStreamer } from '@/server/functions';
import { INHERIT_ROUTE } from '@/api/schemas/proxies';
import { danmuStatisticsFormValue } from '@/components/config/shared/danmu-statistics-value';
import { platformOptionsFormValue } from '@/components/config/platforms/platform-options-value';
import { getPlatformFromUrl } from '@/lib/platform';

type Streamer = NonNullable<Awaited<ReturnType<typeof getStreamer>>>;

/**
 * Payload accepted by both endpoints.
 *
 * Shaped for create (name and url present, which validation guarantees); update takes the same
 * object because `UpdateStreamerSchema` is the partial of this one.
 */
export type StreamerPayload = z.infer<typeof CreateStreamerSchema>;

interface UseStreamerFormOptions {
  /**
   * The streamer being edited. Omitted in create mode, where the form starts from defaults.
   * Changes to this object reset the form, so a background refetch does not strand stale values.
   */
  streamer?: Streamer;
}

/**
 * The form contract shared by the create wizard and the edit page.
 *
 * Both flows bind the same `StreamerFormSchema`, parse `streamer_specific_config` the same way,
 * autofill the name from the same endpoint, and send the same payload shape. Keeping that in one
 * place is what stops the two screens from drifting apart.
 */
export function useStreamerForm({ streamer }: UseStreamerFormOptions = {}) {
  const { i18n } = useLingui();
  const [isAutofilling, setIsAutofilling] = useState(false);

  // The API may hand back `streamer_specific_config` as a JSON string or an object depending on
  // the code path; the form always works with an object.
  const specificConfig = useMemo(() => {
    const raw = streamer?.streamer_specific_config;
    const config = (typeof raw === 'string' ? JSON.parse(raw) : raw) ?? {};
    const platformName = streamer?.url
      ? getPlatformFromUrl(streamer.url)
      : undefined;
    return {
      ...config,
      danmu_statistics: danmuStatisticsFormValue(config.danmu_statistics),
      platform_extras: platformOptionsFormValue(
        platformName,
        config.platform_extras,
      ),
      // The response leaves out a route that inherits; seeding it keeps the
      // form clean until the route is changed.
      proxy_route: config.proxy_route ?? INHERIT_ROUTE,
    };
  }, [streamer?.streamer_specific_config, streamer?.url]);

  const defaultValues = useMemo<StreamerFormValues>(
    () => ({
      name: streamer?.name ?? '',
      url: streamer?.url ?? '',
      enabled: streamer?.enabled ?? true,
      priority: streamer?.priority ?? 'NORMAL',
      template_id: streamer?.template_id ?? null,
      streamer_specific_config: specificConfig,
    }),
    [streamer, specificConfig],
  );

  const form = useForm<StreamerFormValues>({
    resolver: zodResolver(StreamerFormSchema),
    defaultValues,
    // Validate as the user types so the wizard can gate its Next button, but re-validate on blur
    // afterwards so a half-typed URL doesn't flash an error on every keystroke.
    mode: 'onChange',
    reValidateMode: 'onBlur',
  });

  const { reset } = form;

  useEffect(() => {
    if (streamer) reset(defaultValues);
  }, [streamer, defaultValues, reset]);

  /** Normalize the URL in place (trimming and prepending https:// when needed) and validate it. */
  const trimAndValidateUrl = useCallback(async (): Promise<string | null> => {
    const raw = form.getValues('url');
    if (!raw?.trim()) return null;
    const url = normalizeStreamerUrl(raw);
    if (url !== raw) {
      form.setValue('url', url, { shouldDirty: true });
    }
    return (await form.trigger('url')) ? url : null;
  }, [form]);

  const handleAutofillName = useCallback(async () => {
    const url = await trimAndValidateUrl();
    if (!url) return;

    setIsAutofilling(true);
    try {
      const response = await parseUrlMetadata({ data: { url } });
      const artist = response.artist?.trim();
      if (response.success && artist) {
        form.setValue('name', artist, {
          shouldDirty: true,
          shouldValidate: true,
        });
        toast.success(i18n._(msg`Name autofilled successfully`));
      } else if (response.error) {
        toast.error(response.error);
      } else {
        toast.error(i18n._(msg`Failed to extract name from URL`));
      }
    } catch (error) {
      console.error('Failed to autofill name:', error);
      toast.error(errorMessage(error, i18n._(msg`Failed to autofill name`)));
    } finally {
      setIsAutofilling(false);
    }
  }, [form, i18n, trimAndValidateUrl]);

  /**
   * Normalize form values into an API payload.
   *
   * `template_id` uses the sentinel `'none'` in the select, which the API expects as `null`.
   */
  const toPayload = useCallback(
    (data: StreamerFormValues): StreamerPayload => ({
      ...data,
      url: normalizeStreamerUrl(data.url),
      template_id:
        data.template_id === null || data.template_id === 'none'
          ? null
          : data.template_id,
      streamer_specific_config: data.streamer_specific_config ?? undefined,
    }),
    [],
  );

  const onInvalid = useCallback(
    (errors: unknown) => {
      console.error('Form validation errors:', errors);
      toast.error(i18n._(msg`Please fix validation errors`));
    },
    [i18n],
  );

  return {
    form,
    isAutofilling,
    handleAutofillName,
    trimAndValidateUrl,
    toPayload,
    onInvalid,
  };
}
