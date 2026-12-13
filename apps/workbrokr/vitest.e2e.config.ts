import { defineConfig } from 'vitest/config';

export default defineConfig({
  test: {
    include: ['tests/e2e/**/*.test.ts'],
    setupFiles: ['src/core/testing/vitest-setup.ts'],
    testTimeout: 120_000,
    fileParallelism: false,
  },
});
