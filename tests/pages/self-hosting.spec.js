import { openDocs } from '../support/browser/docs-visit.js';
import { expectGoodLayout } from '../support/browser/layout.js';
import { expect, test } from '../support/browser/test.js';

// The page is open to a visitor who is not signed in.
test.use({ storageState: { cookies: [], origins: [] } });

test('a visitor reads what hosting it themselves costs', async ({ page }) => {
  const main = page.getByRole('main');
  let refused;

  await test.step('they open the page', async () => {
    refused = await openDocs(page, '/self-hosting/');
    await expect(main.getByRole('heading', {
      level: 1,
      name: '"I could run mosquitto, postgres and grafana myself for nothing."',
      exact: true,
    })).toBeVisible();
  });

  await expectGoodLayout(page);

  await test.step('nothing the page asked for was refused', async () => {
    expect(refused).toEqual([]);
  });
});
