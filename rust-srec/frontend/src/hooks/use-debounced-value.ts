import { useEffect, useState } from 'react';

/** `value` as it was the last time it stayed the same for `delay` milliseconds. */
export function useDebouncedValue<T extends string | number | boolean>(
  value: T,
  delay: number,
): T {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => setSettled(value), delay);
    return () => clearTimeout(timer);
  }, [value, delay]);
  return settled;
}
