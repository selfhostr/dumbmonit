// Runs only the Rust-relay suites (test-rust/), from apps/push-relay so that ../test/helpers.ts and
// @plimail/push resolve as for Plimail's own tests. One relay process at a time.
import { fileURLToPath } from 'node:url';
import { defineConfig } from 'vitest/config';

export default defineConfig({
  root: fileURLToPath(new URL('..', import.meta.url)),
  test: {
    include: ['test-rust/**/*.test.ts'],
    fileParallelism: false,
    testTimeout: 30_000,
    hookTimeout: 30_000,
  },
});
