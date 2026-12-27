import { defineConfig } from 'vitest/config';

/** The app's limits for speed, memory and size. Runs alone, so that nothing else uses the processor. */
export default defineConfig({ test: { include: ['mac/speed/*.test.ts'], testTimeout: 180_000, hookTimeout: 120_000, reporters: ['default'] } });
