import type { FieldValues, Path } from 'react-hook-form';
import { Trans } from '@lingui/react/macro';
import { FlagFormField } from '@/components/ui/flag-form-field';

interface SplitOnTitleChangeFieldProps<TFieldValues extends FieldValues> {
  name: Path<TFieldValues>;
  inherited?: boolean;
}

export function SplitOnTitleChangeField<TFieldValues extends FieldValues>({
  name,
  inherited = false,
}: SplitOnTitleChangeFieldProps<TFieldValues>) {
  return (
    <FlagFormField
      fieldName={name}
      inherited={inherited}
      title={<Trans>Split On Title Change</Trans>}
      description={
        <Trans>
          Start a new recording file when the live stream title changes.
        </Trans>
      }
      checked={(value) => !!value}
    />
  );
}
