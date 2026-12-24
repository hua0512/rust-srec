import * as React from 'react';
import { Input } from './input';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from './select';
import { cn } from '../../lib/utils';
import type { MessageDescriptor } from '@lingui/core';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';

/**
 * What the number measures. A `size` is in whole bytes. A `duration` is in seconds with
 * millisecond precision, `whole-seconds` a duration whose setting takes no fraction of a second.
 */
export type UnitType = 'size' | 'duration' | 'whole-seconds';

interface UnitOption {
  /**
   * Message descriptor rather than a string: these live at module scope, so they cannot be
   * resolved until a component renders and has the active locale.
   */
  label: MessageDescriptor;
  value: number;
}

const SIZE_UNITS: UnitOption[] = [
  { label: msg`Bytes`, value: 1 },
  { label: msg`KB`, value: 1024 },
  { label: msg`MB`, value: 1024 * 1024 },
  { label: msg`GB`, value: 1024 * 1024 * 1024 },
  { label: msg`TB`, value: 1024 * 1024 * 1024 * 1024 },
];

const WHOLE_SECOND_UNITS: UnitOption[] = [
  { label: msg`Secs`, value: 1 },
  { label: msg`Mins`, value: 60 },
  { label: msg`Hours`, value: 3600 },
  { label: msg`Days`, value: 86400 },
];

const DURATION_UNITS: UnitOption[] = [
  { label: msg`ms`, value: 0.001 },
  ...WHOLE_SECOND_UNITS,
];

const UNITS: Record<UnitType, UnitOption[]> = {
  size: SIZE_UNITS,
  duration: DURATION_UNITS,
  'whole-seconds': WHOLE_SECOND_UNITS,
};

/**
 * Convert between displayed unit values and the base unit without binary
 * floating-point drift on sub-1 multipliers (e.g. `1150 * 0.001` vs `1150 / 1000`).
 *
 * The result is a whole number of the smallest unit the type has: the backend ignores or refuses
 * a fraction of a byte. A positive amount never becomes 0, which many settings read as "no limit".
 */
function toBaseUnit(
  displayValue: number,
  multiplier: number,
  unitType: UnitType,
): number {
  const perBase = unitType === 'duration' ? 1000 : 1;
  const smallest = Math.round(displayValue * Math.round(multiplier * perBase));
  return (displayValue > 0 ? Math.max(1, smallest) : smallest) / perBase;
}

function fromBaseUnit(baseValue: number, multiplier: number): number {
  return multiplier < 1
    ? baseValue * Math.round(1 / multiplier)
    : baseValue / multiplier;
}

interface InputWithUnitProps extends Omit<
  React.ComponentProps<'div'>,
  'onChange'
> {
  value: number | null | undefined;
  onChange: (value: number | null) => void;
  unitType: UnitType;
  inputClassName?: string;
  placeholder?: string;
  min?: number;
  max?: number;
  step?: number;
}

