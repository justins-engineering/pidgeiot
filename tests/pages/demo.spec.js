import { openDocs } from '../support/browser/docs-visit.js';
import { expectGoodLayout } from '../support/browser/layout.js';
import { expect, test } from '../support/browser/test.js';

// The page is open to a visitor who is not signed in.
test.use({ storageState: { cookies: [], origins: [] } });

// The test stack names no demo pigeon, so the page opens without its charts.
test('a visitor opens the live demo without an account', async ({ page }) => {
  const main = page.getByRole('main');
  let refused;

  await test.step('they open the page', async () => {
    refused = await openDocs(page, '/demo/');
    await expect(main.getByRole('heading', {
      level: 1,
      name: "One pigeon's last six hours of telemetry, refreshed every 30 seconds.",
      exact: true,
    })).toBeVisible();
  });

  await expectGoodLayout(page);

  await test.step('nothing the page asked for was refused', async () => {
    expect(refused).toEqual([]);
  });
});
