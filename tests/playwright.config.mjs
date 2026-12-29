// Page tests against the local stack: docs/testing.md.
//
// Bring up, as tests/support/api.rs says, the containers and the dev backend, then the dashboard,
// built the way production's is:
//
//   cd fancier && FANCIER_ENV=dev bunx wrangler dev --ip 127.0.0.1 --port 4455
//
// and run `bunx playwright test` in tests/.
import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: "./pages",
  retries: 0,
  forbidOnly: true,
  // One dev backend answers every test.
  workers: 2,
  use: { baseURL: "http://localhost:4455" },
  projects: [
    { name: "laptop", use: { viewport: { width: 1366, height: 768 } } },
    { name: "phone", use: { viewport: { width: 390, height: 844 }, hasTouch: true } },
  ],
});
