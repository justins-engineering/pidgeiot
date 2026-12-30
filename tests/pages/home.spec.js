import { expectGoodLayout } from '../support/browser/layout.js';
import { visit } from '../support/browser/product-visit.js';
import { expect, test } from '../support/browser/test.js';

// A visitor who is not signed in.
test.use({ storageState: { cookies: [], origins: [] } });

test('a visitor opens the home page', async ({ page }) => {
  let unanswered;

  await test.step('they open /', async () => {
    unanswered = await visit(page, '/');
    await expect(page.getByRole('main').getByRole('heading', { level: 1 }))
      .toHaveText('Remote management for the hardware you ship');
  });

  await expectGoodLayout(page);

  await test.step('every request of the page got a good answer', async () => {
    expect(unanswered).toEqual([]);
  });
});
