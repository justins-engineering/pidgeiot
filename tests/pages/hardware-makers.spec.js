import { expectGoodLayout } from '../support/browser/layout.js';
import { visit } from '../support/browser/product-visit.js';
import { expect, test } from '../support/browser/test.js';

// A visitor who is not signed in.
test.use({ storageState: { cookies: [], origins: [] } });

test('a hardware maker reads what is offered to them', async ({ page }) => {
  let unanswered;

  await test.step('they open /hardware-makers/', async () => {
    unanswered = await visit(page, '/hardware-makers/');
    await expect(page.getByRole('main').getByRole('heading', { level: 1 }))
      .toHaveText('For hardware makers');
  });

  await expectGoodLayout(page);

  await test.step('every request of the page got a good answer', async () => {
    expect(unanswered).toEqual([]);
  });
});
