import { CredentialSettingsField } from '@/components/credentials/credential-settings-field';
import type { FieldValues, Path, UseFormReturn } from 'react-hook-form';
import { SettingsCard } from '../settings-card';
import { Trans } from '@lingui/react/macro';
import { Cookie, Network } from 'lucide-react';
import { RetryPolicyForm } from './retry-policy-form';
import type {
  CredentialOwner,
  CredentialPlatform,
} from '@/api/schemas/credential-profiles';
import { genericMemo } from '@/lib/generic-component';

interface NetworkSettingsCardProps<TFieldValues extends FieldValues> {
  form: UseFormReturn<TFieldValues>;
  paths: {
    /** Absent where accounts are chosen elsewhere, e.g. a template's per-platform overrides. */
    credentialSelection?: Path<TFieldValues>;
    retryPolicy: Path<TFieldValues>;
  };
  configMode?: 'json' | 'object';
  /**
   * The saved configuration whose selection the form edits; absent until it is
   * saved. Must keep its identity between renders; this card is memoized.
   */
  credentialScope?: CredentialOwner;
  /** Must keep its identity between renders; this card is memoized. */
  credentialPlatform?: CredentialPlatform;
}

function NetworkSettingsCardImpl<TFieldValues extends FieldValues>({
  form,
  paths,
  configMode = 'object',
  credentialScope,
  credentialPlatform,
}: NetworkSettingsCardProps<TFieldValues>) {
  return (
    <div className="grid gap-6">
      {/* Authentication Card */}
      <SettingsCard
        title={<Trans>Authentication</Trans>}
        description={
          <Trans>Choose which accounts sign in to the platform.</Trans>
        }
        icon={Cookie}
        iconColor="text-orange-600 dark:text-orange-400"
        iconBgColor="bg-orange-500/10"
        contentClassName="space-y-6"
      >
        {paths.credentialSelection ? (
          <CredentialSettingsField
            form={form}
            name={paths.credentialSelection}
            scope={credentialScope}
            platform={credentialPlatform}
          />
        ) : (
          <p className="text-sm text-muted-foreground">
            <Trans>
              Accounts are chosen per platform. Set them in this template&apos;s
              platform overrides.
            </Trans>
          </p>
        )}
      </SettingsCard>

      {/* Retry Policy Card */}
      <SettingsCard
        title={<Trans>Download Retry Policy</Trans>}
        icon={Network}
        iconColor="text-green-600 dark:text-green-400"
        iconBgColor="bg-green-500/10"
      >
        <RetryPolicyForm
          form={form}
          name={paths.retryPolicy}
          mode={configMode}
        />
      </SettingsCard>
    </div>
  );
}

export const NetworkSettingsCard = genericMemo(
  NetworkSettingsCardImpl,
  'NetworkSettingsCard',
);
