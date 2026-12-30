import { join } from 'node:path';
import { defineConfig } from '@playwright/test';
import { checkSpecs } from './support/browser/check-specs.js';

function setting(name) {
  const value = process.env[name];
  if (!value) throw new Error(`${name} is not set. Run the tests through scripts/test.`);
  return value;
}

checkSpecs();

const runDir = setting('TEST_RUN_DIR');

export default defineConfig({
  outputDir: join(runDir, 'playwright'),
  // A rerun would hide an unsteady test.
  retries: 0,
  // The gate before a merge runs here too. One test is run by its file and line.
  forbidOnly: true,
  timeout: 90_000,
  expect: { timeout: 15_000 },
  reporter: [
    ['list', { printSteps: true }],
    ['json', {
      outputFile: process.env.PLAYWRIGHT_JSON_OUTPUT_FILE ?? join(runDir, 'playwright.json'),
    }],
  ],
  use: {
    baseURL: setting('TEST_DASHBOARD_URL'),
    actionTimeout: 15_000,
    // A service worker's requests would pass the host fixture's routes.
    serviceWorkers: 'block',
    launchOptions: {
      // For what the browser asks for by itself, which no route sees.
      args: ['--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE localhost, EXCLUDE 127.0.0.1'],
    },
    screenshot: 'only-on-failure',
    trace: 'retain-on-failure',
    video: 'off',
  },
  projects: [
    { name: 'setup', testDir: 'support/browser', testMatch: 'shared.setup.js' },
    {
      name: 'pages',
      testDir: 'pages',
      dependencies: ['setup'],
      use: { storageState: join(runDir, 'shared-customer.json') },
    },
    { name: 'system', testDir: 'system' },
  ],
});
