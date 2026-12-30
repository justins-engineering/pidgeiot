import { expectGoodLayout } from '../support/browser/layout.js';
import { visit } from '../support/browser/product-visit.js';
import { expect, test } from '../support/browser/test.js';

// A visitor who is not signed in.
test.use({ storageState: { cookies: [], origins: [] } });

test('a visitor reads how a reading reaches the dashboard', async ({ page }) => {
  let unanswered;

  await test.step('they open /how-it-works/', async () => {
    unanswered = await visit(page, '/how-it-works/');
    await expect(page.getByRole('main').getByRole('heading', { level: 1 }))
      .toHaveText('How a Reading Gets From a Device to Your Dashboard');
  });

  await expectGoodLayout(page);

  await test.step('every request of the page got a good answer', async () => {
    expect(unanswered).toEqual([]);
  });
});
