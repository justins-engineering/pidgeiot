import { expectGoodLayout } from '../support/browser/layout.js';
import { visit } from '../support/browser/product-visit.js';
import { expect, test } from '../support/browser/test.js';

// A visitor who is not signed in.
test.use({ storageState: { cookies: [], origins: [] } });

test('a visitor reads a story', async ({ page }) => {
  let unanswered;

  await test.step('they open /stories/departure-board/', async () => {
    unanswered = await visit(page, '/stories/departure-board/');
    await expect(page.getByRole('main').getByRole('heading', { level: 1 }))
      .toHaveText('Stop 73: How a Bus Sign Became a Platform');
  });

  await expectGoodLayout(page);

  await test.step('every request of the page got a good answer', async () => {
    expect(unanswered).toEqual([]);
  });
});
