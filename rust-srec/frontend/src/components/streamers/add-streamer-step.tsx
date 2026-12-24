import { useState, type FormEvent } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Trans } from '@lingui/react/macro';
import { Loader2, Plus, SlidersHorizontal, User } from 'lucide-react';
import { motion } from 'motion/react';
import type { UseFormReturn } from 'react-hook-form';
import { toast } from 'sonner';

import type { StreamerFormValues } from '@/api/schemas';
import { Button } from '@/components/ui/button';
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@/components/ui/card';
import { useGoBack } from '@/hooks/use-go-back';
import { platformDetectionQueryOptions } from '@/hooks/use-platform-detection';
import { containerVariants, itemVariants } from '@/lib/animation';
import { StreamerIdentityFields } from './config/streamer-identity-fields';

interface AddStreamerStepProps {
  form: UseFormReturn<StreamerFormValues>;
  /** Normalizes and validates the URL field. */
  trimAndValidateUrl: () => Promise<string | null>;
  /** Fills in the name of a URL, unless the user typed one. */
  fillNameFrom: (url: string) => Promise<void>;
  onAutofillName: () => void;
  isAutofilling: boolean;
  /** Adds the streamer with the settings as they are. */
  onAdd: () => void;
  onMoreSettings: () => void;
  isSubmitting: boolean;
}

/** Adding a streamer takes only a link; every other setting has a default. */
export function AddStreamerStep({
  form,
  trimAndValidateUrl,
  fillNameFrom,
  onAutofillName,
  isAutofilling,
  onAdd,
  onMoreSettings,
  isSubmitting,
}: AddStreamerStepProps) {
  const { i18n } = useLingui();
  const queryClient = useQueryClient();
  const goBack = useGoBack('/streamers');
  /** The button whose click still waits for the link to be checked. */
  const [checkingFor, setCheckingFor] = useState<'add' | 'more'>();
  const isBusy = checkingFor !== undefined || isSubmitting;

  /** Whether the link and name can be saved; focuses the field that cannot. */
  const isReady = async () => {
    const url = await trimAndValidateUrl();
    if (!url) {
      await form.trigger('url', { shouldFocus: true });
      return false;
    }
    try {
      const { platform } = await queryClient.fetchQuery(
        platformDetectionQueryOptions(url),
      );
      // The backend derives the platform from the URL and rejects a create it cannot resolve.
      if (!platform) {
        toast.error(
          i18n._(
            msg`No platform recognizes this link, so it cannot be recorded.`,
          ),
        );
        form.setFocus('url');
        return false;
      }
    } catch (error) {
      console.error('Failed to extract metadata:', error);
      toast.error(i18n._(msg`Failed to check this link. Please try again.`));
      return false;
    }
    try {
      await fillNameFrom(url);
    } catch (error) {
      // The name field below then asks for one.
      console.error('Failed to look up the name:', error);
    }
    return form.trigger('name', { shouldFocus: true });
  };

  const proceed = async (action: 'add' | 'more') => {
    if (isBusy) return;
    setCheckingFor(action);
    try {
      if (!(await isReady())) return;
      if (action === 'add') onAdd();
      else onMoreSettings();
    } finally {
      setCheckingFor(undefined);
    }
  };

  return (
    <motion.div
      variants={containerVariants}
      initial="hidden"
      animate="visible"
      className="mx-auto max-w-xl p-4 md:p-8"
    >
      <motion.div variants={itemVariants}>
        {/* `py-0` + `overflow-hidden` so the header's tint runs to the card's rounded top
            edge instead of floating below the Card's own vertical padding. */}
        <Card className="gap-0 overflow-hidden py-0">
          <CardHeader className="border-b border-border/40 bg-muted/10 py-5">
            <div className="flex items-center gap-4">
              <div className="flex flex-col gap-0.5">
                <CardTitle className="text-lg font-semibold tracking-tight">
                  <Trans>Add a streamer</Trans>
                </CardTitle>
                <CardDescription className="text-xs font-normal text-muted-foreground/80">
                  <Trans>Paste a channel link. Everything else can wait.</Trans>
                </CardDescription>
              </div>
              <div className="ml-auto rounded-xl border border-border/50 bg-background/50 p-2 text-primary shadow-sm">
                <User className="h-5 w-5" />
              </div>
            </div>
          </CardHeader>

          <CardContent className="p-6">
            <form
              noValidate
              className="space-y-6"
              onSubmit={(event: FormEvent) => {
                event.preventDefault();
                void proceed('add');
              }}
            >
              <StreamerIdentityFields
                form={form}
                onAutofillName={onAutofillName}
                isAutofilling={isAutofilling}
                // What is added must be what was checked.
                readOnly={isBusy}
              />

              <div className="grid grid-cols-2 gap-2 pt-2 sm:flex sm:justify-end">
                <Button
                  type="button"
                  variant="ghost"
                  className="sm:mr-auto"
                  onClick={() => goBack()}
                >
                  <Trans>Cancel</Trans>
                </Button>
                <Button
                  type="button"
                  variant="outline"
                  disabled={isBusy}
                  onClick={() => void proceed('more')}
                >
                  {checkingFor === 'more' ? (
                    <Loader2 className="animate-spin" />
                  ) : (
                    <SlidersHorizontal aria-hidden="true" />
                  )}
                  <Trans>More settings</Trans>
                </Button>
                <Button type="submit" className="col-span-2" disabled={isBusy}>
                  {checkingFor === 'add' || isSubmitting ? (
                    <Loader2 className="animate-spin" />
                  ) : (
                    <Plus aria-hidden="true" />
                  )}
                  <Trans>Add streamer</Trans>
                </Button>
              </div>
            </form>
          </CardContent>
        </Card>
      </motion.div>
    </motion.div>
  );
}