export function InputWithUnit({
  value,
  onChange,
  unitType,
  className,
  inputClassName,
  placeholder,
  min,
  max,
  step,
  id,
  'aria-labelledby': ariaLabelledBy,
  'aria-describedby': ariaDescribedBy,
  'aria-invalid': ariaInvalid,
  ...props
}: InputWithUnitProps) {
  const { i18n } = useLingui();
  const units = UNITS[unitType];

  // If value is null/undefined, treat it as null (empty input)
  // If it's 0, it's 0.
  const isNullValue = value === null || value === undefined;
  const safeValue = isNullValue ? 0 : Number(value);

  const [unitMultiplier, setUnitMultiplier] = React.useState<number>(1);
  const lastEmittedValue = React.useRef<number | null | undefined>(undefined);
  const [inputValue, setInputValue] = React.useState<string>(
    isNullValue ? '' : fromBaseUnit(safeValue, unitMultiplier).toString(),
  );

  // Auto-convert unit when value changes externally
  React.useEffect(() => {
    // If the value matches what we last emitted, it's a loopback from our own change.
    if (
      lastEmittedValue.current !== undefined &&
      value === lastEmittedValue.current
    ) {
      return;
    }

    // External update (load, reset, etc.)
    if (!isNullValue) {
      if (safeValue > 0) {
        const currentUnits = UNITS[unitType];
        let bestUnit = 1;
        for (let i = currentUnits.length - 1; i >= 0; i--) {
          if (safeValue >= currentUnits[i].value) {
            bestUnit = currentUnits[i].value;
            break;
          }
        }
        setUnitMultiplier(bestUnit);
        setInputValue(fromBaseUnit(safeValue, bestUnit).toString());
      } else if (safeValue === 0) {
        setUnitMultiplier(1);
        setInputValue('0');
      }
    } else {
      setInputValue('');
    }
  }, [value, safeValue, unitType, isNullValue]);

  const handleInputChange = (e: React.ChangeEvent<HTMLInputElement>) => {
    const valStr = e.target.value;
    setInputValue(valStr);

    if (valStr === '') {
      onChange(null);
      lastEmittedValue.current = null;
      return;
    }

    const newVal = e.target.valueAsNumber;
    if (isNaN(newVal)) {
      return;
    }

    const computedValue = toBaseUnit(newVal, unitMultiplier, unitType);
    onChange(computedValue);
    lastEmittedValue.current = computedValue;
  };

  const handleUnitChange = (newUnitValStr: string) => {
    const newUnitVal = Number(newUnitValStr);
    if (!newUnitVal || newUnitVal <= 0) return;

    setUnitMultiplier(newUnitVal);

    // Changing the unit on an empty (inherited/null) field prepares the unit for
    // upcoming input without emitting `0` (`Number('') === 0`).
    if (inputValue.trim() === '') return;

    // When changing unit, preserve the NUMBER in the input
    const currentInputNumber = Number(inputValue);
    if (isNaN(currentInputNumber)) return;

    const computedValue = toBaseUnit(currentInputNumber, newUnitVal, unitType);
    onChange(computedValue);
    lastEmittedValue.current = computedValue;
  };

  const currentUnitValue = units.some((u) => u.value === unitMultiplier)
    ? unitMultiplier.toString()
    : units[0].value.toString();

  return (
    <div
      className={cn(
        'flex h-10 items-center rounded-lg border border-border/70 bg-background/80 shadow-none ring-offset-background transition-colors focus-within:border-ring focus-within:ring-[3px] focus-within:ring-ring/50 has-aria-invalid:border-destructive',
        className,
      )}
      {...props}
    >
      <Input
        type="number"
        className={cn(
          'h-full min-w-0 flex-1 rounded-r-none border-none bg-transparent shadow-none focus-visible:ring-0 focus-visible:ring-offset-0 dark:bg-transparent',
          inputClassName,
        )}
        // A label or description given to the component names the number it edits.
        id={id}
        aria-labelledby={ariaLabelledBy}
        aria-describedby={ariaDescribedBy}
        aria-invalid={ariaInvalid}
        value={inputValue}
        onChange={handleInputChange}
        placeholder={placeholder}
        min={min}
        max={max}
        step={step ?? 'any'}
      />
      <div className="h-4 w-[1px] bg-border shrink-0" />
      <Select value={currentUnitValue} onValueChange={handleUnitChange}>
        <SelectTrigger className="h-full w-auto shrink-0 gap-1 rounded-l-none border-none px-2.5 shadow-none hover:bg-muted/50 focus:ring-0 focus:ring-offset-0">
          <SelectValue placeholder={i18n._(msg`Unit`)} />
        </SelectTrigger>
        <SelectContent align="end">
          {units.map((u) => (
            <SelectItem key={u.value} value={u.value.toString()}>
              {i18n._(u.label)}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </div>
  );
}
