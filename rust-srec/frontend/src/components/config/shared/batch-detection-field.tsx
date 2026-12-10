import type { ReactNode } from 'react';
import { get, useFormContext } from 'react-hook-form';
import type { FieldValues, Path } from 'react-hook-form';
import { useLingui } from '@lingui/react';
import { Trans } from '@lingui/react/macro';
import { FlagFormField } from '@/components/ui/flag-form-field';
import { useHasBackendCapability } from '@/hooks/use-backend-capabilities';

interface BatchDetectionFieldProps<TFieldValues extends FieldValues> {
  name: Path<TFieldValues>;
  inherited?: boolean;
  /** Backend capability required to unlock this toggle on Premium builds. */
  capability?: string;
  /** Optional platform-specific note appended to the shared description. */
  extraDescription?: ReactNode;
}

interface BatchDetectionFlagProps<
  TFieldValues extends FieldValues,
> extends Omit<BatchDetectionFieldProps<TFieldValues>, 'capability'> {
  disabled?: boolean;
  showPremiumBadge?: boolean;
  showPremiumRequirement?: boolean;
}

function BatchDetectionFlag<TFieldValues extends FieldValues>({
  name,
  inherited = false,
  extraDescription,
  disabled = false,
  showPremiumBadge = false,
  showPremiumRequirement = false,
}: BatchDetectionFlagProps<TFieldValues>) {
  const { i18n } = useLingui();
  const { formState } = useFormContext();
  const sentenceGap = i18n.locale.startsWith('zh') ? '' : ' ';
  return (
    <FlagFormField
      // Controllers retain their initial default when reset to undefined.
      // Recreate the non-inherited switch when saved defaults change so resets stay in sync.
      key={
        inherited
          ? undefined
          : (JSON.stringify(get(formState.defaultValues, name)) ?? 'unset')
      }
      fieldName={name}
      inherited={inherited}
      disabled={disabled}
      showPremiumBadge={showPremiumBadge}
      title={<Trans>Batch Detection</Trans>}
      description={
        <>
          <Trans>
            Check multiple offline streamers in one request to reduce polling. A
            stream start can be noticed up to a quarter of the check interval
            later.
          </Trans>
          {extraDescription && (
            <>
              {sentenceGap}
              {extraDescription}
            </>
          )}
          {showPremiumRequirement && (
            <>
              {sentenceGap}
              <Trans>Requires a Premium backend.</Trans>
            </>
          )}
        </>
      }
      checked={(value) => !!value}
    />
  );
}

function PremiumBatchDetectionField<TFieldValues extends FieldValues>({
  capability,
  ...props
}: Omit<BatchDetectionFieldProps<TFieldValues>, 'capability'> & {
  capability: string;
}) {
  const hasBatchDetection = useHasBackendCapability(capability);
  return (
    <BatchDetectionFlag
      {...props}
      disabled={!hasBatchDetection}
      showPremiumBadge
      showPremiumRequirement={!hasBatchDetection}
    />
  );
}

export function BatchDetectionField<TFieldValues extends FieldValues>({
  capability,
  ...props
}: BatchDetectionFieldProps<TFieldValues>) {
  if (capability) {
    return <PremiumBatchDetectionField {...props} capability={capability} />;
  }
  return <BatchDetectionFlag {...props} />;
}
