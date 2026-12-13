// vitest.config.ts — unit + integration only
import { defineConfig } from 'vitest/config';

export default defineConfig({
  test: {
    include: ['src/**/*.test.ts'],
    exclude: ['dist/**', 'tests/**'],
    setupFiles: ['src/core/testing/vitest-setup.ts'],
    testTimeout: 20_000,
  },
});
