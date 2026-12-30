import { visit } from '../support/browser/company-visit.js';
import { expectGoodLayout } from '../support/browser/layout.js';
import { expect, test } from '../support/browser/test.js';

// These pages are for a visitor who is not signed in.
test.use({ storageState: { cookies: [], origins: [] } });

test('a visitor reads the terms of service', async ({ page }) => {
  let refused;

  await test.step('they open /terms/', async () => {
    refused = await visit(page, '/terms/');
    await expect(page.getByRole('main').getByRole('heading', { level: 1 }))
      .toHaveText('Terms of Service');
  });

  await expectGoodLayout(page);

  await test.step('nothing the page asked for was refused', async () => {
    expect(refused).toEqual([]);
  });
});
