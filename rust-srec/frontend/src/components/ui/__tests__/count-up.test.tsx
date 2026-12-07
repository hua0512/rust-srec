import { render } from '@testing-library/react';

const { animate } = vi.hoisted(() => ({ animate: vi.fn() }));

vi.mock('motion', () => ({ animate }));

import { CountUp } from '../count-up';

type UpdateHandler = (latest: number) => void;

function lastOnUpdate(): UpdateHandler {
  const options = animate.mock.calls.at(-1)?.[2] as {
    onUpdate: UpdateHandler;
  };
  return options.onUpdate;
}

const stop = vi.fn();

beforeEach(() => {
  animate.mockClear();
  stop.mockClear();
  animate.mockReturnValue({ stop });
});

describe('CountUp', () => {
  it('animates once when the value changes', () => {
    const { rerender } = render(<CountUp value={0} />);
    expect(animate).not.toHaveBeenCalled();

    rerender(<CountUp value={100} />);

    expect(animate).toHaveBeenCalledTimes(1);
    expect(animate.mock.calls[0].slice(0, 2)).toEqual([0, 100]);
  });

  // Callers pass inline formatters, so a render of the parent changes the formatter's identity.
  // Restarting the tween for that would make the number jump back mid-count.
  it('keeps the running tween when only the formatter identity changes', () => {
    const { rerender } = render(
      <CountUp value={0} formatter={(value) => `${value}`} />,
    );
    rerender(<CountUp value={100} formatter={(value) => `${value}`} />);
    expect(animate).toHaveBeenCalledTimes(1);

    rerender(<CountUp value={100} formatter={(value) => `${value}!`} />);

    expect(animate).toHaveBeenCalledTimes(1);
    expect(stop).not.toHaveBeenCalled();
  });

  it('formats updates with the latest formatter', () => {
    const { container, rerender } = render(
      <CountUp value={0} formatter={() => 'old'} />,
    );
    rerender(<CountUp value={100} formatter={() => 'old'} />);

    rerender(<CountUp value={100} formatter={() => 'new'} />);
    lastOnUpdate()(42);

    expect(container.querySelector('span')?.textContent).toBe('new');
  });

  // React must not overwrite the live DOM text node with the new target value
  // on re-render before the tween picks up from `currentAnimatedValue`.
  it('keeps the live DOM text at the current animated value when a new target arrives', () => {
    const { container, rerender } = render(<CountUp value={0} />);
    rerender(<CountUp value={100} />);
    lastOnUpdate()(50);
    expect(container.querySelector('span')?.textContent).toBe('50');

    rerender(<CountUp value={200} />);

    // Before the new tween fires its first frame, the text must stay at 50
    // rather than flashing forward to 200 and snapping back.
    expect(container.querySelector('span')?.textContent).toBe('50');
    expect(animate.mock.calls.at(-1)?.slice(0, 2)).toEqual([50, 200]);
  });

  it('updates value and unit spans independently with formatParts', () => {
    const formatParts = (v: number | bigint) => ({
      value: `${Math.round(Number(v))}`,
      unit: Number(v) >= 1024 ? 'KB/s' : 'B/s',
    });
    const { container, rerender } = render(
      <CountUp value={500} formatParts={formatParts} unitClassName="unit" />,
    );
    const spans = container.querySelectorAll('span > span');
    expect(spans[0]?.textContent).toBe('500');
    expect(spans[1]?.textContent).toBe('B/s');

    rerender(
      <CountUp value={2048} formatParts={formatParts} unitClassName="unit" />,
    );
    // Still shows prior animated text until onUpdate runs.
    expect(spans[0]?.textContent).toBe('500');

    lastOnUpdate()(1500);
    expect(spans[0]?.textContent).toBe('1500');
    expect(spans[1]?.textContent).toBe('KB/s');
  });

  it('snaps directly to the latest value without animating while the tab is hidden', () => {
    const { container, rerender } = render(<CountUp value={10} />);
    Object.defineProperty(document, 'hidden', {
      configurable: true,
      value: true,
    });
    try {
      rerender(<CountUp value={500} />);
      expect(animate).not.toHaveBeenCalled();
      expect(container.querySelector('span')?.textContent).toBe('500');
    } finally {
      Object.defineProperty(document, 'hidden', {
        configurable: true,
        value: false,
      });
    }
  });

  it('snaps directly to the latest value when reduced motion is enabled', () => {
    const originalImpl = vi.mocked(window.matchMedia).getMockImplementation();
    vi.mocked(window.matchMedia).mockImplementation(
      (query: string) =>
        ({
          matches: true,
          media: query,
          onchange: null,
          addListener: vi.fn(),
          removeListener: vi.fn(),
          addEventListener: vi.fn(),
          removeEventListener: vi.fn(),
          dispatchEvent: vi.fn(),
        }) as unknown as MediaQueryList,
    );
    try {
      const { container, rerender } = render(<CountUp value={10} />);
      rerender(<CountUp value={500} />);
      expect(animate).not.toHaveBeenCalled();
      expect(container.querySelector('span')?.textContent).toBe('500');
    } finally {
      if (originalImpl) {
        vi.mocked(window.matchMedia).mockImplementation(originalImpl);
      }
    }
  });
});
