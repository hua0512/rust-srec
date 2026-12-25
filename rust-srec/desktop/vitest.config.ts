import { defineConfig } from 'vitest/config';

export default defineConfig({
  test: {
    // Starting the app takes about a second, and much longer on a busy machine.
    testTimeout: 90_000,
  },
});
