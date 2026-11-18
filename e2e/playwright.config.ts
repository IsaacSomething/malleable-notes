import { defineConfig } from '@playwright/test';

// End-to-end tests for the real desktop app. Each test starts its own copy of the app (a build with
// its own identifier, from `npm run build:app`) on a fresh, empty home folder, and Playwright drives
// its WebView2 windows over the Chrome DevTools Protocol. The app allows one running copy per
// identifier, so tests run one at a time.
export default defineConfig({
  testDir: './tests',
  fullyParallel: false,
  workers: 1,
  timeout: 90_000,
  expect: { timeout: 15_000 },
  retries: 0,
  reporter: [['list'], ['html', { open: 'never' }]],
  globalSetup: './support/global-setup.ts',
});
