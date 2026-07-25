import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';

/**
 * The app consumes the local SDK straight from source (`../sdk/src`), so tsc
 * type-checks and Vite bundles the same files — no stale `dist/` risk.
 * `dedupe` forces every `casper-js-sdk` import (app + aliased SDK source) onto
 * the single copy in `app/node_modules`, avoiding cross-instance class issues.
 */
const sdkEntry = new URL('../sdk/src/index.ts', import.meta.url).pathname;

export default defineConfig({
  plugins: [react()],
  resolve: {
    alias: { '@cascade/sdk': sdkEntry },
    dedupe: ['casper-js-sdk'],
  },
  server: {
    fs: { allow: ['..'] },
  },
  build: {
    rollupOptions: {
      output: {
        // Split the heavy casper-js-sdk into its own vendor chunk so the
        // initial paint isn't blocked by the wallet/SDK weight.
        manualChunks: {
          'casper-sdk': ['casper-js-sdk'],
        },
      },
    },
  },
});
