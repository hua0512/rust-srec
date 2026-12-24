import { type ComponentPropsWithoutRef } from 'react';
import { useWatch } from 'react-hook-form';
import type { FieldValues, Path, UseFormReturn } from 'react-hook-form';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Trans } from '@lingui/react/macro';
import {
  EditableCombobox,
  type EditableComboboxOption,
} from '@/components/ui/editable-combobox';
import {
  configPath,
  setConfigValue,
} from '@/components/config/shared/form-path';

interface DouyuQualityComboboxProps<
  TFieldValues extends FieldValues,
> extends Omit<ComponentPropsWithoutRef<'div'>, 'onChange'> {
  /** Path to the object holding Douyu's options. */
  fieldName: Path<TFieldValues>;
  form: UseFormReturn<TFieldValues>;
  onChange: (value: number | null) => void;
  /** Names what an unset rate resolves to. */
  unsetLabel: string;
  value: unknown;
}

const AUDIO_ONLY_QUALITY = 'audio_only';
const UNSET_QUALITY = 'unset';

const DOUYU_QUALITY_OPTIONS = [
  {
    aliases: ['0', 'od', 'bd', 'original', 'blu_ray', 'blue_ray'],
    label: msg`Original / Blu-ray`,
    note: msg`Default Douyu quality`,
    rate: 0,
  },
  {
    aliases: ['3', 'uhd', 'ultra_hd'],
    label: msg`Ultra HD`,
    note: msg`Douyu UHD rate`,
    rate: 3,
  },
  {
    aliases: ['2', 'hd'],
    label: msg`HD`,
    note: msg`Douyu HD rate`,
    rate: 2,
  },
  {
    aliases: ['1', 'sd', 'ld', 'low'],
    label: msg`SD / Low`,
    note: msg`Douyu SD or low rate`,
    rate: 1,
  },
];

function normalizeQualityInput(value: string) {
  return value
    .trim()
    .toLowerCase()
    .replace(/[\s-]+/g, '_');
}

function getDouyuRate(value: unknown) {
  if (typeof value === 'number' && Number.isFinite(value)) {
    return value;
  }

  if (typeof value === 'string') {
    const parsed = Number.parseInt(value, 10);
    return Number.isFinite(parsed) ? parsed : null;
  }

  return null;
}

function parseQualityInput(value: string) {
  const normalized = normalizeQualityInput(value);
  if (!normalized) return null;

  if (['audio', 'audio_only', 'aac'].includes(normalized)) {
    return { type: AUDIO_ONLY_QUALITY } as const;
  }

  const option = DOUYU_QUALITY_OPTIONS.find((quality) =>
    quality.aliases.includes(normalized),
  );
  if (option) {
    return { type: 'rate', rate: option.rate } as const;
  }

  if (/^\d+$/.test(normalized)) {
    return { type: 'rate', rate: Number.parseInt(normalized, 10) } as const;
  }

  return null;
}

export function DouyuQualityCombobox<TFieldValues extends FieldValues>({
  fieldName,
  form,
  onChange,
  unsetLabel,
  value,
  ...comboboxProps
}: DouyuQualityComboboxProps<TFieldValues>) {
  const { i18n } = useLingui();
  const onlyAudioPath = configPath<TFieldValues>(fieldName, 'only_audio');
  // A field-level subscription: toggling audio-only re-renders this combobox, not the component
  // that owns `useForm`.
  const onlyAudio = !!useWatch({ control: form.control, name: onlyAudioPath });
  const rate = getDouyuRate(value);
  const selectedValue = onlyAudio
    ? AUDIO_ONLY_QUALITY
    : rate === null
      ? UNSET_QUALITY
      : String(rate);

  const selectedOption = DOUYU_QUALITY_OPTIONS.find(
    (quality) => quality.rate === rate,
  );
  const displayValue = onlyAudio
    ? i18n._(msg`Audio only`)
    : rate === null
      ? ''
      : selectedOption
        ? `${i18n._(selectedOption.label)} (${selectedOption.rate})`
        : `${i18n._(msg`Custom rate`)} (${rate})`;

  const applyRate = (nextRate: number) => {
    onChange(nextRate);
    setConfigValue(form, onlyAudioPath, false, { shouldDirty: true });
  };

  const applyAudioOnly = () => {
    onChange(0);
    setConfigValue(form, onlyAudioPath, true, { shouldDirty: true });
  };

  // Audio only and the rate are one choice here, so both go back to unset.
  const applyUnset = () => {
    onChange(null);
    setConfigValue(form, onlyAudioPath, null, { shouldDirty: true });
  };

  const options: EditableComboboxOption[] = [
    {
      inputValue: '',
      label: unsetLabel,
      searchValue: unsetLabel,
      value: UNSET_QUALITY,
    },
    {
      badge: 'AAC',
      description: <Trans>Request AAC audio without a video track.</Trans>,
      inputValue: i18n._(msg`Audio only`),
      label: <Trans>Audio only</Trans>,
      searchValue: 'audio only aac',
      value: AUDIO_ONLY_QUALITY,
    },
    ...DOUYU_QUALITY_OPTIONS.map((quality) => {
      const label = i18n._(quality.label);

      return {
        badge: quality.rate,
        description: i18n._(quality.note),
        inputValue: `${label} (${quality.rate})`,
        label,
        searchValue: `${label} ${quality.aliases.join(' ')}`,
        value: String(quality.rate),
      };
    }),
  ];

  const handleInputChange = (nextValue: string) => {
    const parsed = parseQualityInput(nextValue);
    if (!parsed) return;

    if (parsed.type === AUDIO_ONLY_QUALITY) {
      applyAudioOnly();
    } else {
      applyRate(parsed.rate);
    }
  };

  const handleInputBlur = (nextValue: string) => {
    if (!nextValue.trim() && selectedValue !== UNSET_QUALITY) {
      applyUnset();
    }
  };

  const handleOptionSelect = (option: EditableComboboxOption) => {
    if (option.value === UNSET_QUALITY) {
      applyUnset();
    } else if (option.value === AUDIO_ONLY_QUALITY) {
      applyAudioOnly();
    } else {
      applyRate(Number.parseInt(option.value, 10));
    }
  };

  return (
    <EditableCombobox
      {...comboboxProps}
      buttonLabel={i18n._(msg`Open quality options`)}
      displayValue={displayValue}
      onInputBlur={handleInputBlur}
      onInputChange={handleInputChange}
      onOptionSelect={handleOptionSelect}
      options={options}
      placeholder={unsetLabel}
      selectedValue={selectedValue}
    />
  );
}
