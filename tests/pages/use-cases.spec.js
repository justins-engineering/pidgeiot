import { expectGoodLayout } from '../support/browser/layout.js';
import { visit } from '../support/browser/product-visit.js';
import { expect, test } from '../support/browser/test.js';

// A visitor who is not signed in.
test.use({ storageState: { cookies: [], origins: [] } });

test('a visitor reads what the platform is used for', async ({ page }) => {
  let unanswered;

  await test.step('they open /use-cases/', async () => {
    unanswered = await visit(page, '/use-cases/');
    await expect(page.getByRole('main').getByRole('heading', { level: 1 }))
      .toHaveText('If it reports numbers over a network, it fits.');
  });

  await expectGoodLayout(page);

  await test.step('every request of the page got a good answer', async () => {
    expect(unanswered).toEqual([]);
  });
});
