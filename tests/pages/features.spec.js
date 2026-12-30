import { expectGoodLayout } from '../support/browser/layout.js';
import { visit } from '../support/browser/product-visit.js';
import { expect, test } from '../support/browser/test.js';

// A visitor who is not signed in.
test.use({ storageState: { cookies: [], origins: [] } });

test('a visitor reads what the platform does', async ({ page }) => {
  let unanswered;

  await test.step('they open /features/', async () => {
    unanswered = await visit(page, '/features/');
    await expect(page.getByRole('main').getByRole('heading', { level: 1 }))
      .toHaveText('Six things every fleet needs. All of them on day one.');
  });

  await expectGoodLayout(page);

  await test.step('every request of the page got a good answer', async () => {
    expect(unanswered).toEqual([]);
  });
});
