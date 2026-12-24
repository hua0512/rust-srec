import { useState } from 'react';
import { act, fireEvent, render, screen } from '@testing-library/react';

import { SearchInput } from '../search-input';

/** How long the page takes to apply a search, as a navigation does. */
const NAVIGATION_MS = 300;
const DEBOUNCE_MS = 400;

/** A list page that keeps its search in the URL. */
function Page({ onSearch }: { onSearch?: (value: string) => void }) {
  const [query, setQuery] = useState('');
  return (
    <>
      <SearchInput
        placeholder="Search"
        defaultValue={query}
        onSearch={(value) => {
          onSearch?.(value);
          setTimeout(() => setQuery(value), NAVIGATION_MS);
        }}
      />
      <button onClick={() => setQuery('')}>Clear filters</button>
    </>
  );
}

const box = () => screen.getByRole<HTMLInputElement>('searchbox');
const type = (value: string) => fireEvent.change(box(), { target: { value } });
const pass = (ms: number) =>
  act(() => {
    vi.advanceTimersByTime(ms);
  });

describe('SearchInput', () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it('keeps the characters typed while its search is being applied', () => {
    render(<Page />);

    type('foo');
    pass(DEBOUNCE_MS);
    type('foobar');
    pass(NAVIGATION_MS);

    expect(box().value).toBe('foobar');
  });

  it('empties when the page clears its filters', () => {
    render(<Page />);
    type('foo');
    pass(DEBOUNCE_MS + NAVIGATION_MS);

    fireEvent.click(screen.getByRole('button', { name: 'Clear filters' }));

    expect(box().value).toBe('');
  });

  it('searches although the page renders more often than the debounce', () => {
    const onSearch = vi.fn();
    const { rerender } = render(<Page onSearch={onSearch} />);

    type('foo');
    for (let elapsed = 0; elapsed < DEBOUNCE_MS; elapsed += 100) {
      pass(100);
      rerender(<Page onSearch={onSearch} />);
    }

    expect(onSearch).toHaveBeenCalledExactlyOnceWith('foo');
  });
});
