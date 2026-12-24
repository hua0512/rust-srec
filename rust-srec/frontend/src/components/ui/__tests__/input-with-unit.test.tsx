import { useState } from 'react';
import { fireEvent, screen } from '@testing-library/react';
import { renderWithProviders } from '@/test/render';
import { InputWithUnit } from '../input-with-unit';

async function chooseUnit(label: string) {
  fireEvent.keyDown(screen.getByRole('combobox'), { key: 'Enter' });
  fireEvent.click(await screen.findByRole('option', { name: label }));
}

function DurationHarness({
  initialMs,
  onEmit,
}: {
  initialMs: number | null;
  onEmit: (ms: number | null) => void;
}) {
  const [ms, setMs] = useState<number | null>(initialMs);
  return (
    <InputWithUnit
      unitType="duration"
      value={ms !== null ? ms / 1000 : null}
      onChange={(secs) => {
        const next = secs !== null ? Math.round(secs * 1000) : null;
        setMs(next);
        onEmit(next);
      }}
      placeholder="Inherited"
    />
  );
}

describe('InputWithUnit', () => {
  it('keeps an empty field null when changing unit before typing a number', async () => {
    const onEmit = vi.fn();
    renderWithProviders(<DurationHarness initialMs={null} onEmit={onEmit} />);

    const input = screen.getByRole('spinbutton') as HTMLInputElement;
    expect(input.value).toBe('');

    await chooseUnit('Mins');
    expect(onEmit).not.toHaveBeenCalled();
    expect(input.value).toBe('');

    fireEvent.change(input, { target: { value: '3' } });
    expect(onEmit).toHaveBeenLastCalledWith(180_000);
  });

  it('keeps ms selected without floating-point loopback on values like 1150 ms', async () => {
    const onEmit = vi.fn();
    renderWithProviders(<DurationHarness initialMs={null} onEmit={onEmit} />);

    const input = screen.getByRole('spinbutton') as HTMLInputElement;
    await chooseUnit('ms');

    fireEvent.change(input, { target: { value: '1150' } });
    expect(onEmit).toHaveBeenLastCalledWith(1150);
    expect(input.value).toBe('1150');
    expect(screen.getByRole('combobox')).toHaveTextContent('ms');
  });

  it.each([
    ['size', 'MB', 1_048_576, '0.3', 314_573],
    ['whole-seconds', 'Hours', 3600, '1.0003', 3601],
  ] as const)(
    'emits whole base units for %s',
    (unitType, unit, initial, typed, expected) => {
      const onChange = vi.fn();
      renderWithProviders(
        <InputWithUnit
          unitType={unitType}
          value={initial}
          onChange={onChange}
        />,
      );
      expect(screen.getByRole('combobox')).toHaveTextContent(unit);

      fireEvent.change(screen.getByRole('spinbutton'), {
        target: { value: typed },
      });

      expect(onChange).toHaveBeenLastCalledWith(expected);
    },
  );
});
