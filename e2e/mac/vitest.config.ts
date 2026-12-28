import { defineConfig } from 'vitest/config';

export default defineConfig({
  test: {
    include: ['mac/tests/**/*.test.ts'],
    testTimeout: 60_000,
    hookTimeout: 120_000,
    pool: 'forks',
    // Each file has its own runtime, model and app, so files run side by side.
    maxWorkers: 3,
    globals: false,
    reporters: [
      'default',
      ['junit', { outputFile: 'mac-test-results/junit.xml' }],
      ...(process.env.GITHUB_ACTIONS === 'true' ? (['github-actions'] as const) : []),
    ],
  },
});
